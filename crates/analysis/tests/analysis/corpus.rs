mod summary;
mod witness;

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufReader, Read, Seek};
use std::ops::ControlFlow;
use std::panic;
use std::sync::OnceLock;

use soular_analysis::{
    AnalysisError, BridgeBuffKind, GameTick, LobbyPlayerSlot, MatchEventKind, MatchId, MatchPause,
    MatchStart, MatchTeam, Metric, ObjectiveMetric, PlayerMetric, ReplayAnalysis, ReplayPlan,
    SpatialDetail, Team, WorldEventKind,
};
use soular_corpus::{Corpus, CorpusDemo, DemoSelection, try_in_parallel};
use soular_demo::Demo;
use soular_demo::entities::{ClassFilter, EntityOptions};
use soular_demo::events::MessageSelection;
use soular_demo::frames::{CommandKind, DemoEnd, FrameReader};
use soular_demo::ids::Tick;
use soular_match_summary::{AccountKey, FIRST_ENTITY_TEAM, MatchSummary, Player, Victory};
use soular_test_support::valve_names::PLAYER_CONTROLLER_CLASS_NAME;
use soular_test_support::{DemoWriter, TemporaryDirectory, TestResult};

const METRICS: [PlayerMetric; 4] = [
    PlayerMetric::Kills,
    PlayerMetric::Deaths,
    PlayerMetric::Assists,
    PlayerMetric::GoldenStatueBuffs,
];
const VICTORY_MESSAGE: &str = "CCitadelUserMessage_GameOver";
const SUMMARY_MESSAGE: &str = "CCitadelUserMsg_PostMatchDetails";
const MID_BOSS_SPAWN_MESSAGE: &str = "CCitadelUserMsg_MidBossSpawned";
const GOLDEN_STATUE_BUFF: &str = "_permanent_pickup";
const F32_FRACTION_BITS: u32 = (1 << (f32::MANTISSA_DIGITS - 1)) - 1;
const COUNTER_PUBLICATION_TICKS: u32 = 16;

struct CountedInput<'input> {
    file: BufReader<&'input File>,
    bytes_read: &'input mut u64,
}

impl Read for CountedInput<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let size = self.file.read(buffer)?;
        *self.bytes_read += size as u64;
        Ok(size)
    }
}

struct Reference {
    summary: MatchSummary,
    boss_spawns: Vec<GameTick>,
    counter_window_end_bytes: u64,
    summary_end_bytes: u64,
    server_start_tick: Option<GameTick>,
    witness: witness::Witness,
}

fn reference(file: File) -> TestResult<Reference> {
    let selection =
        MessageSelection::new([SUMMARY_MESSAGE, VICTORY_MESSAGE, MID_BOSS_SPAWN_MESSAGE])?;
    let mut reader = Demo::from_file(file)?.into_entity_reader(witness::options());
    let mut witness = witness::Witness::default();
    let mut victory: Option<Victory> = None;
    let mut counter_window_end_bytes = None;
    let mut boss_spawns = Vec::new();
    let mut summary = None;
    while let Some(header) = reader.next_header()? {
        let proto_set = reader.message_reader().proto_set();
        let Some(tick) = header.tick.game_tick() else {
            continue;
        };
        if let Some(entities) = reader.entities() {
            witness.observe(tick, entities, reader.entity_changes())?;
        }
        if let Some(victory) = victory
            && tick.0 > victory.tick.0 + COUNTER_PUBLICATION_TICKS
            && counter_window_end_bytes.is_none()
        {
            counter_window_end_bytes = Some(reader.frame_reader().offset_bytes());
        }
        if !selection.contains(proto_set, header.message_id) {
            continue;
        }
        let type_name = proto_set
            .describe_message(header.message_id)
            .and_then(|description| description.type_name);
        match type_name {
            Some(SUMMARY_MESSAGE) => {
                let victory = victory.ok_or("post-match summary before victory")?;
                let details =
                    MatchSummary::from_body(proto_set, reader.read_body()?, tick, victory)?;
                summary = Some((details, reader.frame_reader().offset_bytes()));
            }
            Some(MID_BOSS_SPAWN_MESSAGE) if victory.is_none() => boss_spawns.push(tick),
            Some(VICTORY_MESSAGE) if victory.is_none() => {
                victory = Victory::from_body(proto_set, reader.read_body()?, tick)?;
            }
            _ => {}
        }
    }
    let (summary, summary_end_bytes) = summary.ok_or("no post-match scores")?;
    Ok(Reference {
        summary,
        summary_end_bytes,
        boss_spawns,
        counter_window_end_bytes: counter_window_end_bytes
            .ok_or("no tick after the counter publication window")?,
        server_start_tick: reader.message_reader().server_start_tick(),
        witness,
    })
}

