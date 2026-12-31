mod events;
mod schema_changes;
mod stats;

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::File;
use std::io::{BufReader, Cursor, Seek};
use std::sync::{Arc, OnceLock};

use prost::Message;

use soular_corpus::DemoSelection;
use soular_demo::Demo;
use soular_demo::entities::{
    ChangeView, Changes, ClassFilter, Entities, EntityChangeKind, EntityOptions, EntityReader,
    EntityView, FieldKey, FieldPath, FieldValue, Schema, ServerSettings,
};
use soular_demo::frames::{CommandKind, FrameReader};
use soular_demo::ids::{
    EntityHandle, EntityIndex, EntitySerial, GameTick, GameVersion, LobbyPlayerSlot, MessageId,
    SteamId, Tick,
};
use soular_demo::messages::{MessageSource, PacketMessageReader};
use soular_demo::protos::{CDemoClassInfo, CDemoFullPacket, ProtoSet, decode, with_proto_set};
use soular_match_summary::{AccountKey, MatchSummary, Player, Victory};

use soular_demo::protos::PACKET_ENTITIES_MESSAGE_ID;
use soular_test_support::death_position::{
    DeathPositionCheck, LOOKBACK_TICKS, MAX_PREDICTED_DEATHS, PositionSample,
};
use soular_test_support::valve_names::{PLAYER_CONTROLLER_CLASS_NAME, PLAYER_PAWN_CLASS_NAME};

use crate::support::{
    CorpusDemo, PLAYERS_PER_MATCH, TestResult, demos, entity_reader, packet_body,
    packet_entities_body, push_frame, regression_demo, signon_prefix, try_in_parallel,
};

struct CitadelMessageIds {
    game_over: MessageId,
    hero_killed: MessageId,
    post_match_details: MessageId,
}

impl CitadelMessageIds {
    fn of(proto_set: ProtoSet) -> TestResult<Self> {
        let only_id = |type_name: &str| -> TestResult<MessageId> {
            let mut message_ids = proto_set.message_ids_by_type_name(type_name);
            match (message_ids.next(), message_ids.next()) {
                (Some(message_id), None) => Ok(message_id),
                _ => Err(format!("{}: {type_name} has no single id", proto_set.name()).into()),
            }
        };
        Ok(Self {
            game_over: only_id("CCitadelUserMessage_GameOver")?,
            hero_killed: only_id("CCitadelUserMsg_HeroKilled")?,
            post_match_details: only_id("CCitadelUserMsg_PostMatchDetails")?,
        })
    }
}

#[derive(Debug, Default)]
struct DemoReport {
    name: String,
    entity_message_count: u64,
    snapshot_count: usize,
    compared_snapshot_count: usize,
    unexplained_differences: Vec<String>,
    deaths: Vec<DeathPositionCheck>,
    kill_victims: Vec<(EntityIndex, EntitySerial)>,
    observed_death_count: usize,
    summary_death_count: usize,
    players: Vec<PlayerCheck>,
    stats: stats::Report,
    reentry_count: u64,
    lifecycle_problems: Vec<String>,
}

#[derive(Debug)]
struct PlayerCheck {
    player_slot: LobbyPlayerSlot,
    our_stats: [i64; 5],
    valve_stats: [i64; 5],
}

struct FullPacketEntities {
    tick: Tick,
    body: Vec<u8>,
}

struct FieldKeys {
    origin: [FieldKey; 6],
    life: FieldKey,
    interpolation_frame: FieldKey,
    pawn_controller: FieldKey,
    steam_id: FieldKey,
    controller_stats: [FieldKey; 5],
    server_settings: ServerSettings,
}

