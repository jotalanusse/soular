use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

use proptest::collection::vec;
use proptest::prelude::*;
use soular_corpus::DemoSelection;
use soular_demo::events::{Event, LegacyGameEvent, LegacyValue, MessageSelection};
use soular_demo::frames::CommandKind;
use soular_demo::ids::{EntityHandle, EntityIndex, GameTick, PlayerSlot, Tick};
use soular_demo::messages::PacketMessageReader;
use soular_demo::protos::{Message, with_proto_set};
use soular_demo::{Demo, DemoError};
use soular_match_summary::MatchSummary;

use crate::support::{
    CorpusDemo, PLAYERS_PER_MATCH, ReplaySource, TICKS_PER_SECOND, TestResult, demos,
    try_in_parallel,
};

const TICK_INTERVAL_SECONDS: f32 = 0.015_625;
const FIRED_LEGACY_EVENT_NAMES: [&str; 3] = ["hltv_versioninfo", "match_clock", "player_death"];

struct LegacyEvents {
    name: String,
    fired: BTreeSet<String>,
    victim_pawns: Vec<EntityHandle>,
}

fn legacy_value<'event>(
    event: &'event LegacyGameEvent,
    key_name: &str,
) -> Option<&'event LegacyValue> {
    event
        .keys
        .iter()
        .find(|key| key.name.as_deref() == Some(key_name))
        .map(|key| &key.value)
}

fn hero_kill_victim(message: Message) -> Option<i32> {
    with_proto_set!(message.proto_set(), protos => {
        let Ok(protos::Message::CCitadelUserMsgHeroKilled(kill)) =
            protos::Message::try_from(message)
        else {
            return None;
        };
        kill.entindex_victim
    })
}

fn server_tick(proto_set: soular_demo::protos::ProtoSet, body: &[u8]) -> TestResult<u32> {
    with_proto_set!(proto_set, protos => {
        Ok(soular_demo::protos::decode::<protos::CnetMsgTick>(body)?
            .tick
            .ok_or("a net tick has no server tick")?)
    })
}

#[test]
fn server_info_gives_the_exact_tick_interval_and_the_same_game_version() -> TestResult {
    try_in_parallel(&demos(DemoSelection::All)?, |demo| -> TestResult {
        let name = demo.file_name();
        let opened = Demo::open(&demo.path)?;
        let info = opened.info();
        let server_info = info
            .server_info
            .clone()
            .unwrap_or_else(|| panic!("{name}: no server info"));
        assert_eq!(
            server_info.tick_interval_seconds,
            Some(TICK_INTERVAL_SECONDS),
            "{name}: tick interval"
        );
        assert_eq!(
            info.ticks_per_second(),
            Some(TICKS_PER_SECOND),
            "{name}: ticks per second"
        );
        assert_eq!(
            server_info.game_version,
            Some(info.game_version),
            "{name}: the server info has the header's game version"
        );
        assert_eq!(
            server_info.game_version,
            Some(demo.manifest_entry.game_version),
            "{name}: the server info has the manifest's game version"
        );
        Ok(())
    })?;
    Ok(())
}