fn credit(player: &Player, metric: PlayerMetric) -> TestResult<u64> {
    Ok(match metric {
        PlayerMetric::Kills => u64::from(player.kills),
        PlayerMetric::Deaths => u64::from(player.deaths),
        PlayerMetric::Assists => u64::from(player.assists),
        PlayerMetric::LightMeleeHits
        | PlayerMetric::HeavyMeleeHits
        | PlayerMetric::MeleeParries
        | PlayerMetric::TimesParried
        | PlayerMetric::IncomingMeleeAttacks => {
            return Err("the summary has no basic melee contact counts".into());
        }
        PlayerMetric::GoldenStatueBuffs => player
            .power_up_buffs
            .iter()
            .filter(|buff| buff.is_permanent && buff.r#type.contains(GOLDEN_STATUE_BUFF))
            .map(|buff| u64::from(buff.value))
            .sum(),
    })
}

fn bridge_buffs(player: &Player) -> BTreeMap<BridgeBuffKind, u32> {
    player
        .power_up_buffs
        .iter()
        .filter_map(|buff| {
            let kind = match buff.r#type.as_str() {
                "casting_powerup_pickup" => BridgeBuffKind::Casting,
                "gun_powerup_pickup" => BridgeBuffKind::Gun,
                "movement_powerup_pickup" => BridgeBuffKind::Movement,
                "survival_powerup_pickup" => BridgeBuffKind::Survival,
                _ => return None,
            };
            (buff.value != 0).then_some((kind, buff.value))
        })
        .collect()
}

fn compare_recording(
    analysis: &ReplayAnalysis,
    reference: &Reference,
    bytes_read: u64,
    recording: &CorpusDemo,
) -> TestResult {
    let name = recording.file_name();
    let summary = &reference.summary;
    assert_eq!(
        analysis.game_version(),
        recording.manifest_entry.game_version,
        "{name}"
    );
    assert_eq!(
        analysis.match_id(),
        Some(recording.manifest_entry.match_id),
        "{name}"
    );
    assert_eq!(analysis.match_id(), Some(summary.match_id), "{name}");
    let started = summary.start_time.ok_or("missing start time")?;
    assert_eq!(analysis.start_time(), Some(started), "{name}");
    assert_eq!(
        analysis.scan_statistics().input_offset_bytes,
        bytes_read,
        "{name}"
    );
    assert_eq!(
        bytes_read,
        reference
            .counter_window_end_bytes
            .max(reference.summary_end_bytes),
        "{name}"
    );
    assert!(
        bytes_read < recording.manifest_entry.size_bytes,
        "{name}: read to the end of the input"
    );
    Ok(())
}

fn compare_roster(analysis: &ReplayAnalysis, summary: &MatchSummary, name: &str) -> TestResult {
    let roster = analysis.roster().ok_or("no roster")?;
    let identities = analysis
        .player_identities()
        .ok_or("no identity observations")?;
    assert_eq!(identities.len(), roster.len(), "{name}: controller slots");
    assert_eq!(roster.len(), summary.players.len(), "{name}: roster size");
    let hero_states = analysis.hero_states().ok_or("no hero states")?;
    for player in roster {
        let slot = player.player.lobby_player_slot;
        let expected = summary
            .player_by_slot(slot)
            .ok_or("roster slot absent from summary")?;
        let identity = identities
            .get(&slot)
            .ok_or("roster slot without a controller")?;
        let steam_id = identity
            .steam_id()
            .ok_or("roster slot without a confirmed account")?;
        assert_eq!(
            expected.account_id,
            AccountKey::from(steam_id.account_id()),
            "{name}: slot {slot}: account"
        );
        assert!(
            identity
                .names
                .last()
                .is_some_and(|entry| Some(entry.name.as_str()) == player.display_name.as_deref()),
            "{name}: slot {slot}: latest name"
        );
        assert!(
            identity
                .names
                .windows(2)
                .all(|pair| pair[0].tick < pair[1].tick && pair[0].name != pair[1].name)
        );
        assert!(identity.names.iter().all(|entry| entry.tick <= analysis.bounds().victory_tick && !entry.name.is_empty()));
        assert_eq!(
            player.hero_id,
            Some(expected.hero_id),
            "{name}: slot {slot}"
        );
        assert_eq!(
            Team::from_signed(expected.team + FIRST_ENTITY_TEAM),
            Some(player.player.team.team()),
            "{name}: slot {slot}: team"
        );
        assert_eq!(
            hero_states
                .original_lane(slot)
                .and_then(|lane| u32::try_from(lane.0).ok()),
            Some(expected.assigned_lane),
            "{name}: slot {slot}: starting lane"
        );
    }
    Ok(())
}