impl FieldKeys {
    fn new(schema: &Schema) -> TestResult<Self> {
        let pawn = |name: &str| schema.field_key(PLAYER_PAWN_CLASS_NAME, name);
        let controller = |name: &str| schema.field_key(PLAYER_CONTROLLER_CLASS_NAME, name);
        let origin = |axis: &str| {
            pawn(&format!(
                "CBodyComponent.m_skeletonInstance.m_vecOrigin.{axis}"
            ))
        };
        let player_data = |name: &str| controller(&format!("m_PlayerDataGlobal.{name}"));
        Ok(Self {
            origin: [
                origin("m_cellX")?,
                origin("m_cellY")?,
                origin("m_cellZ")?,
                origin("m_vecX")?,
                origin("m_vecY")?,
                origin("m_vecZ")?,
            ],
            life: pawn("m_lifeState")?,
            interpolation_frame: pawn("m_ubInterpolationFrame")?,
            pawn_controller: pawn("m_hController")?,
            steam_id: controller("m_steamID")?,
            controller_stats: [
                player_data("m_iPlayerKills")?,
                player_data("m_iDeaths")?,
                player_data("m_iPlayerAssists")?,
                player_data("m_nHeroID")?,
                player_data("m_iDenies")?,
            ],
            server_settings: schema.settings().clone(),
        })
    }

    fn sample(&self, tick: GameTick, pawn: &EntityView<'_>) -> Option<PositionSample> {
        let cell =
            |index: usize| u16::try_from(pawn.value(&self.origin[index])?.as_unsigned()?).ok();
        let offset = |index: usize| pawn.value(&self.origin[index + 3])?.as_float();
        Some(PositionSample {
            tick: tick.0,
            is_alive: pawn.value(&self.life)?.as_unsigned()? == 0,
            interpolation_frame: u8::try_from(
                pawn.value(&self.interpolation_frame)?.as_unsigned()?,
            )
            .ok()?,
            position: [
                self.server_settings.world_coordinate(cell(0)?, offset(0)?),
                self.server_settings.world_coordinate(cell(1)?, offset(1)?),
                self.server_settings.world_coordinate(cell(2)?, offset(2)?),
            ],
        })
    }

    fn account_of_pawn(&self, entities: &Entities, pawn: &EntityView<'_>) -> Option<AccountKey> {
        let handle = pawn.value(&self.pawn_controller)?.as_unsigned()?;
        let controller = entities.entity_by_handle(EntityHandle(u32::try_from(handle).ok()?))?;
        self.account_of_controller(&controller)
    }

    fn account_of_controller(&self, controller: &EntityView<'_>) -> Option<AccountKey> {
        let steam_id = controller.value(&self.steam_id)?.as_unsigned()?;
        Some(AccountKey::from(SteamId(steam_id).account_id()))
    }
}

struct DeathObservation {
    pawn_identity: (EntityIndex, EntitySerial),
    tick: GameTick,
    positions: Vec<PositionSample>,
}

struct DemoCheck {
    report: DemoReport,
    snapshots: Vec<FullPacketEntities>,
    next_snapshot: usize,
    keys: Option<FieldKeys>,
    written_since_creation: HashSet<(EntityIndex, FieldPath)>,
    deaths_by_account: HashMap<AccountKey, Vec<DeathObservation>>,
    stats: stats::Observer,
    pending_deaths: Vec<(AccountKey, usize)>,
    victory: Option<Victory>,
    recent_positions: HashMap<(EntityIndex, EntitySerial), VecDeque<PositionSample>>,
    dormant_serial_numbers: HashMap<EntityIndex, EntitySerial>,
}

impl DemoCheck {
    fn keys(&self) -> TestResult<&FieldKeys> {
        Ok(self
            .keys
            .as_ref()
            .ok_or("no keys before the first entity message")?)
    }