#[test]
fn every_message_parses_is_known_and_each_game_tick_has_one_net_tick() -> TestResult {
    try_in_parallel(&demos(DemoSelection::All)?, |demo| -> TestResult {
        let name = demo.file_name();
        let opened = Demo::open(&demo.path)?;
        let tick_count = opened
            .info()
            .playback
            .and_then(|playback| playback.tick_count);
        let server_start_tick = opened
            .info()
            .server_start_tick
            .ok_or("no server start tick")?;
        let proto_set = opened.info().proto_set;
        let mut reader = opened.into_message_reader();
        let mut unknown_message_ids = BTreeSet::new();
        let mut previous_net_tick: Option<u32> = None;
        let mut game_net_tick_count = 0_usize;
        while let Some(message) = reader.next_message()? {
            let message_id = message.message_id;
            let Some(description) = proto_set.describe_message(message_id) else {
                unknown_message_ids.insert(message_id);
                continue;
            };
            let is_net_tick = description.type_name == Some("CNETMsg_Tick");
            if is_net_tick && message.command_kind == CommandKind::Packet {
                let Tick::Game(GameTick(tick)) = message.tick else {
                    panic!("{name}: net tick in a signon packet frame");
                };
                let expected_tick = previous_net_tick.map_or(1, |previous| previous + 1);
                assert_eq!(
                    tick, expected_tick,
                    "{name}: one net tick per game tick, in order"
                );
                previous_net_tick = Some(tick);
                assert_eq!(
                    server_tick(proto_set, message.body)?,
                    server_start_tick
                        .0
                        .checked_add(tick)
                        .ok_or("server tick overflow")?,
                    "{name}: native server tick at demo tick {tick}"
                );
                game_net_tick_count += 1;
            }
        }
        assert!(
            unknown_message_ids.is_empty(),
            "{name}: unknown message ids {unknown_message_ids:?}"
        );
        assert_eq!(
            Some(game_net_tick_count),
            tick_count,
            "{name}: one net tick per recorded tick"
        );
        Ok(())
    })?;
    Ok(())
}

#[test]
fn hero_kills_reconcile_with_the_post_match_summary() -> TestResult {
    try_in_parallel(&demos(DemoSelection::All)?, |demo| -> TestResult {
        let name = demo.file_name();
        let mut reader = Demo::open(&demo.path)?.into_event_reader(MessageSelection::new([
            "CCitadelUserMsg_HeroKilled",
            "CCitadelUserMsg_PostMatchDetails",
        ])?);
        let mut hero_kill_count = 0_u32;
        let mut summary_count = 0_usize;
        while let Some(timed) = reader.next_event()? {
            let Event::Message { message, .. } = timed.event else {
                panic!("{name}: a legacy event was not requested");
            };
            match message.type_name() {
                "CCitadelUserMsg_HeroKilled" => hero_kill_count += 1,
                "CCitadelUserMsg_PostMatchDetails" => summary_count += 1,
                other => panic!("{name}: {other} was not requested"),
            }
        }
        assert_eq!(summary_count, 1, "{name}: one post-match summary");
        let summary = MatchSummary::read(&demo.path)?;
        let death_count: u32 = summary.players.iter().map(|player| player.deaths).sum();
        let kill_count: u32 = summary.players.iter().map(|player| player.kills).sum();
        assert_eq!(
            summary.match_id, demo.manifest_entry.match_id,
            "{name}: match id"
        );
        assert_eq!(
            summary.players.len(),
            PLAYERS_PER_MATCH,
            "{name}: player count"
        );
        assert_eq!(
            hero_kill_count, death_count,
            "{name}: every death is a hero kill message"
        );
        assert!(
            kill_count <= death_count,
            "{name}: kills are credited deaths"
        );
        Ok(())
    })?;
    Ok(())
}

fn read_legacy_events(demo: &CorpusDemo) -> TestResult<LegacyEvents> {
    let name = demo.file_name();
    let mut reader = Demo::open(&demo.path)?
        .into_event_reader(MessageSelection::new(["CMsgSource1LegacyGameEvent"])?);
    let mut fired = BTreeSet::new();
    let mut victim_pawns = Vec::new();
    while let Some(timed) = reader.next_event()? {
        let Event::LegacyGameEvent(event) = timed.event else {
            panic!("{name}: only legacy events were requested");
        };
        let event_name = event
            .name
            .as_deref()
            .ok_or_else(|| format!("{name}: a legacy event has no name"))?;
        assert!(
            !event.keys.is_empty(),
            "{name}: {event_name} should have keys"
        );
        if event_name == "player_death" {
            let Some(LegacyValue::EntityHandle(handle)) = legacy_value(&event, "userid_pawn")
            else {
                panic!("{name}: player_death without a pawn handle");
            };
            victim_pawns.push(*handle);
        }
        fired.insert(event_name.to_owned());
    }
    Ok(LegacyEvents {
        name,
        fired,
        victim_pawns,
    })
}