fn compare_net_worth(analysis: &ReplayAnalysis, name: &str) -> TestResult {
    let souls = analysis.team_net_worth().ok_or("no team net worth")?;
    assert_eq!(
        souls.first().map(|row| row.tick),
        Some(analysis.bounds().first_tick),
        "{name}: initial soul sample"
    );
    assert!(
        souls.windows(2).all(|pair| pair[0].tick < pair[1].tick),
        "{name}"
    );
    let final_sample = souls.last().ok_or("no team net worth samples")?;
    assert!(
        final_sample.tick <= analysis.bounds().victory_tick,
        "{name}"
    );
    let player_net_worth = analysis.player_net_worth().ok_or("no player net worth")?;
    assert!(
        player_net_worth
            .windows(2)
            .all(|pair| pair[0].tick <= pair[1].tick),
        "{name}"
    );
    let mut latest = BTreeMap::new();
    for row in player_net_worth {
        latest.insert(row.player.lobby_player_slot, row);
    }
    for team in MatchTeam::ALL {
        let samples = latest.values().filter(|row| row.player.team == team);
        let totals = samples
            .filter_map(|row| row.net_worth.map(u64::from))
            .collect::<Vec<_>>();
        assert_eq!(totals.len(), 6, "{name}: available player net worth");
        assert_eq!(
            final_sample.total(team),
            Some(totals.into_iter().sum()),
            "{name}"
        );
    }
    Ok(())
}

fn compare_type_set_values(analysis: &ReplayAnalysis, name: &str) -> TestResult {
    let bounds = analysis.bounds();
    let clock = analysis.match_clock().ok_or("no match clock")?;
    let interval = analysis.tick_interval_seconds().ok_or("no tick interval")?;
    let start = clock.seconds_at(bounds.first_tick);
    assert!(
        (0.0..=interval).contains(&start),
        "{name}: the clock reads {start} seconds when the game is in progress"
    );
    let states = analysis.hero_states().ok_or("no hero states")?;
    for player in analysis.roster().ok_or("no roster")? {
        let slot = player.player.lobby_player_slot;
        let pawns = states
            .changes(slot)
            .iter()
            .filter_map(|(_, frame)| frame.and_then(|frame| frame.pawn));
        let mut alive = pawns.filter(|pawn| pawn.is_alive).peekable();
        assert!(alive.peek().is_some(), "{name}: slot {slot}: never alive");
        assert!(
            alive.all(|pawn| pawn.health.current > 0),
            "{name}: slot {slot}: alive without health"
        );
        assert!(
            states
                .cooldowns(slot, bounds.victory_tick)
                .iter()
                .all(Option::is_some),
            "{name}: slot {slot}: a signature slot without an ability"
        );
    }
    Ok(())
}

fn compare_bridge_pickups(
    analysis: &ReplayAnalysis,
    summary: &MatchSummary,
    name: &str,
) -> TestResult {
    let mut by_player = BTreeMap::<_, BTreeMap<_, u32>>::new();
    for event in analysis.transcript().ok_or("no transcript")? {
        if let MatchEventKind::BridgeBuffPickedUp { player, buff } = event.kind {
            let buffs = by_player.entry(player.lobby_player_slot).or_default();
            *buffs.entry(buff).or_default() += 1;
        }
    }
    for player in &summary.players {
        let slot = player.player_slot;
        assert_eq!(
            by_player.remove(&slot).unwrap_or_default(),
            bridge_buffs(player),
            "{name}: bridge pickups for slot {slot}"
        );
    }
    assert!(
        by_player.is_empty(),
        "{name}: pickups with an unrecognized lobby slot"
    );
    Ok(())
}

