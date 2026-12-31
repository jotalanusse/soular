use std::collections::{BTreeMap, BTreeSet};
use std::ops::{ControlFlow, RangeInclusive};
use std::panic::{self, AssertUnwindSafe};
use std::sync::{Arc, OnceLock};

use gpui::{VisualTestContext, px, size};

use soular_analysis::{HeroId, HeroLife, Lane, LobbyPlayerSlot, MatchEventKind, MatchTeam, Team};
use soular_corpus::{Corpus, CorpusDemo, DemoSelection, try_in_parallel};
use soular_demo::Demo;
use soular_demo::protos::ProtoSet;
use soular_match_summary::{
    Death, FIRST_ENTITY_TEAM, MatchSummary, Player, is_within_the_second_after,
};
use soular_test_support::{Allowance, TestResult};

use super::{critical_health, open_test_window, show_replay};
use crate::format::Clock;
use crate::replay::lanes::{self, roster_by_lane};
use crate::replay::layout::optional_count;
use crate::replay::load::{OpenedReplay, map_artwork, replay_plan};
use crate::replay::map::tests::{EndedBridgeBuff, ended_bridge_buffs, map_heroes, verify_markers};
use crate::replay::model::PreparedReplay;
use crate::replay::model::events::{EventRole, TranscriptEvent};
use crate::replay::model::statistics::tests::Expectations;
use crate::replay::model::statistics::{Scope, Statistic};
use crate::replay::transcript::named_heroes;

const RESPAWN_READING_SECONDS: f32 = 4.0;
const EXACT: Allowance = Allowance {
    differing_count: 0,
    max_shortfall: 0,
    max_excess: 0,
};
const NET_WORTH: Allowance = Allowance {
    differing_count: 45,
    max_shortfall: 106,
    max_excess: 2,
};
const TEAM_NET_WORTH: Allowance = Allowance {
    differing_count: 33,
    max_shortfall: 192,
    max_excess: 2,
};
const LAST_HITS: Allowance = Allowance {
    differing_count: 12,
    max_shortfall: 1,
    max_excess: 1,
};
const TEAM_LAST_HITS: Allowance = Allowance {
    differing_count: 12,
    max_shortfall: 1,
    max_excess: 1,
};
const DASHBOARD_TOTALS: [(Statistic, Allowance, Allowance); 8] = [
    (Statistic::Kills, EXACT, EXACT),
    (Statistic::Deaths, EXACT, EXACT),
    (Statistic::Assists, EXACT, EXACT),
    (Statistic::NetWorth, NET_WORTH, TEAM_NET_WORTH),
    (Statistic::HeroDamage, EXACT, EXACT),
    (Statistic::HeroHealing, EXACT, EXACT),
    (Statistic::ObjectiveDamage, EXACT, EXACT),
    (Statistic::LastHits, LAST_HITS, TEAM_LAST_HITS),
];
const SCOREBOARD_ROWS: [&str; 12] = [
    "scoreboard-player-1",
    "scoreboard-player-2",
    "scoreboard-player-3",
    "scoreboard-player-4",
    "scoreboard-player-5",
    "scoreboard-player-6",
    "scoreboard-player-7",
    "scoreboard-player-8",
    "scoreboard-player-9",
    "scoreboard-player-10",
    "scoreboard-player-11",
    "scoreboard-player-12",
];