fn legacy_events() -> &'static [LegacyEvents] {
    static EVENTS: OnceLock<Vec<LegacyEvents>> = OnceLock::new();
    EVENTS.get_or_init(|| {
        demos(DemoSelection::All)
            .and_then(|demos| try_in_parallel(&demos, read_legacy_events))
            .unwrap_or_else(|error| panic!("{error}"))
    })
}

#[test]
fn only_three_legacy_game_events_fire() {
    let expected: BTreeSet<String> = FIRED_LEGACY_EVENT_NAMES
        .iter()
        .map(|name| (*name).to_owned())
        .collect();
    for events in legacy_events() {
        assert_eq!(
            events.fired, expected,
            "{}: exactly the expected legacy events fire",
            events.name
        );
    }
}

#[test]
fn every_requested_message_type_decodes_on_tracked_demos() -> TestResult {
    const REQUIRED_TYPES: [&str; 8] = [
        "CSVCMsg_ServerInfo",
        "CNETMsg_Tick",
        "CCitadelUserMessage_Damage",
        "CCitadelUserMsg_HeroKilled",
        "CCitadelUserMsg_CurrencyChanged",
        "CCitadelUserMessage_ItemPurchaseNotification",
        "CCitadelUserMsg_PostMatchDetails",
        "CMsgSource1LegacyGameEvent",
    ];
    try_in_parallel(&demos(DemoSelection::Tracked)?, |demo| -> TestResult {
        let name = demo.file_name();
        let mut reader = Demo::open(&demo.path)?.into_event_reader(MessageSelection::new(
            REQUIRED_TYPES
                .into_iter()
                .chain(["CCitadelUserMsg_ChatMsg"]),
        )?);
        let mut counts_by_type: BTreeMap<&'static str, u64> = BTreeMap::new();
        while let Some(timed) = reader.next_event()? {
            *counts_by_type.entry(timed.event.type_name()).or_default() += 1;
        }
        for required in REQUIRED_TYPES {
            assert!(
                counts_by_type.contains_key(required),
                "{name}: no {required} messages"
            );
        }
        assert_eq!(
            counts_by_type["CSVCMsg_ServerInfo"], 1,
            "{name}: one server info"
        );
        assert_eq!(
            counts_by_type["CCitadelUserMsg_PostMatchDetails"], 1,
            "{name}: one post-match summary"
        );
        Ok(())
    })?;
    Ok(())
}

#[test]
fn streamed_events_retain_their_wire_message_ids_in_order() -> TestResult {
    try_in_parallel(&demos(DemoSelection::Tracked)?, |demo| -> TestResult {
        let name = demo.file_name();
        let replay = ReplaySource::new(&demo.path)?;
        let selection = MessageSelection::new([
            "CNETMsg_Tick",
            "CCitadelUserMsg_HeroKilled",
            "CMsgSource1LegacyGameEvent",
        ])?;
        let mut message_reader = replay.open()?.into_message_reader();
        let mut event_reader = replay.open()?.into_event_reader(selection.clone());
        let mut selected_count = 0_u64;
        while let Some(header) = message_reader.next_header()? {
            if selection.contains(message_reader.proto_set(), header.message_id) {
                let timed = event_reader
                    .next_event()?
                    .unwrap_or_else(|| panic!("{name}: missing event {selected_count}"));
                assert_eq!(
                    (timed.tick, timed.event.message_id()),
                    (header.tick, header.message_id),
                    "{name}: source message id and order at event {selected_count}"
                );
                selected_count += 1;
            }
        }
        assert!(selected_count > 0, "{name}: no selected events");
        assert!(
            event_reader.next_event()?.is_none(),
            "{name}: unexpected trailing event"
        );
        Ok(())
    })?;
    Ok(())
}