fn compare_melee(analysis: &ReplayAnalysis, name: &str) -> TestResult {
    let mut outgoing = BTreeMap::new();
    for metric in [
        PlayerMetric::LightMeleeHits,
        PlayerMetric::HeavyMeleeHits,
        PlayerMetric::TimesParried,
    ] {
        for hit in analysis.player_series(metric).ok_or("no outgoing melee")? {
            *outgoing
                .entry((hit.tick, hit.subject.team.opponent()))
                .or_insert(0) += hit.amount;
        }
    }
    let mut incoming = BTreeMap::new();
    for hit in analysis
        .player_series(PlayerMetric::IncomingMeleeAttacks)
        .ok_or("no incoming melee")?
    {
        *incoming.entry((hit.tick, hit.subject.team)).or_insert(0) += hit.amount;
    }
    assert_eq!(
        outgoing, incoming,
        "{name}: melee contacts by tick and defending team"
    );
    Ok(())
}

fn compare(recording: &CorpusDemo) -> TestResult<summary::Report> {
    let name = recording.file_name();
    let plan = ReplayPlan::new(METRICS.map(Metric::from).into_iter().chain([
        PlayerMetric::LightMeleeHits.into(),
        PlayerMetric::HeavyMeleeHits.into(),
        PlayerMetric::TimesParried.into(),
        PlayerMetric::IncomingMeleeAttacks.into(),
        ObjectiveMetric::MidBossSpawns.into(),
        Metric::TeamNetWorth,
        Metric::PlayerNetWorth,
    ]))
    .with_player_identities()
    .with_match_start_time()
    .with_match_clock()
    .with_ability_cooldowns()
    .with_player_counters()
    .with_world_objectives([])
    .with_transcript();
    let mut file = soular_replay_file::open(&recording.path)?;
    let mut bytes_read = 0;
    let analysis = plan
        .read(CountedInput {
            file: BufReader::new(&file),
            bytes_read: &mut bytes_read,
        })
        .map_err(|error| format!("{name}: {error}"))?;
    file.rewind()?;
    let reference = reference(file)?;
    let summary = &reference.summary;
    compare_recording(&analysis, &reference, bytes_read, recording)?;
    compare_roster(&analysis, summary, &name)?;
    reference.witness.compare(&analysis, &name)?;
    reference.witness.compare_rift(&analysis, &name)?;
    reference.witness.compare_rejuvenator(&analysis, &name)?;
    assert_eq!(
        (
            analysis.bounds().victory_tick,
            analysis.bounds().winner.map(MatchTeam::team)
        ),
        (
            summary.victory.tick,
            Team::from_signed(summary.victory.winning_team)
        ),
        "{name}"
    );
    assert_eq!(
        analysis.bounds().winner.map(MatchTeam::team),
        Team::from_signed(summary.winning_team + FIRST_ENTITY_TEAM),
        "{name}: the summary's winner"
    );
    let server_start = reference.server_start_tick.ok_or("no server start tick")?;
    let interval = analysis.tick_interval_seconds().ok_or("no tick interval")?;
    assert!(
        interval.to_bits() & F32_FRACTION_BITS == 0
            && server_start.0 + analysis.bounds().victory_tick.0 < 1 << f32::MANTISSA_DIGITS,
        "{name}: the match clock is exact, an interval of {interval} s and server ticks \
         through {server_start:?} + victory"
    );
    compare_melee(&analysis, &name)?;
    compare_net_worth(&analysis, &name)?;
    compare_type_set_values(&analysis, &name)?;
    compare_bridge_pickups(&analysis, summary, &name)?;
    let bosses = analysis
        .objective_series(ObjectiveMetric::MidBossSpawns)
        .ok_or("no objective series")?;
    assert_eq!(
        bosses.iter().map(|row| row.tick).collect::<Vec<_>>(),
        reference.boss_spawns,
        "{name}"
    );
    let world = analysis.world_objectives().ok_or("no world objectives")?;
    assert_eq!(
        world
            .events()
            .iter()
            .filter(|event| event.kind == WorldEventKind::MidBossArrived)
            .map(|event| event.tick)
            .collect::<Vec<_>>(),
        reference.boss_spawns,
        "{name}: Mid Boss world timeline"
    );
    super::spectator_timers::compare_recorded_death(&analysis, recording)?;
    compare_credit(&analysis, summary, &METRICS, &name)?;
    summary::Report::new(&analysis, summary, recording, &reference.witness)
}