pub(in crate::replay) struct DemoReport {
    case: String,
    markers: CheckOutcome,
    pub(super) critical_health: CheckOutcome,
    drawn_overview: CheckOutcome,
    respawn_timers: CheckOutcome,
    statistics: CheckOutcome,
    pub(super) record: CheckOutcome,
    victory_clock: String,
    duration_s: u32,
    map_heroes: Option<BTreeMap<LobbyPlayerSlot, BTreeSet<HeroId>>>,
    summary_heroes: BTreeMap<LobbyPlayerSlot, HeroId>,
    ended_bridge_buffs: Option<Vec<EndedBridgeBuff>>,
    player_totals: Vec<Total>,
    team_totals: Vec<Total>,
    lanes: BTreeMap<(MatchTeam, &'static str), BTreeSet<LobbyPlayerSlot>>,
    summary_lanes: BTreeMap<(MatchTeam, &'static str), BTreeSet<LobbyPlayerSlot>>,
    unresolved_lanes: Vec<(LobbyPlayerSlot, Option<Lane>)>,
    deaths: BTreeMap<LobbyPlayerSlot, Vec<KillRow>>,
    summary_deaths: BTreeMap<LobbyPlayerSlot, Vec<Death>>,
    structure_rows: BTreeMap<StructureKey, Vec<f32>>,
    structure_markers: BTreeMap<StructureKey, Vec<f32>>,
    summary_structures: BTreeMap<StructureKey, Vec<u32>>,
}

impl DemoReport {
    fn new(recording: &CorpusDemo) -> TestResult<Self> {
        let entry = recording.manifest_entry;
        let case = format!("match {} ({})", entry.match_id, entry.game_version);
        let summary = MatchSummary::read(&recording.path)?;
        let demo = Demo::open(&recording.path)?;
        let artwork = map_artwork(demo.info());
        let info = demo.info().clone();
        let replay = replay_plan(artwork)
            .with_player_identities()
            .with_match_start_time()
            .analyze_demo(demo, |_| ControlFlow::Continue(()))?;
        let statistics = Expectations::read(&replay, &[]);
        let expected_record = super::record::Expectations::read(&replay)?;
        let (prepared, record) = PreparedReplay::prepare(replay, artwork, Some(info));
        let loaded = OpenedReplay {
            record: record.map(Arc::new),
            path: recording.path.clone(),
            replay: Arc::new(prepared),
        };
        let prepared = &loaded.replay;
        let (structure_rows, structure_markers) = structures(prepared);
        Ok(Self {
            markers: outcome(|| verify_markers(&recording.file_name(), prepared))
                .map_err(|failure| format!("{case}: {failure}")),
            critical_health: outcome(|| critical_health::check(recording, prepared))
                .map_err(|failure| format!("{case}: {failure}")),
            drawn_overview: outcome(|| check_drawn_overview(&loaded, &summary))
                .map_err(|failure| format!("{case}: {failure}")),
            respawn_timers: outcome(|| check_drawn_respawn_timers(&loaded, &summary))
                .map_err(|failure| format!("{case}: {failure}")),
            record: outcome(|| expected_record.check(&loaded, &summary))
                .map_err(|failure| format!("{case}: {failure}")),
            statistics: outcome(|| {
                statistics?.check(prepared);
                super::charts::rolling::check_windows(prepared);
                Ok(())
            })
            .map_err(|failure| format!("{case}: {failure}")),
            victory_clock: Clock(prepared.elapsed_seconds(prepared.time.victory)).to_string(),
            duration_s: summary.duration_s,
            map_heroes: map_heroes(prepared)?,
            summary_heroes: summary
                .players
                .iter()
                .map(|player| (player.player_slot, player.hero_id))
                .collect(),
            ended_bridge_buffs: ended_bridge_buffs(prepared)?,
            player_totals: player_totals(prepared, &summary)?,
            team_totals: team_totals(prepared, &summary)?,
            lanes: lanes(prepared),
            summary_lanes: summary_lanes(&summary, prepared)?,
            unresolved_lanes: unresolved_lanes(prepared),
            deaths: deaths(prepared),
            summary_deaths: summary
                .players
                .iter()
                .map(|player| (player.player_slot, player.death_details.clone()))
                .collect(),
            structure_rows,
            structure_markers,
            summary_structures: summary_structures(prepared, &summary)?,
            case,
        })
    }
}

struct Total {
    subject: String,
    statistic: Statistic,
    shown: Option<u64>,
    valve: RangeInclusive<u64>,
}

struct KillRow {
    seconds: f32,
    heroes: [Option<LobbyPlayerSlot>; 2],
}

type StructureKey = (EventRole, Option<MatchTeam>, Option<&'static str>);
type CheckOutcome = Result<(), String>;

pub(in crate::replay) fn reports() -> Result<&'static [DemoReport], String> {
    static REPORTS: OnceLock<Result<Vec<DemoReport>, String>> = OnceLock::new();
    REPORTS
        .get_or_init(|| {
            outcome(|| {
                let corpus = Corpus::open_workspace()?;
                try_in_parallel(
                    &corpus.present_demos(DemoSelection::Tracked)?,
                    DemoReport::new,
                )
            })
        })
        .as_deref()
        .map_err(Clone::clone)
}

pub(super) fn assert_passed(
    check: &str,
    outcome: impl Fn(&DemoReport) -> &CheckOutcome,
) -> TestResult {
    let failures: Vec<&String> = reports()?
        .iter()
        .filter_map(|report| outcome(report).as_ref().err())
        .collect();
    assert!(failures.is_empty(), "{check}: {failures:#?}");
    Ok(())
}

fn check_drawn_respawn_timers(loaded: &OpenedReplay, summary: &MatchSummary) -> TestResult {
    let prepared = &loaded.replay;
    let mut cx = crate::test_support::test_context();
    let (window, view) = open_test_window(&mut cx)?;
    cx.simulate_window_resize(window, size(px(1480.0), px(2400.0)));
    show_replay(
        &mut cx,
        &view,
        OpenedReplay {
            record: None,
            path: loaded.path.clone(),
            replay: Arc::clone(prepared),
        },
    )?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    let clock = prepared.clock();
    let tick_seconds = f64::from(clock.interval_seconds());
    let mut death_ticks = BTreeMap::<_, Vec<_>>::new();
    for &event in &prepared.transcript {
        if let TranscriptEvent::Action(action) = event
            && let MatchEventKind::HeroKilled { victim, .. } = action.kind
        {
            death_ticks
                .entry(victim.lobby_player_slot)
                .or_default()
                .push(event.tick());
        }
    }
    let mut wrong = Vec::new();
    for player in &summary.players {
        let slot = player.player_slot;
        let ticks = death_ticks.get(&slot).map_or(&[][..], Vec::as_slice);
        assert_eq!(
            ticks.len(),
            player.death_details.len(),
            "slot {}: deaths",
            slot.0
        );
        let changes = prepared.hero_states().changes(slot);
        for (&tick, death) in ticks.iter().zip(&player.death_details) {
            let death_time = clock.game_time_at(tick);
            let next = changes.partition_point(|(at, _)| *at <= tick);
            let shown = std::iter::once((tick, prepared.hero_at(slot, tick)))
                .chain(changes[next..].iter().copied())
                .take_while(|(at, _)| {
                    *at <= prepared.time.victory
                        && clock.game_time_at(*at) - death_time <= RESPAWN_READING_SECONDS
                })
                .find_map(|(at, frame)| {
                    matches!(
                        frame?.life,
                        HeroLife::Dead {
                            respawn_time: Some(_)
                        }
                    )
                    .then_some(at)
                });
            let Some(shown) = shown else {
                wrong.push(format!("slot {}, death at {tick}: no countdown", slot.0));
                continue;
            };
            view.update(&mut cx, |view, cx| view.pin_tick(shown, cx))?;
            cx.refresh()?;
            let valve = f64::from(death.death_duration_s);
            let elapsed = f64::from(clock.game_time_at(shown) - death_time);
            let lowest = (valve - 0.5 - tick_seconds - elapsed).ceil();
            let highest = (valve + 0.5 - elapsed).ceil();
            if !std::iter::successors(Some(lowest), |seconds| Some(seconds + 1.0))
                .take_while(|seconds| *seconds <= highest)
                .any(|seconds| {
                    let selector = format!("lineup-respawn-{}-{seconds}", slot.0);
                    visual
                        .debug_bounds(crate::test_support::selector(selector))
                        .is_some()
                })
            {
                wrong.push(format!(
                    "slot {}, death at {tick}, drawn at {shown}: not {lowest} to {highest}",
                    slot.0
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    Ok(())
}

fn check_victory(prepared: &PreparedReplay, summary: &MatchSummary) -> TestResult {
    let Some((TranscriptEvent::Victory { tick, winner }, earlier)) =
        prepared.transcript.split_last()
    else {
        return Err("the last event is not a match win".into());
    };
    assert!(
        earlier
            .iter()
            .all(|event| !matches!(event, TranscriptEvent::Victory { .. }))
    );
    assert_eq!(*tick, summary.victory.tick);
    assert_eq!(
        Some(winner.team()),
        Team::from_signed(summary.winning_team + FIRST_ENTITY_TEAM)
    );
    Ok(())
}

fn check_drawn_overview(loaded: &OpenedReplay, summary: &MatchSummary) -> TestResult {
    let prepared = &loaded.replay;
    check_victory(prepared, summary)?;
    let mut cx = crate::test_support::test_context();
    let (window, view) = open_test_window(&mut cx)?;
    cx.simulate_window_resize(window, size(px(1480.0), px(2400.0)));
    show_replay(
        &mut cx,
        &view,
        OpenedReplay {
            record: None,
            path: loaded.path.clone(),
            replay: Arc::clone(prepared),
        },
    )?;
    view.update(&mut cx, |view, cx| view.pin_tick(prepared.time.victory, cx))?;
    cx.refresh()?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    let mut expected = vec![
        "replay-tabs".to_owned(),
        "match-clock-time".to_owned(),
        "replay-playback-card".to_owned(),
        "match-events-heading".to_owned(),
        format!("transcript-victory-{}", summary.victory.tick.0),
    ];
    let mut fallback_names = Vec::new();
    for player in &summary.players {
        let slot = player.player_slot.0;
        let name = prepared.player_name(player.player_slot);
        if name == "Player" || name == format!("Slot {slot}") {
            fallback_names.push(format!("slot {slot}: {name}"));
        }
        expected.extend([
            format!("lineup-player-{slot}"),
            format!("lineup-portrait-{slot}"),
            format!("scoreboard-player-{slot}"),
            format!("score-portrait-{slot}"),
            format!("score-{slot}-kills-{}", player.kills),
            format!("score-{slot}-deaths-{}", player.deaths),
            format!("score-{slot}-assists-{}", player.assists),
        ]);
    }
    let snapshot = prepared.snapshot(prepared.time.victory);
    for (entry, shown) in prepared.roster.iter().zip(&snapshot.players) {
        let slot = entry.player.lobby_player_slot.0;
        let damage = optional_count(shown.score.hero_damage);
        let healing = optional_count(shown.score.hero_healing);
        expected.extend([
            format!("score-{slot}-hero-damage-{damage}"),
            format!("score-{slot}-hero-healing-{healing}"),
        ]);
    }
    let missing: Vec<_> = expected
        .into_iter()
        .filter(|selector| {
            visual
                .debug_bounds(crate::test_support::selector(selector.clone()))
                .is_none()
        })
        .collect();
    assert!(missing.is_empty(), "not drawn: {missing:#?}");
    assert!(
        fallback_names.is_empty(),
        "fallback names: {fallback_names:#?}"
    );
    Ok(())
}

fn outcome<T>(run: impl FnOnce() -> TestResult<T>) -> Result<T, String> {
    match panic::catch_unwind(AssertUnwindSafe(run)) {
        Ok(result) => result.map_err(|error| error.to_string()),
        Err(payload) => Err(payload
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| {
                payload
                    .downcast_ref::<&str>()
                    .map(|text| (*text).to_owned())
            })
            .unwrap_or_else(|| "the check panicked".to_owned())),
    }
}

fn team_of(player: &Player) -> Option<MatchTeam> {
    Team::from_signed(player.team + FIRST_ENTITY_TEAM).and_then(MatchTeam::from_team)
}

fn valve_total(
    summary: &MatchSummary,
    player: &Player,
    statistic: Statistic,
) -> TestResult<RangeInclusive<u64>> {
    let last = player.stats.last().ok_or("no periodic statistics")?;
    let value = match statistic {
        Statistic::Kills => player.kills,
        Statistic::Deaths => player.deaths,
        Statistic::Assists => player.assists,
        Statistic::NetWorth => return Ok(summary.victory_net_worth([player])?),
        Statistic::HeroDamage => last.player_damage,
        Statistic::HeroHealing => last.player_healing,
        Statistic::ObjectiveDamage => last.boss_damage,
        Statistic::LastHits => player.last_hits,
        Statistic::DistanceTraveled
        | Statistic::LightMeleeHits
        | Statistic::HeavyMeleeHits
        | Statistic::MeleeParries
        | Statistic::TimesParried
        | Statistic::ParryRate
        | Statistic::BagSouls
        | Statistic::CurrentHealth
        | Statistic::MaximumHealth
        | Statistic::GoldenStatueBuffs
        | Statistic::BridgeBuffs
        | Statistic::Rejuvenators
        | Statistic::TeamCohesion
        | Statistic::RiftsWon => return Err(format!("no summary total for {statistic:?}").into()),
    };
    Ok(u64::from(value)..=u64::from(value))
}

fn final_value(prepared: &PreparedReplay, scope: Scope, statistic: Statistic) -> Option<u64> {
    prepared
        .statistics
        .series(scope, statistic)
        .samples
        .last()?
        .value
}

fn player_totals(prepared: &PreparedReplay, summary: &MatchSummary) -> TestResult<Vec<Total>> {
    let mut totals = Vec::new();
    for player in &summary.players {
        let slot = player.player_slot;
        for (statistic, ..) in DASHBOARD_TOTALS {
            let shown = final_value(prepared, Scope::Player(slot), statistic);
            totals.push(Total {
                subject: format!("slot {slot}"),
                statistic,
                shown,
                valve: valve_total(summary, player, statistic)?,
            });
        }
    }
    Ok(totals)
}

fn team_totals(prepared: &PreparedReplay, summary: &MatchSummary) -> TestResult<Vec<Total>> {
    let mut totals = Vec::new();
    for team in MatchTeam::ALL {
        for (statistic, ..) in DASHBOARD_TOTALS {
            let shown = final_value(prepared, Scope::Team(team), statistic);
            let mut valve = 0..=0;
            for player in summary
                .players
                .iter()
                .filter(|player| team_of(player) == Some(team))
            {
                let amount = valve_total(summary, player, statistic)?;
                valve = (valve.start() + amount.start())..=(valve.end() + amount.end());
            }
            totals.push(Total {
                subject: format!("{team:?}"),
                statistic,
                shown,
                valve,
            });
        }
    }
    Ok(totals)
}

fn lanes(
    prepared: &PreparedReplay,
) -> BTreeMap<(MatchTeam, &'static str), BTreeSet<LobbyPlayerSlot>> {
    let mut lanes = BTreeMap::new();
    for team in MatchTeam::ALL {
        for (lane, indices) in lanes::Lane::ALL
            .into_iter()
            .zip(roster_by_lane(prepared, team))
        {
            if !indices.is_empty() {
                lanes.insert(
                    (team, lane.name()),
                    indices
                        .into_iter()
                        .map(|index| prepared.roster[index].player.lobby_player_slot)
                        .collect(),
                );
            }
        }
    }
    lanes
}

fn unresolved_lanes(prepared: &PreparedReplay) -> Vec<(LobbyPlayerSlot, Option<Lane>)> {
    let map_lanes = lanes::map_lanes(
        prepared.artwork,
        prepared.roster.iter().map(|player| player.original_lane),
    );
    prepared
        .roster
        .iter()
        .filter(|player| {
            let lane = player.original_lane;
            let artwork = prepared.artwork;
            lane.and_then(|lane| artwork?.lane_colors.get(&lane))
                .is_none()
                || lane.and_then(|lane| artwork?.lane_name(lane)).is_none()
                || lanes::Lane::from_id(lane, &map_lanes) == lanes::Lane::Unassigned
        })
        .map(|player| (player.player.lobby_player_slot, player.original_lane))
        .collect()
}

fn summary_lanes(
    summary: &MatchSummary,
    prepared: &PreparedReplay,
) -> TestResult<BTreeMap<(MatchTeam, &'static str), BTreeSet<LobbyPlayerSlot>>> {
    let map_lanes = lanes::map_lanes(
        prepared.artwork,
        prepared.roster.iter().map(|player| player.original_lane),
    );
    let mut lanes = BTreeMap::<_, BTreeSet<_>>::new();
    for player in &summary.players {
        let lane = i16::try_from(player.assigned_lane).ok().map(Lane);
        let lane = lanes::Lane::from_id(lane, &map_lanes);
        let team = team_of(player).ok_or("a summary player of no team")?;
        lanes
            .entry((team, lane.name()))
            .or_default()
            .insert(player.player_slot);
    }
    Ok(lanes)
}

fn deaths(prepared: &PreparedReplay) -> BTreeMap<LobbyPlayerSlot, Vec<KillRow>> {
    let mut deaths = BTreeMap::<_, Vec<_>>::new();
    for &event in &prepared.transcript {
        let TranscriptEvent::Action(action) = event else {
            continue;
        };
        let MatchEventKind::HeroKilled { victim, .. } = action.kind else {
            continue;
        };
        deaths
            .entry(victim.lobby_player_slot)
            .or_default()
            .push(KillRow {
                seconds: prepared.clock().seconds_at(event.tick()),
                heroes: named_heroes(event),
            });
    }
    deaths
}

fn structures(
    prepared: &PreparedReplay,
) -> (
    BTreeMap<StructureKey, Vec<f32>>,
    BTreeMap<StructureKey, Vec<f32>>,
) {
    let mut rows = BTreeMap::<_, Vec<_>>::new();
    for event in &prepared.transcript {
        if let TranscriptEvent::StructureDestroyed(structure) = event
            && structure.role != EventRole::BaseGuardian
        {
            let lane = matches!(structure.role, EventRole::Guardian | EventRole::Walker)
                .then_some(structure.lane)
                .flatten();
            rows.entry((structure.role, Some(structure.owner), lane))
                .or_default()
                .push(prepared.clock().seconds_at(structure.tick));
        }
    }
    let mut markers = BTreeMap::<_, Vec<_>>::new();
    for event in &prepared.events {
        if matches!(
            event.role,
            EventRole::Guardian | EventRole::Walker | EventRole::Shrine | EventRole::Patron
        ) {
            markers
                .entry((event.role, event.owner, None))
                .or_default()
                .push(prepared.clock().seconds_at(event.tick));
        }
    }
    (rows, markers)
}

fn summary_structures(
    prepared: &PreparedReplay,
    summary: &MatchSummary,
) -> TestResult<BTreeMap<StructureKey, Vec<u32>>> {
    let mut structures = BTreeMap::<_, Vec<_>>::new();
    for objective in summary
        .objectives
        .iter()
        .filter(|objective| objective.destroyed_time_s > 0)
    {
        let Some((role, lane)) = objective_role(objective.team_objective_id) else {
            continue;
        };
        let owner = Team::from_signed(objective.team + FIRST_ENTITY_TEAM)
            .and_then(MatchTeam::from_team)
            .ok_or("an objective of no team")?;
        let lane = lane
            .and_then(|lane| lanes::Lane::of_map(Lane(lane), prepared.artwork))
            .map(lanes::Lane::name);
        structures
            .entry((role, Some(owner), lane))
            .or_default()
            .push(objective.destroyed_time_s);
    }
    Ok(structures)
}

fn objective_role(team_objective_id: i32) -> Option<(EventRole, Option<i16>)> {
    let (role, lane) = match team_objective_id {
        1 => (EventRole::Guardian, Some(1)),
        3 => (EventRole::Guardian, Some(4)),
        4 => (EventRole::Guardian, Some(6)),
        5 => (EventRole::Walker, Some(1)),
        7 => (EventRole::Walker, Some(4)),
        8 => (EventRole::Walker, Some(6)),
        9 => (EventRole::Patron, None),
        10 | 11 => (EventRole::Shrine, None),
        _ => return None,
    };
    Some((role, lane))
}

fn minutes_and_seconds(seconds: u32) -> String {
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

#[test]
fn every_dashboard_statistic_matches_the_analysis_in_every_tracked_demo() -> TestResult {
    assert_passed("statistics", |report| &report.statistics)
}

#[test]
fn the_lineup_respawn_timer_of_each_death_shows_the_summary_duration() -> TestResult {
    assert_passed("respawn timers", |report| &report.respawn_timers)
}

#[test]
fn every_tracked_demo_draws_valve_scores_and_each_player_at_victory() -> TestResult {
    assert_passed("drawn Overview", |report| &report.drawn_overview)
}

#[test]
fn recorded_builds_project_markers_with_their_own_artwork() -> TestResult {
    assert_passed("map markers", |report| &report.markers)
}

#[test]
fn the_summary_duration_matches_the_victory_clock_or_is_one_second_longer() -> TestResult {
    let mut differences = Vec::new();
    for report in reports()? {
        let valve = report.duration_s;
        let expected = [valve, valve.saturating_sub(1)].map(minutes_and_seconds);
        if !expected.contains(&report.victory_clock) {
            differences.push(format!(
                "{}: clock at victory {}, Valve {valve} seconds",
                report.case, report.victory_clock
            ));
        }
    }
    assert!(differences.is_empty(), "{differences:#?}");
    Ok(())
}

#[test]
fn every_active_bridge_pickup_sits_on_an_authored_bridge_site() -> TestResult {
    let mut ended_count = 0;
    let mut unshown = Vec::new();
    for report in reports()? {
        let buffs = report
            .ended_bridge_buffs
            .as_ref()
            .ok_or_else(|| format!("{}: no map", report.case))?;
        assert!(!buffs.is_empty(), "{}: no bridge buff ended", report.case);
        ended_count += buffs.len();
        unshown.extend(buffs.iter().filter(|buff| !buff.was_shown).map(|buff| {
            format!(
                "{}: {:?} buff ended at tick {}",
                report.case, buff.kind, buff.tick
            )
        }));
    }
    assert!(
        unshown.is_empty(),
        "{} of {ended_count} ended bridge buffs were not shown on an authored site: {unshown:#?}",
        unshown.len()
    );
    Ok(())
}

#[test]
fn the_map_shows_the_summary_hero_of_every_player() -> TestResult {
    for report in reports()? {
        let map_heroes = report
            .map_heroes
            .as_ref()
            .ok_or_else(|| format!("{}: no map", report.case))?;
        let summary_heroes: BTreeMap<_, _> = report
            .summary_heroes
            .iter()
            .map(|(&slot, &hero)| (slot, BTreeSet::from([hero])))
            .collect();
        assert_eq!(
            map_heroes, &summary_heroes,
            "{}: heroes by slot",
            report.case
        );
    }
    Ok(())
}

#[test]
fn the_dashboard_totals_match_the_summary_after_counter_publication() -> TestResult {
    let reports = reports()?;
    let mut failures = Vec::new();
    for (statistic, player_allowance, team_allowance) in DASHBOARD_TOTALS {
        for (scope, allowance, totals) in [
            (
                "player",
                player_allowance,
                reports
                    .iter()
                    .map(|report| (report, &report.player_totals))
                    .collect::<Vec<_>>(),
            ),
            (
                "team",
                team_allowance,
                reports
                    .iter()
                    .map(|report| (report, &report.team_totals))
                    .collect(),
            ),
        ] {
            failures.extend(allowance.differences_outside(
                &format!("{scope} {}", statistic.label()),
                totals.into_iter().flat_map(|(report, totals)| {
                    totals
                        .iter()
                        .filter(move |total| total.statistic == statistic)
                        .map(|total| {
                            (
                                format!("{}, {}", report.case, total.subject),
                                total.shown,
                                total.valve.clone(),
                            )
                        })
                }),
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    Ok(())
}

#[test]
fn the_lane_grouping_puts_every_player_under_the_summary_lane() -> TestResult {
    for report in reports()? {
        assert!(
            report
                .lanes
                .keys()
                .all(|(_, lane)| *lane != lanes::Lane::Unassigned.name()),
            "{}: players without a lane: {:?}",
            report.case,
            report.lanes
        );
        assert_eq!(
            report.lanes, report.summary_lanes,
            "{}: players by team and lane",
            report.case
        );
    }
    Ok(())
}

#[test]
fn every_rostered_lane_has_a_name_and_colour_in_the_game_files_and_a_lineup_group() -> TestResult {
    for report in reports()? {
        assert_eq!(
            report.unresolved_lanes,
            [],
            "{}: players by lane",
            report.case
        );
    }
    Ok(())
}

#[test]
fn the_transcript_names_the_summary_killer_of_every_death() -> TestResult {
    for report in reports()? {
        for (slot, valve) in &report.summary_deaths {
            let case = format!("{}, slot {slot}", report.case);
            let rows = report.deaths.get(slot).map_or(&[][..], Vec::as_slice);
            assert_eq!(rows.len(), valve.len(), "{case}: hero kill rows");
            for (row, death) in rows.iter().zip(valve) {
                let time = death.game_time_s;
                assert!(
                    is_within_the_second_after(row.seconds, time),
                    "{case}: row at {} seconds, Valve's death at {time}",
                    row.seconds
                );
                let [actor, target] = row.heroes;
                let (victim, killer) = match target {
                    Some(target) => (Some(target), actor),
                    None => (actor, None),
                };
                assert_eq!(
                    victim,
                    Some(*slot),
                    "{case}: death at {time} seconds names the victim"
                );
                let valve_killer = Some(death.killer_player_slot)
                    .filter(|killer| *killer != LobbyPlayerSlot(0) && killer != slot);
                assert_eq!(
                    killer, valve_killer,
                    "{case}: death at {time} seconds, Valve's killer"
                );
            }
        }
        assert!(
            report
                .deaths
                .keys()
                .all(|slot| report.summary_deaths.contains_key(slot)),
            "{}: a kill row of a player the summary does not list",
            report.case
        );
    }
    Ok(())
}

#[test]
fn structure_rows_and_markers_match_the_summary_objectives() -> TestResult {
    for report in reports()? {
        let case = &report.case;
        let counts = |groups: &BTreeMap<StructureKey, Vec<f32>>| {
            groups
                .iter()
                .map(|(key, seconds)| (*key, seconds.len()))
                .collect::<Vec<_>>()
        };
        let valve_counts = |with_lane: bool| {
            let mut counts = BTreeMap::<StructureKey, usize>::new();
            for (&(role, owner, lane), times) in &report.summary_structures {
                *counts
                    .entry((role, owner, lane.filter(|_| with_lane)))
                    .or_default() += times.len();
            }
            counts.into_iter().collect::<Vec<_>>()
        };
        assert_eq!(
            counts(&report.structure_rows),
            valve_counts(true),
            "{case}: structure rows by role, owner and lane"
        );
        assert_eq!(
            counts(&report.structure_markers),
            valve_counts(false),
            "{case}: structure markers by role and owner"
        );
        for (key, seconds) in &report.structure_rows {
            let mut seconds = seconds.clone();
            seconds.sort_by(f32::total_cmp);
            let mut times = report
                .summary_structures
                .get(key)
                .cloned()
                .unwrap_or_default();
            times.sort_unstable();
            for (&ours, &valve) in seconds.iter().zip(&times) {
                assert!(
                    is_within_the_second_after(ours, valve),
                    "{case}: {key:?} row at {ours} seconds, Valve {valve}"
                );
            }
        }
    }
    Ok(())
}

#[test]
fn a_replay_without_artwork_still_loads_its_dashboard() -> TestResult {
    let mut proto_sets = BTreeSet::new();
    let mut demos: Vec<CorpusDemo> = Vec::new();
    for demo in Corpus::open_workspace()?.present_demos(DemoSelection::Tracked)? {
        let proto_set = ProtoSet::from_game_version(demo.manifest_entry.game_version)
            .ok_or("a tracked demo has no proto set")?;
        if proto_sets.insert(proto_set.as_usize()) {
            demos.push(demo);
        }
    }
    try_in_parallel(&demos, |recording| -> TestResult {
        let case = recording.file_name();
        let summary = MatchSummary::read(&recording.path)?;
        let prepared = Arc::new(PreparedReplay::from_replay(
            replay_plan(None).open(&recording.path)?,
            None,
        ));
        assert!(prepared.map.is_none(), "{case}: a map without artwork");
        check_victory(&prepared, &summary)?;
        for team in MatchTeam::ALL {
            assert!(
                final_value(&prepared, Scope::Team(team), Statistic::DistanceTraveled)
                    .is_some_and(|value| value > 0),
                "{case}: no travel for {team:?}"
            );
        }
        let player_totals = player_totals(&prepared, &summary)?;
        for total in player_totals.iter().filter(|total| {
            matches!(
                total.statistic,
                Statistic::Kills | Statistic::Deaths | Statistic::Assists
            )
        }) {
            assert_eq!(
                total.shown,
                Some(*total.valve.start()),
                "{case}: {}, {:?}",
                total.subject,
                total.statistic
            );
        }
        let summary_deaths: usize = summary
            .players
            .iter()
            .map(|player| player.death_details.len())
            .sum();
        let kill_rows: usize = deaths(&prepared).values().map(Vec::len).sum();
        assert_eq!(kill_rows, summary_deaths, "{case}: hero kill rows");
        let shrine_rows: usize = structures(&prepared)
            .0
            .iter()
            .filter(|((role, ..), _)| *role == EventRole::Shrine)
            .map(|(_, rows)| rows.len())
            .sum();
        let summary_shrines: usize = summary_structures(&prepared, &summary)?
            .iter()
            .filter(|((role, ..), _)| *role == EventRole::Shrine)
            .map(|(_, losses)| losses.len())
            .sum();
        assert_eq!(shrine_rows, summary_shrines, "{case}: Shrine rows");
        check_dashboard_without_map(recording, &prepared)
    })?;
    Ok(())
}

fn check_dashboard_without_map(
    recording: &CorpusDemo,
    prepared: &Arc<PreparedReplay>,
) -> TestResult {
    let case = recording.file_name();
    let mut cx = crate::test_support::test_context();
    let (window, view) = open_test_window(&mut cx)?;
    show_replay(
        &mut cx,
        &view,
        OpenedReplay {
            record: None,
            path: recording.path.clone(),
            replay: Arc::clone(prepared),
        },
    )?;
    cx.simulate_window_resize(window, size(px(1480.0), px(2400.0)));
    view.update(&mut cx, |view, cx| view.pin_tick(prepared.time.start, cx))?;
    cx.refresh()?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    assert!(
        visual.debug_bounds("tactical-map").is_none(),
        "{case}: map without artwork"
    );
    for selector in [
        "replay-map-unavailable",
        "match-events-heading",
        "transcript-content-0",
    ] {
        assert!(
            visual.debug_bounds(selector).is_some(),
            "{case}: {selector} is drawn"
        );
    }
    for entry in &prepared.roster {
        let selector = usize::try_from(entry.player.lobby_player_slot.0)?
            .checked_sub(1)
            .and_then(|index| SCOREBOARD_ROWS.get(index))
            .ok_or("a roster slot outside 1 to 12")?;
        assert!(
            visual.debug_bounds(selector).is_some(),
            "{case}: {selector} is drawn"
        );
    }
    Ok(())
}