    fn check_end_of_tick(&mut self, entities: &Entities, tick: Option<Tick>) -> TestResult {
        while self.next_snapshot < self.snapshots.len()
            && tick.is_none_or(|tick| self.snapshots[self.next_snapshot].tick <= tick)
        {
            compare_snapshot(
                entities,
                &self.snapshots[self.next_snapshot].body,
                &self.written_since_creation,
                &mut self.report,
            )?;
            self.next_snapshot += 1;
        }
        let Some(keys) = &self.keys else {
            return Ok(());
        };
        for (account, death_index) in self.pending_deaths.drain(..) {
            if let Some(death) = self
                .deaths_by_account
                .get_mut(&account)
                .and_then(|deaths| deaths.get_mut(death_index))
                && tick == Some(Tick::Game(death.tick))
                && let Some(pawn) = entities
                    .get(death.pawn_identity.0)
                    .filter(|pawn| pawn.serial_number() == death.pawn_identity.1)
                && let Some(sample) = keys.sample(death.tick, &pawn)
            {
                death.positions.push(sample);
            }
        }
        if let Some(Tick::Game(tick)) = tick {
            record_recent_positions(entities, keys, &mut self.recent_positions, tick);
        }
        Ok(())
    }

    fn check_entity_changes(&mut self, entities: &Entities, changes: Changes<'_>) -> TestResult {
        self.report.entity_message_count += 1;
        if self.keys.is_none() {
            self.keys = Some(FieldKeys::new(entities.schema())?);
        }
        for change in changes {
            self.follow_lifecycle(&change);
            match change.kind() {
                EntityChangeKind::Created
                | EntityChangeKind::Entered
                | EntityChangeKind::Deleted => {
                    self.written_since_creation
                        .retain(|(entity_index, _)| *entity_index != change.entity_index());
                }
                EntityChangeKind::Updated => {
                    let Some(entity) = entities.get(change.entity_index()) else {
                        continue;
                    };
                    for path in change.paths() {
                        if entities
                            .schema()
                            .may_change_without_updates(entity.class_id(), path)
                        {
                            self.written_since_creation
                                .insert((change.entity_index(), *path));
                        }
                    }
                }
                EntityChangeKind::Left => {}
            }
        }
        Ok(())
    }

    fn follow_lifecycle(&mut self, change: &ChangeView<'_>) {
        let dormant_serial_number = self.dormant_serial_numbers.remove(&change.entity_index());
        match change.kind() {
            EntityChangeKind::Left => {
                self.dormant_serial_numbers
                    .insert(change.entity_index(), change.serial_number());
            }
            EntityChangeKind::Entered => {
                self.report.reentry_count += 1;
                if dormant_serial_number != Some(change.serial_number()) {
                    self.report.lifecycle_problems.push(format!(
                        "entity {} entered without leaving with serial {}",
                        change.entity_index(),
                        change.serial_number()
                    ));
                }
            }
            EntityChangeKind::Created if dormant_serial_number == Some(change.serial_number()) => {
                self.report.lifecycle_problems.push(format!(
                    "entity {} was created over itself while dormant",
                    change.entity_index()
                ));
            }
            EntityChangeKind::Created | EntityChangeKind::Updated | EntityChangeKind::Deleted => {}
        }
    }

    fn check_hero_kill(
        &mut self,
        entities: &Entities,
        victim: Option<i32>,
        tick: Tick,
    ) -> TestResult {
        let keys = self.keys()?;
        let pawn_entity_index = EntityIndex::from_signed(victim.ok_or("no victim")?)
            .ok_or("the victim index is out of range")?;
        let pawn = entities
            .get(pawn_entity_index)
            .ok_or("the victim pawn does not exist")?;
        let account_id = keys
            .account_of_pawn(entities, &pawn)
            .ok_or("the victim has no controller")?;
        let tick = tick.game_tick().ok_or("hero kill during signon")?;
        let mut positions: Vec<_> = self
            .recent_positions
            .get(&(pawn_entity_index, pawn.serial_number()))
            .into_iter()
            .flatten()
            .copied()
            .filter(|sample| tick.0.saturating_sub(sample.tick) <= LOOKBACK_TICKS)
            .collect();
        if let Some(sample) = keys.sample(tick, &pawn) {
            positions.push(sample);
        }
        self.report
            .kill_victims
            .push((pawn_entity_index, pawn.serial_number()));
        let deaths = self.deaths_by_account.entry(account_id).or_default();
        self.pending_deaths.push((account_id, deaths.len()));
        deaths.push(DeathObservation {
            pawn_identity: (pawn_entity_index, pawn.serial_number()),
            tick,
            positions,
        });
        Ok(())
    }