fn compare_credit(
    analysis: &ReplayAnalysis,
    summary: &MatchSummary,
    metrics: &[PlayerMetric],
    name: &str,
) -> TestResult {
    for &metric in metrics {
        let series = analysis.player_series(metric).ok_or("no player series")?;
        let mut totals = BTreeMap::<LobbyPlayerSlot, u64>::new();
        for row in series {
            assert!(
                summary
                    .player_by_slot(row.subject.lobby_player_slot)
                    .is_some(),
                "{name}: unknown slot"
            );
            *totals.entry(row.subject.lobby_player_slot).or_default() += u64::from(row.amount);
        }
        for player in &summary.players {
            let slot = player.player_slot;
            assert_eq!(
                totals.get(&slot).copied().unwrap_or_default(),
                credit(player, metric)?,
                "{name}: {metric:?} for slot {slot}"
            );
        }
    }
    Ok(())
}

fn reports() -> Result<&'static [summary::Report], String> {
    static REPORTS: OnceLock<Result<Vec<summary::Report>, String>> = OnceLock::new();
    REPORTS
        .get_or_init(|| {
            let scan = || -> TestResult<Vec<summary::Report>> {
                let corpus = Corpus::open_workspace()?;
                try_in_parallel(&corpus.present_demos(DemoSelection::All)?, compare)
            };
            match panic::catch_unwind(scan) {
                Ok(result) => result.map_err(|error| error.to_string()),
                Err(payload) => Err(payload
                    .downcast_ref::<String>()
                    .cloned()
                    .or_else(|| {
                        payload
                            .downcast_ref::<&str>()
                            .map(|text| (*text).to_owned())
                    })
                    .unwrap_or_else(|| "the scan panicked".to_owned())),
            }
        })
        .as_deref()
        .map_err(Clone::clone)
}

#[test]
fn selected_metrics_match_independent_replay_summaries_and_objective_messages() -> TestResult {
    reports()?;
    Ok(())
}

#[test]
fn golden_statue_buffs_can_be_read_without_a_transcript_or_roster() -> TestResult {
    let Some(recording) = Corpus::open_workspace()?.regression_demo()? else {
        return Ok(());
    };
    let metric = PlayerMetric::GoldenStatueBuffs;
    let replay = ReplayPlan::new([metric]).open(&recording.path)?;
    assert!(replay.transcript().is_none());
    assert!(replay.player_identities().is_none());
    assert_eq!(replay.scan_statistics().entity_class_count, 3);
    let summary = MatchSummary::read(&recording.path)?;
    compare_credit(&replay, &summary, &[metric], &recording.file_name())
}

#[test]
fn objective_only_analysis_skips_player_classes_and_unrequested_messages() -> TestResult {
    let Some(recording) = Corpus::open_workspace()?.regression_demo()? else {
        return Ok(());
    };
    let analysis = ReplayPlan::new([ObjectiveMetric::MidBossSpawns]).open(&recording.path)?;
    assert_eq!(analysis.scan_statistics().entity_class_count, 1);
    assert_eq!(analysis.scan_statistics().decoded_message_count, 1);
    assert_eq!(analysis.start_time(), None);
    assert!(analysis.player_series(PlayerMetric::Deaths).is_none());
    Ok(())
}

#[test]
fn match_clock_matches_recorded_pause_updates_and_keeps_every_tick_seekable() -> TestResult {
    let corpus = Corpus::open_workspace()?;
    let plan = ReplayPlan::new(std::iter::empty::<Metric>()).with_match_clock();
    for (id, expected) in [
        (
            110_397_592,
            &[
                (10_097, 11_304, 157.734_38_f32),
                (11_938, 13_878, 167.640_63),
            ][..],
        ),
        (139_906_674, &[(100_746, 102_896, 1_574.125)][..]),
        (121_154_871, &[][..]),
    ] {
        let Some(recording) = corpus.selected_demo(MatchId(id))? else {
            continue;
        };
        let replay = plan.open(&recording.path)?;
        let clock = replay.match_clock().ok_or("no match clock")?;
        assert_eq!(replay.scan_statistics().entity_class_count, 1);
        assert_eq!(replay.scan_statistics().decoded_message_count, 1);
        assert_eq!(
            clock.pauses().collect::<Vec<_>>(),
            expected
                .iter()
                .map(|&(start, resume, _)| MatchPause {
                    start: GameTick(start),
                    resume: Some(GameTick(resume)),
                })
                .collect::<Vec<_>>(),
            "{id}"
        );
        let interval = replay.tick_interval_seconds().ok_or("no interval")?;
        for &(start, resume, seconds) in expected.iter().rev() {
            for tick in [
                resume + 1,
                resume,
                resume - 1,
                start.midpoint(resume),
                start,
                start - 1,
            ] {
                let expected_seconds = match tick {
                    tick if tick < start => seconds - interval,
                    tick if tick > resume => seconds + interval,
                    _ => seconds,
                };
                assert_eq!(
                    clock.seconds_at(GameTick(tick)).to_bits(),
                    expected_seconds.to_bits(),
                    "{id} tick {tick}"
                );
                assert_eq!(
                    clock.is_paused_at(GameTick(tick)),
                    (start..resume).contains(&tick),
                    "{id} tick {tick}"
                );
            }
        }
    }
    Ok(())
}