#[test]
fn legacy_player_deaths_pair_with_hero_kills() -> TestResult {
    try_in_parallel(&demos(DemoSelection::All)?, |demo| -> TestResult {
        let name = demo.file_name();
        let mut reader = Demo::open(&demo.path)?.into_event_reader(MessageSelection::new([
            "CCitadelUserMsg_HeroKilled",
            "CMsgSource1LegacyGameEvent",
        ])?);
        let mut kill_victims: Vec<Option<EntityIndex>> = Vec::new();
        let mut death_victims: Vec<Option<EntityIndex>> = Vec::new();
        let mut victim_player_slots: BTreeSet<Option<PlayerSlot>> = BTreeSet::new();
        while let Some(timed) = reader.next_event()? {
            let event = match timed.event {
                Event::Message { message, .. } => {
                    assert_eq!(
                        message.type_name(),
                        "CCitadelUserMsg_HeroKilled",
                        "{name}: only the requested types"
                    );
                    kill_victims.push(hero_kill_victim(message).and_then(EntityIndex::from_signed));
                    continue;
                }
                Event::LegacyGameEvent(event) => event,
            };
            if event.name.as_deref() != Some("player_death") {
                continue;
            }
            let Some(LegacyValue::PlayerSlot(slot)) = legacy_value(&event, "userid") else {
                panic!("{name}: player_death without a userid slot");
            };
            assert!(
                slot.is_none_or(|slot| slot.as_usize() < PLAYERS_PER_MATCH),
                "{name}: victim slot {slot:?}"
            );
            victim_player_slots.insert(*slot);
            let Some(LegacyValue::EntityHandle(handle)) = legacy_value(&event, "userid_pawn")
            else {
                panic!("{name}: player_death without a pawn handle");
            };
            death_victims.push(handle.entity_index());
        }
        assert_eq!(
            death_victims, kill_victims,
            "{name}: deaths and kills pair in order"
        );
        assert!(
            victim_player_slots.len() > 1,
            "{name}: victims come from several slots"
        );
        Ok(())
    })?;
    Ok(())
}

#[test]
fn the_victim_pawn_handle_of_every_legacy_death_names_an_entity_of_its_demo() {
    for events in legacy_events() {
        let name = &events.name;
        let victims = crate::entities::kill_victims(name);
        assert!(!events.victim_pawns.is_empty(), "{name}: no deaths");
        assert_eq!(
            events.victim_pawns.len(),
            victims.len(),
            "{name}: one pawn per kill"
        );
        for (handle, &(index, serial)) in events.victim_pawns.iter().zip(victims) {
            assert!(
                handle.refers_to(index, serial),
                "{name}: victim handle {handle} did not name the killed pawn {index} with serial {serial}"
            );
        }
    }
}

#[test]
fn skipping_bodies_changes_nothing_that_is_read() -> TestResult {
    try_in_parallel(&demos(DemoSelection::Tracked)?, |demo| -> TestResult {
        let name = demo.file_name();
        let replay = ReplaySource::new(&demo.path)?;
        let mut eager = replay.open()?.into_message_reader();
        let mut lazy = replay.open()?.into_message_reader();
        assert!(
            matches!(lazy.read_body(), Err(DemoError::NoPendingBody)),
            "{name}: no body before the first header"
        );
        let mut message_count = 0_u64;
        while let Some(message) = eager.next_message()? {
            let header = lazy.next_header()?.unwrap();
            assert_eq!(
                (header.tick, header.message_id, header.size_bytes),
                (message.tick, message.message_id, message.body.len()),
                "{name}: message {message_count}"
            );
            if message_count.is_multiple_of(3) {
                assert_eq!(lazy.read_body()?, message.body, "{name}: body");
                assert_eq!(lazy.read_body()?, message.body, "{name}: body read twice");
            }
            message_count += 1;
        }
        assert!(
            lazy.next_header()?.is_none(),
            "{name}: both readers end together"
        );
        assert!(message_count > 0, "{name}: no messages compared");
        Ok(())
    })?;
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    #[test]
    fn random_packet_data_never_panics(packet_data in vec(any::<u8>(), 0..512)) {
        let mut reader = PacketMessageReader::new(&packet_data, Tick::Signon);
        let mut message_count = 0;
        while let Ok(Some(message)) = reader.next_message() {
            prop_assert!(message.body.len() <= packet_data.len());
            message_count += 1;
            prop_assert!(message_count <= packet_data.len());
        }
    }
}