    fn check_post_match(&mut self, summary: &MatchSummary, entities: &Entities) -> TestResult {
        let keys = self.keys.as_ref().ok_or("no keys")?;
        check_metadata(
            &summary.players,
            entities,
            keys,
            &self.deaths_by_account,
            &mut self.report,
        )
    }
}

pub(super) fn kill_victims(name: &str) -> &'static [(EntityIndex, EntitySerial)] {
    let report = reports()
        .iter()
        .find(|report| report.name == name)
        .unwrap_or_else(|| panic!("{name}: no entity report"));
    &report.kill_victims
}

fn hero_kill_victim(proto_set: ProtoSet, body: &[u8]) -> TestResult<Option<i32>> {
    with_proto_set!(proto_set, protos => {
        Ok(decode::<protos::CCitadelUserMsgHeroKilled>(body)?.entindex_victim)
    })
}

fn record_recent_positions(
    entities: &Entities,
    keys: &FieldKeys,
    recent_positions: &mut HashMap<(EntityIndex, EntitySerial), VecDeque<PositionSample>>,
    tick: GameTick,
) {
    let Some(class) = entities.schema().class_by_name(PLAYER_PAWN_CLASS_NAME) else {
        return;
    };
    for pawn in entities.entities_by_class(class.class_id) {
        let Some(sample) = keys.sample(tick, &pawn) else {
            continue;
        };
        let positions = recent_positions
            .entry((pawn.entity_index(), pawn.serial_number()))
            .or_default();
        positions.push_back(sample);
        while positions
            .front()
            .is_some_and(|sample| tick.0.saturating_sub(sample.tick) > LOOKBACK_TICKS)
        {
            positions.pop_front();
        }
    }
}

fn full_packet_entities(file: &File) -> TestResult<Vec<FullPacketEntities>> {
    let mut reader = FrameReader::new(BufReader::new(file))?;
    let mut entity_snapshots = Vec::new();
    while let Some(frame) = reader.next_frame()? {
        if frame.kind != CommandKind::FullPacket {
            continue;
        }
        let full_packet = decode::<CDemoFullPacket>(reader.read_body()?)?;
        let packet_data = full_packet
            .packet
            .and_then(|packet| packet.data)
            .ok_or("full packet has no packet data")?;
        let before = entity_snapshots.len();
        let mut packet_message_reader = PacketMessageReader::new(&packet_data, frame.tick);
        while let Some(message) = packet_message_reader.next_message()? {
            if message.message_id == PACKET_ENTITIES_MESSAGE_ID {
                entity_snapshots.push(FullPacketEntities {
                    tick: frame.tick,
                    body: message.body.to_vec(),
                });
            }
        }
        if entity_snapshots.len() != before + 1 {
            return Err(format!(
                "full packet at {} must carry one entity snapshot",
                frame.tick
            )
            .into());
        }
    }
    Ok(entity_snapshots)
}