#[test]
fn progress_positions_advance_without_reading_past_victory_and_can_cancel() -> TestResult {
    let Some(recording) = Corpus::open_workspace()?.regression_demo()? else {
        return Ok(());
    };
    let plan = ReplayPlan::new([ObjectiveMetric::MidBossSpawns]);
    let mut positions = Vec::new();
    let mut observed_match_id = None;
    let analysis = plan.analyze_demo(Demo::open(&recording.path)?, |status| {
        positions.push(status.input_offset_bytes);
        if status.match_id.is_some() {
            observed_match_id = status.match_id;
        }
        ControlFlow::Continue(())
    })?;
    assert_eq!(observed_match_id, Some(recording.manifest_entry.match_id));
    assert!(positions.len() > 1);
    assert!(
        positions
            .windows(2)
            .all(|positions| positions[0] < positions[1])
    );
    assert!(positions.last().is_some_and(|&position| {
        position <= analysis.scan_statistics().input_offset_bytes
            && position < recording.manifest_entry.size_bytes
    }));
    assert!(matches!(
        plan.analyze_demo(Demo::open(&recording.path)?, |_| ControlFlow::Break(())),
        Err(AnalysisError::Canceled)
    ));
    Ok(())
}

#[test]
fn net_worth_follows_the_pawn_until_the_controller_publishes_after_reconnect() -> TestResult {
    let Some(demo) = Corpus::open_workspace()?.selected_demo(MatchId(110_912_667))? else {
        return Ok(());
    };
    let replay = ReplayPlan::new([Metric::PlayerNetWorth]).open(&demo.path)?;
    let history = replay.player_net_worth().ok_or("missing net worth")?;
    for (tick, expected) in [
        (69_161, 23_027),
        (97_064, 23_751),
        (97_066, 23_751),
        (97_403, 23_758),
        (98_655, 23_791),
        (99_089, 23_805),
        (99_208, 23_809),
    ] {
        let value = history
            .iter()
            .rfind(|row| row.tick.0 <= tick && row.player.lobby_player_slot == LobbyPlayerSlot(1))
            .and_then(|row| row.net_worth);
        assert_eq!(value, Some(expected), "slot 1 at tick {tick}");
    }
    Ok(())
}