fn check_demo(demo: &CorpusDemo) -> TestResult<DemoReport> {
    let mut file = soular_replay_file::open(&demo.path)?;
    let snapshots = full_packet_entities(&file)?;
    file.rewind()?;
    let opened = Demo::from_file(file)?;
    let mut check = DemoCheck {
        report: DemoReport {
            name: demo.file_name(),
            snapshot_count: snapshots.len(),
            ..DemoReport::default()
        },
        snapshots,
        next_snapshot: 0,
        keys: None,
        written_since_creation: HashSet::new(),
        deaths_by_account: HashMap::new(),
        stats: stats::Observer::new(opened.info())?,
        pending_deaths: Vec::new(),
        victory: None,
        recent_positions: HashMap::new(),
        dormant_serial_numbers: HashMap::new(),
    };
    let name = demo.file_name();
    let mut reader = opened.into_entity_reader(EntityOptions::default());
    let message_ids = CitadelMessageIds::of(reader.proto_set())?;
    let mut current_tick: Option<Tick> = None;
    while let Some(header) = reader.next_header()? {
        if Some(header.tick) != current_tick {
            assert_ne!(
                header.message_id, PACKET_ENTITIES_MESSAGE_ID,
                "{name}: a tick does not start with entities"
            );
            if let Some(entities) = reader.entities() {
                check.check_end_of_tick(entities, current_tick)?;
            }
            current_tick = Some(header.tick);
        }
        match header.message_id {
            PACKET_ENTITIES_MESSAGE_ID => {
                let entities = reader.entities().ok_or("entities without a schema")?;
                check.check_entity_changes(entities, reader.entity_changes())?;
                check.stats.observe(entities, header.tick)?;
            }
            message_id if message_id == message_ids.game_over => {
                let proto_set = reader.proto_set();
                let body = reader.read_body()?.to_vec();
                if check.victory.is_none() {
                    let tick = header.tick.game_tick().ok_or("GameOver during signon")?;
                    check.victory = Victory::from_body(proto_set, &body, tick)?;
                }
                let entities = reader.entities().ok_or("GameOver without entities")?;
                check
                    .stats
                    .game_over(proto_set, &body, entities, header.tick)?;
            }
            message_id if message_id == message_ids.hero_killed => {
                let proto_set = reader.proto_set();
                let victim = hero_kill_victim(proto_set, reader.read_body()?)?;
                if let Some(entities) = reader.entities() {
                    check.check_hero_kill(entities, victim, header.tick)?;
                }
            }
            message_id if message_id == message_ids.post_match_details => {
                let proto_set = reader.proto_set();
                let tick = header.tick.game_tick().ok_or("summary during signon")?;
                let victory = check.victory.ok_or("summary without non-test GameOver")?;
                let summary =
                    MatchSummary::from_body(proto_set, reader.read_body()?, tick, victory)?;
                let entities = reader
                    .entities()
                    .ok_or("post-match details without entities")?;
                check.check_post_match(&summary, entities)?;
                check.stats.summary(&summary, entities, header.tick)?;
            }
            _ => {}
        }
    }
    if let Some(entities) = reader.entities() {
        check.check_end_of_tick(entities, None)?;
    }
    check.report.stats = check.stats.finish();
    Ok(check.report)
}

fn compare_snapshot(
    streamed: &Entities,
    body: &[u8],
    written_since_creation: &HashSet<(EntityIndex, FieldPath)>,
    report: &mut DemoReport,
) -> TestResult {
    let mut snapshot = streamed.clone();
    snapshot.clear();
    snapshot.apply(body)?;
    report.compared_snapshot_count += 1;
    let schema = streamed.schema();
    for difference in streamed.differences_from(&snapshot) {
        let explained = difference.path.is_some_and(|path| {
            schema.may_change_without_updates(difference.class_id, &path)
                && !written_since_creation.contains(&(difference.entity_index, path))
        });
        if !explained {
            report.unexplained_differences.push(format!(
                "entity {} {:?} {:?}",
                difference.entity_index,
                schema
                    .class(difference.class_id)
                    .map(|class| class.name.clone()),
                difference
                    .path
                    .map(|path| schema.field_name(difference.class_id, &path)),
            ));
        }
    }
    Ok(())
}