#[test]
fn team_net_worth_matches_controller_state_after_an_independent_seek() -> TestResult {
    let Some(recording) = Corpus::open_workspace()?.regression_demo()? else {
        return Ok(());
    };
    let analysis =
        ReplayPlan::new([Metric::TeamNetWorth, Metric::PlayerNetWorth]).open(&recording.path)?;
    assert_eq!(analysis.scan_statistics().entity_class_count, 3);
    let tick = GameTick(analysis.bounds().first_tick.0 + super::ticks_in(&analysis, 600)?);
    let state = analysis
        .team_net_worth()
        .ok_or("no team net worth")?
        .iter()
        .rfind(|row| row.tick <= tick)
        .ok_or("missing live team net worth")?;

    let mut reader = Demo::open(&recording.path)?.into_entity_reader(EntityOptions {
        classes: ClassFilter::only([PLAYER_CONTROLLER_CLASS_NAME]),
        ..Default::default()
    });
    reader.seek(tick)?;
    let entities = reader.entities().ok_or("no controller state")?;
    let schema = entities.schema();
    let class = schema
        .class_by_name(PLAYER_CONTROLLER_CLASS_NAME)
        .ok_or("no controller class")?;
    let side = schema.field_key(PLAYER_CONTROLLER_CLASS_NAME, "m_iTeamNum")?;
    let slot = schema.field_key(PLAYER_CONTROLLER_CLASS_NAME, "m_unLobbyPlayerSlot")?;
    let net_worth = schema.field_key(
        PLAYER_CONTROLLER_CLASS_NAME,
        "m_PlayerDataGlobal.m_iGoldNetWorth",
    )?;
    let player_net_worth = analysis.player_net_worth().ok_or("no player net worth")?;
    for team in MatchTeam::ALL {
        let values: Vec<_> = entities
            .entities_by_class(class.class_id)
            .filter(|entity| {
                entity.value(&side).and_then(|value| value.as_unsigned())
                    == Some(u64::from(team.team().0))
                    && entity
                        .value(&slot)
                        .and_then(|value| value.as_unsigned())
                        .is_some_and(|slot| slot > 0 && slot < 255)
            })
            .map(|entity| -> TestResult<u64> {
                let slot = entity
                    .value(&slot)
                    .and_then(|value| value.as_unsigned())
                    .ok_or("no lobby slot")?;
                let slot = LobbyPlayerSlot(u32::try_from(slot)?);
                let value = entity
                    .value(&net_worth)
                    .and_then(|value| value.as_signed())
                    .ok_or("no net worth")?;
                let value = u32::try_from(value)?;
                let sample = player_net_worth
                    .iter()
                    .rfind(|row| row.tick <= tick && row.player.lobby_player_slot == slot)
                    .ok_or("no player net worth sample")?;
                assert_eq!(sample.net_worth, Some(value));
                Ok(u64::from(value))
            })
            .collect::<Result<_, _>>()?;
        assert_eq!(values.len(), 6);
        assert_eq!(state.total(team), Some(values.into_iter().sum()));
    }
    Ok(())
}

fn victory_excerpt(file: &File, replay: &ReplayAnalysis) -> TestResult<(u64, DemoWriter)> {
    let victory = replay.bounds().victory_tick;
    let mut frames = FrameReader::new(BufReader::new(file))?;
    let mut excerpt = DemoWriter::new();
    let mut first_after_victory = None;
    while let Some(frame) = frames.next_frame()? {
        if frame.offset_bytes >= replay.scan_statistics().input_offset_bytes {
            break;
        }
        if frame.kind == CommandKind::FileHeader {
            excerpt.frame(frame.kind.id(), u32::MAX, frames.read_body()?);
        } else if let Tick::Game(tick) = frame.tick
            && tick >= victory
        {
            if tick > victory {
                first_after_victory.get_or_insert(frame.offset_bytes);
            }
            excerpt.frame(frame.kind.id(), tick.0, frames.read_body()?);
        }
    }
    Ok((
        first_after_victory.ok_or("no frame after victory")?,
        excerpt,
    ))
}

fn check_metadata_only_scan(replay: &ReplayAnalysis, excerpt: &DemoWriter) -> TestResult {
    let directory = TemporaryDirectory::new("match-start")?;
    let raw = directory.path().join("victory.dem");
    let archive = soular_replay_file::archive_path(&raw);
    std::fs::write(&raw, excerpt.as_bytes())?;
    soular_replay_file::compress(
        File::create(&archive)?,
        excerpt.as_bytes(),
        u64::try_from(excerpt.size_bytes())?,
    )?;
    for path in [raw, archive] {
        let metadata = MatchStart::open(path)?.ok_or("missing match metadata")?;
        assert_eq!(Some(metadata.start_time), replay.start_time());
        assert_eq!(Some(metadata.match_id), replay.match_id());
        assert_eq!(metadata.game_version, replay.game_version());
    }
    Ok(())
}