fn check_metadata(
    players: &[Player],
    entities: &Entities,
    keys: &FieldKeys,
    deaths_by_account: &HashMap<AccountKey, Vec<DeathObservation>>,
    report: &mut DemoReport,
) -> TestResult {
    let controller_class = entities
        .schema()
        .class_by_name(PLAYER_CONTROLLER_CLASS_NAME)
        .ok_or("no controller class")?
        .class_id;
    let controllers: HashMap<AccountKey, EntityView<'_>> = entities
        .entities_by_class(controller_class)
        .filter_map(|controller| Some((keys.account_of_controller(&controller)?, controller)))
        .collect();
    report.observed_death_count += deaths_by_account.values().map(Vec::len).sum::<usize>();
    for player in players {
        let no_deaths = Vec::new();
        let our_deaths = deaths_by_account
            .get(&player.account_id)
            .unwrap_or(&no_deaths);
        report.summary_death_count += player.death_details.len();
        for (our_death, death) in our_deaths.iter().zip(&player.death_details) {
            let valve_position = [death.death_pos.x, death.death_pos.y, death.death_pos.z];
            report.deaths.push(DeathPositionCheck::compare(
                our_death.tick.0,
                valve_position,
                &our_death.positions,
            )?);
        }
        if let Some(controller) = controllers.get(&player.account_id) {
            let stat = |index: usize| {
                controller
                    .value(&keys.controller_stats[index])
                    .and_then(|value| value.as_signed())
                    .unwrap_or(-1)
            };
            report.players.push(PlayerCheck {
                player_slot: player.player_slot,
                our_stats: [stat(0), stat(1), stat(2), stat(3), stat(4)],
                valve_stats: [
                    player.kills,
                    player.deaths,
                    player.assists,
                    player.hero_id.0,
                    player.denies,
                ]
                .map(i64::from),
            });
        }
    }
    Ok(())
}

fn reports() -> &'static [DemoReport] {
    static REPORTS: OnceLock<Vec<DemoReport>> = OnceLock::new();
    REPORTS.get_or_init(|| {
        demos(DemoSelection::All)
            .and_then(|demos| try_in_parallel(&demos, check_demo))
            .unwrap_or_else(|error| panic!("{error}"))
    })
}

#[test]
fn every_entity_of_every_demo_decodes_to_its_payload_size() {
    for report in reports() {
        let name = &report.name;
        let entity_message_count = report.entity_message_count;
        assert!(
            entity_message_count > 0,
            "{name}: {entity_message_count} entity messages"
        );
    }
}

#[test]
fn dormant_entities_come_back_as_entered_with_their_serial() {
    for report in reports() {
        let name = &report.name;
        let first_problems = &report.lifecycle_problems[..report.lifecycle_problems.len().min(5)];
        assert!(
            report.lifecycle_problems.is_empty(),
            "{name}: {first_problems:?}"
        );
        let reentry_count = report.reentry_count;
        assert!(reentry_count > 0, "{name}: {reentry_count} re-entries");
    }
}

#[test]
fn entity_state_equals_every_full_packet_snapshot() {
    for report in reports() {
        let name = &report.name;
        assert_eq!(
            report.compared_snapshot_count, report.snapshot_count,
            "{name}: every snapshot is compared"
        );
        let first_differences =
            &report.unexplained_differences[..report.unexplained_differences.len().min(5)];
        assert!(
            report.unexplained_differences.is_empty(),
            "{name}: {first_differences:?}"
        );
    }
}

#[test]
fn death_positions_match_within_the_recorded_tick_and_coordinate_bounds() {
    let mut predictions = 0;
    for report in reports() {
        let name = &report.name;
        assert_eq!(
            report.observed_death_count, report.summary_death_count,
            "{name}: the hero kills have as many deaths as the summary"
        );
        assert_eq!(
            report.deaths.len(),
            report.summary_death_count,
            "{name}: each player has as many hero kills as summary deaths"
        );
        for death in &report.deaths {
            assert!(death.matches(), "{name}: {death:?}");
            predictions += usize::from(death.prediction_error_units.is_some());
        }
    }
    assert!(
        predictions <= MAX_PREDICTED_DEATHS,
        "{predictions} deaths need prediction"
    );
}

#[test]
fn kills_deaths_assists_heroes_and_denies_equal_the_summary() {
    for report in reports() {
        let name = &report.name;
        assert_eq!(
            report.players.len(),
            PLAYERS_PER_MATCH,
            "{name}: every player has a controller"
        );
        for player in &report.players {
            let slot = player.player_slot;
            assert_eq!(player.our_stats, player.valve_stats, "{name}: slot {slot}");
        }
    }
}