#[test]
fn later_controller_updates_cannot_rewrite_combat_or_counters_at_victory() -> TestResult {
    let Some(recording) = Corpus::open_workspace()?.regression_demo()? else {
        return Ok(());
    };
    let metrics = [
        PlayerMetric::LightMeleeHits,
        PlayerMetric::HeavyMeleeHits,
        PlayerMetric::MeleeParries,
        PlayerMetric::TimesParried,
        PlayerMetric::IncomingMeleeAttacks,
    ];
    let plan = ReplayPlan::new(metrics)
        .with_match_start_time()
        .with_player_counters()
        .with_spatial(SpatialDetail::Core);
    let mut file = soular_replay_file::open(&recording.path)?;
    let full = plan.read(BufReader::new(&file))?;
    let victory = full.bounds().victory_tick;
    file.rewind()?;
    let (end, excerpt) = victory_excerpt(&file, &full)?;
    file.rewind()?;
    let prefix = plan.read(BufReader::new(file).take(end))?;
    assert_eq!(prefix.start_time(), None);
    assert_eq!(full.start_time(), Some(1_794_433_697));
    check_metadata_only_scan(&full, &excerpt)?;
    for metric in metrics {
        assert_eq!(prefix.player_series(metric), full.player_series(metric));
    }
    let earlier_travel = prefix
        .spatial()
        .ok_or("no travel in prefix")?
        .player_travel();
    let full_travel = full.spatial().ok_or("no travel")?.player_travel();
    assert!(earlier_travel.eq(full_travel));
    let counters = full.player_counters().ok_or("no counters")?;
    let earlier = prefix.player_counters().ok_or("no counters in prefix")?;
    for slot in (1..=12).map(LobbyPlayerSlot) {
        let changes = counters.changes(slot);
        let published = changes.partition_point(|(tick, _)| *tick <= victory);
        assert_eq!(
            earlier.changes(slot),
            &changes[..published],
            "slot {slot:?}"
        );
    }
    let slot = LobbyPlayerSlot(9);
    for (delay, damage, healing) in [
        (0, 112_009, 73_998),
        (2, 112_009, 73_998),
        (3, 112_026, 74_013),
    ] {
        let totals = counters
            .at(slot, GameTick(victory.0 + delay))
            .ok_or("no totals")?;
        assert_eq!(totals.hero_damage, Some(damage));
        assert_eq!(totals.hero_healing, Some(healing));
    }
    Ok(())
}

#[test]
fn a_complete_frame_prefix_without_victory_is_truncated() -> TestResult {
    let Some(recording) = Corpus::open_workspace()?.regression_demo()? else {
        return Ok(());
    };
    let mut frames =
        FrameReader::new(BufReader::new(soular_replay_file::reader(&recording.path)?))?;
    let cut_offset_bytes = loop {
        let frame = frames.next_frame()?.ok_or("no game packet")?;
        if frame.kind == CommandKind::Packet {
            break frame.offset_bytes;
        }
    };
    drop(frames);
    let input = BufReader::new(soular_replay_file::reader(&recording.path)?).take(cut_offset_bytes);
    let result = ReplayPlan::new([PlayerMetric::Deaths]).read(input);
    assert!(matches!(
        result,
        Err(AnalysisError::MissingVictory {
            end: Some(DemoEnd::Truncated)
        })
    ));
    Ok(())
}

#[test]
fn a_second_schema_inside_the_demo_is_a_schema_change() -> TestResult {
    let Some(recording) = Corpus::open_workspace()?.regression_demo()? else {
        return Ok(());
    };
    let bytes = soular_replay_file::read(&recording.path)?;
    let mut frames = FrameReader::new(bytes.as_slice())?;
    let mut copy = DemoWriter::new();
    let mut schema_frames = Vec::new();
    let mut is_inserted = false;
    while let Some(frame) = frames.next_frame()? {
        let start = usize::try_from(frame.offset_bytes)?;
        let body = frames.read_body()?.to_vec();
        let stored = &bytes[start..usize::try_from(frames.offset_bytes())?];
        copy.bytes(stored);
        if matches!(frame.kind, CommandKind::SendTables | CommandKind::ClassInfo) {
            schema_frames.push((frame.kind, body));
        } else if !is_inserted
            && frame.kind == CommandKind::Packet
            && let Tick::Game(GameTick(tick)) = frame.tick
        {
            for (kind, body) in &schema_frames {
                copy.frame(kind.id(), tick, body);
            }
            copy.bytes(stored);
            is_inserted = true;
        }
    }
    assert_eq!(schema_frames.len(), 2, "one frame of each schema kind");
    let error = ReplayPlan::new(
        [Metric::TeamNetWorth, Metric::PlayerNetWorth, Metric::Roster]
            .into_iter()
            .chain(METRICS.map(Metric::from)),
    )
    .with_player_counters()
    .with_match_clock()
    .with_ability_cooldowns()
    .with_transcript()
    .with_world_objectives([])
    .with_spatial(SpatialDetail::WithTroopers)
    .read(copy.as_bytes())
    .err()
    .ok_or("the copy with a second schema was read")?;
    assert!(
        matches!(error, AnalysisError::SchemaChanged { .. }),
        "{error}"
    );
    Ok(())
}
