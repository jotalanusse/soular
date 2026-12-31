use std::collections::BTreeMap;
use std::ops::RangeInclusive;
use std::time::Duration;

use soular_analysis::{
    GameTick, HeroLife, LobbyPlayerSlot, MatchEventKind, MatchTeam, ObjectiveKind, PlayerMetric,
    PlayerTotals, ReplayAnalysis, Team,
};
use soular_corpus::CorpusDemo;
use soular_match_summary::{
    Death, FIRST_ENTITY_TEAM, MatchSummary, Objective, Pause, PeriodicStats, Player,
    is_within_the_second_after,
};
use soular_test_support::{Allowance, TestResult};

use super::{GOLDEN_STATUE_BUFF, reports};

const NET_WORTH: Allowance = Allowance {
    differing_count: 61,
    max_shortfall: 106,
    max_excess: 2,
};
const TEAM_NET_WORTH: Allowance = Allowance {
    differing_count: 47,
    max_shortfall: 192,
    max_excess: 2,
};
const EXACT: Allowance = Allowance {
    differing_count: 0,
    max_shortfall: 0,
    max_excess: 0,
};
const LAST_HITS: Allowance = Allowance {
    differing_count: 17,
    max_shortfall: 2,
    max_excess: 1,
};
const SAMPLE_WINDOW_TICKS: u32 = 198;
const NET_WORTH_SAMPLES: Allowance = Allowance {
    differing_count: 96,
    max_shortfall: 646,
    max_excess: 24,
};
const HERO_DAMAGE_SAMPLES: Allowance = Allowance {
    differing_count: 21,
    max_shortfall: 1_599,
    max_excess: 0,
};
const HERO_HEALING_SAMPLES: Allowance = Allowance {
    differing_count: 60,
    max_shortfall: 731,
    max_excess: 0,
};
const OBJECTIVE_DAMAGE_SAMPLES: Allowance = Allowance {
    differing_count: 4,
    max_shortfall: 2_192,
    max_excess: 0,
};
const RESPAWN_EXCEPTION_COUNT: usize = 39;
const RESPAWN_EXCEPTION_TICKS: f64 = 1.0;

#[derive(Debug)]
pub(super) struct Report {
    case: String,
    tick_interval_seconds: f32,
    clock_seconds_at_victory: f32,
    duration_s: u32,
    players: Vec<PlayerReport>,
    teams: Vec<TeamReport>,
    pauses: Vec<OurPause>,
    summary_pauses: Vec<Pause>,
    losses: Vec<OurLoss>,
    base_guardian_clears: [Vec<GameTick>; 2],
    objectives: Vec<Objective>,
}

impl Report {
    pub(super) fn new(
        analysis: &ReplayAnalysis,
        summary: &MatchSummary,
        recording: &CorpusDemo,
        witness: &super::witness::Witness,
    ) -> TestResult<Self> {
        let clock = analysis.match_clock().ok_or("no match clock")?;
        let case = format!(
            "match {} ({})",
            recording.manifest_entry.match_id, recording.manifest_entry.game_version
        );
        let bounds = analysis.bounds();
        let ticks: Vec<GameTick> = (bounds.first_tick.0..=bounds.victory_tick.0)
            .map(GameTick)
            .collect();
        let players = summary
            .players
            .iter()
            .map(|player| PlayerReport::new(analysis, summary, player, &ticks, &case, witness))
            .collect::<TestResult<_>>()?;
        let team_net_worth = analysis
            .team_net_worth()
            .ok_or("no team net worth")?
            .last()
            .ok_or("no team net worth")?;
        let teams = MatchTeam::ALL
            .into_iter()
            .map(|team| {
                Ok(TeamReport {
                    team,
                    net_worth: team_net_worth.total(team),
                    expected_worth: summary.victory_net_worth(summary.players.iter().filter(
                        |player| {
                            Team::from_signed(player.team + FIRST_ENTITY_TEAM) == Some(team.team())
                        },
                    ))?,
                })
            })
            .collect::<TestResult<_>>()?;
        let pauses = clock
            .pauses()
            .map(|pause| OurPause {
                start_seconds: clock.seconds_at(pause.start),
                duration_ticks: pause.resume.map(|resume| resume.0 - pause.start.0),
            })
            .collect();
        let world = analysis.world_objectives().ok_or("no world objectives")?;
        let losses = world
            .structure_losses()
            .iter()
            .map(|loss| OurLoss {
                tick: loss.tick,
                kind: loss.kind,
                owner: loss.owner,
                lane: loss.lane.map(|lane| lane.0),
                seconds: clock.seconds_at(loss.tick),
            })
            .collect();
        Ok(Self {
            case,
            tick_interval_seconds: analysis.tick_interval_seconds().ok_or("no interval")?,
            clock_seconds_at_victory: clock.seconds_at(analysis.bounds().victory_tick),
            duration_s: summary.duration_s,
            players,
            teams,
            pauses,
            summary_pauses: summary.match_pauses.clone(),
            losses,
            base_guardian_clears: witness.base_guardian_clears_through(bounds.victory_tick),
            objectives: summary.objectives.clone(),
        })
    }
}

#[derive(Debug)]
struct PlayerReport {
    slot: LobbyPlayerSlot,
    net_worth: Option<u32>,
    net_worth_history: Vec<(GameTick, Option<u32>)>,
    expected_worth: RangeInclusive<u64>,
    final_sample: PeriodicStats,
    samples: Vec<(Option<GameTick>, PeriodicStats)>,
    totals: Option<PlayerTotals>,
    counter_history: Vec<(GameTick, PlayerTotals)>,
    last_hits: u32,
    deaths: Vec<OurDeath>,
    summary_deaths: Vec<Death>,
    statue_seconds: Vec<f32>,
    statue_times: Vec<u32>,
}

impl PlayerReport {
    fn new(
        analysis: &ReplayAnalysis,
        summary: &MatchSummary,
        player: &Player,
        ticks: &[GameTick],
        case: &str,
        witness: &super::witness::Witness,
    ) -> TestResult<Self> {
        let slot = player.player_slot;
        let clock = analysis.match_clock().ok_or("no match clock")?;
        let victory_tick = analysis.bounds().victory_tick;
        let counters = analysis.player_counters().ok_or("no player counters")?;
        let history: Vec<(GameTick, Option<u32>)> = analysis
            .player_net_worth()
            .ok_or("no player net worth")?
            .iter()
            .filter(|row| row.player.lobby_player_slot == slot)
            .map(|row| (row.tick, row.net_worth))
            .collect();
        let mut statue_seconds: Vec<f32> = analysis
            .player_series(PlayerMetric::GoldenStatueBuffs)
            .ok_or("no player series")?
            .iter()
            .filter(|row| row.subject.lobby_player_slot == slot)
            .flat_map(|row| {
                std::iter::repeat_n(
                    clock.seconds_at(row.tick),
                    usize::try_from(row.amount).unwrap_or_default(),
                )
            })
            .collect();
        statue_seconds.sort_by(f32::total_cmp);
        let mut statue_times: Vec<u32> = player
            .power_up_buffs
            .iter()
            .filter(|buff| buff.r#type.contains(GOLDEN_STATUE_BUFF))
            .flat_map(|buff| buff.pickup_times_s.iter().copied())
            .collect();
        statue_times.sort_unstable();
        let team = Team::from_signed(player.team + FIRST_ENTITY_TEAM)
            .and_then(MatchTeam::from_team)
            .ok_or("missing team")?;
        let samples = player
            .stats
            .iter()
            .enumerate()
            .map(|(index, stats)| {
                let stamp = f64::from(stats.time_stamp_s);
                let reached =
                    ticks.partition_point(|&tick| f64::from(clock.seconds_at(tick)) < stamp);
                let tick = ticks.get(reached).copied();
                let mut expected = *stats;
                if index + 1 == player.stats.len() {
                    expected.net_worth = expected.net_worth.min(player.net_worth);
                }
                if let Some(tick) = tick
                    && !is_published(&history, tick, expected.net_worth)
                    && let Some(balance) =
                        witness.seasonal_balance(tick, slot, team, expected.net_worth)
                {
                    assert_eq!(
                        value_at(&history, tick),
                        Some(balance),
                        "{case}, slot {slot}, tick {tick:?}: controller balance with Six Geese"
                    );
                    expected.net_worth = balance;
                }
                (tick, expected)
            })
            .collect();
        Ok(Self {
            slot,
            net_worth: value_at(&history, victory_tick),
            net_worth_history: history,
            expected_worth: summary.victory_net_worth([player])?,
            final_sample: *player.stats.last().ok_or("no periodic statistics")?,
            samples,
            totals: counters.changes(slot).last().map(|&(_, totals)| totals),
            counter_history: counters.changes(slot).to_vec(),
            last_hits: player.last_hits,
            deaths: OurDeath::of_player(analysis, slot, case)?,
            summary_deaths: player.death_details.clone(),
            statue_seconds,
            statue_times,
        })
    }

    fn counter_history(
        &self,
        counter: fn(&PlayerTotals) -> Option<u32>,
    ) -> Vec<(GameTick, Option<u32>)> {
        self.counter_history
            .iter()
            .map(|(tick, totals)| (*tick, counter(totals)))
            .collect()
    }
}

#[derive(Debug)]
struct TeamReport {
    team: MatchTeam,
    net_worth: Option<u64>,
    expected_worth: RangeInclusive<u64>,
}

#[derive(Debug)]
struct OurDeath {
    seconds: f32,
    killer: Option<LobbyPlayerSlot>,
    respawn_seconds: Option<f32>,
}

impl OurDeath {
    fn of_player(
        analysis: &ReplayAnalysis,
        slot: LobbyPlayerSlot,
        case: &str,
    ) -> TestResult<Vec<Self>> {
        let clock = analysis.match_clock().ok_or("no match clock")?;
        let hero_states = analysis.hero_states().ok_or("no hero states")?;
        let killers: Vec<_> = analysis
            .transcript()
            .ok_or("no transcript")?
            .iter()
            .filter_map(|event| {
                if let MatchEventKind::HeroKilled { victim, killer } = event.kind
                    && victim.lobby_player_slot == slot
                {
                    Some(killer.map(|killer| killer.lobby_player_slot))
                } else {
                    None
                }
            })
            .collect();
        let death_ticks: Vec<GameTick> = analysis
            .player_series(PlayerMetric::Deaths)
            .ok_or("no player series")?
            .iter()
            .filter(|row| row.subject.lobby_player_slot == slot)
            .map(|row| row.tick)
            .collect();
        if killers.len() != death_ticks.len() {
            return Err(format!(
                "{case}, slot {slot}: {} deaths, {} transcript kills",
                death_ticks.len(),
                killers.len()
            )
            .into());
        }
        Ok(death_ticks
            .into_iter()
            .zip(killers)
            .map(|(tick, killer)| {
                let deadline = hero_states
                    .changes(slot)
                    .iter()
                    .filter(|(change, _)| *change >= tick)
                    .find_map(|(_, frame)| match frame.as_ref()?.life {
                        HeroLife::Dead {
                            respawn_time: Some(deadline),
                        } => Some(deadline),
                        HeroLife::Dead { respawn_time: None } | HeroLife::Alive => None,
                    });
                Self {
                    seconds: clock.seconds_at(tick),
                    killer,
                    respawn_seconds: deadline.map(|deadline| deadline - clock.game_time_at(tick)),
                }
            })
            .collect())
    }
}

#[derive(Debug)]
struct OurLoss {
    tick: GameTick,
    kind: ObjectiveKind,
    owner: MatchTeam,
    lane: Option<i16>,
    seconds: f32,
}

#[derive(Debug)]
struct OurPause {
    start_seconds: f32,
    duration_ticks: Option<u32>,
}

fn value_at(history: &[(GameTick, Option<u32>)], tick: GameTick) -> Option<u32> {
    let end = history.partition_point(|(change, _)| *change <= tick);
    history.get(end.checked_sub(1)?)?.1
}

fn whole_seconds(seconds: f64) -> Option<u64> {
    Duration::try_from_secs_f64(seconds)
        .ok()
        .map(|duration| duration.as_secs())
}

fn is_published(history: &[(GameTick, Option<u32>)], tick: GameTick, sample: u32) -> bool {
    let start = history
        .partition_point(|(change, _)| *change <= tick)
        .saturating_sub(1);
    history[start..]
        .iter()
        .take_while(|(change, _)| change.0 <= tick.0 + SAMPLE_WINDOW_TICKS)
        .any(|(_, value)| *value == Some(sample))
}

fn check_respawn_rounding(
    differences: impl IntoIterator<Item = (String, f64, f64)>,
) -> Result<(), String> {
    let mut exceptions = Vec::new();
    let mut outside = Vec::new();
    for (case, difference, tick_seconds) in differences {
        if (-0.5 - RESPAWN_EXCEPTION_TICKS * tick_seconds..-0.5).contains(&difference) {
            exceptions.push(format!("{case}: {difference} seconds"));
        } else if !(-0.5..0.5).contains(&difference) {
            outside.push(format!("{case}: {difference} seconds"));
        }
    }
    if outside.is_empty() && exceptions.len() <= RESPAWN_EXCEPTION_COUNT {
        Ok(())
    } else {
        Err(format!(
            "respawn durations: {} exceptions, {RESPAWN_EXCEPTION_COUNT} allowed; outside: {outside:#?}; exceptions: {exceptions:#?}",
            exceptions.len()
        ))
    }
}

fn objective_kind(team_objective_id: i32) -> Option<(ObjectiveKind, Option<i16>)> {
    let (kind, lane) = match team_objective_id {
        1 => (ObjectiveKind::Guardian, Some(1)),
        3 => (ObjectiveKind::Guardian, Some(4)),
        4 => (ObjectiveKind::Guardian, Some(6)),
        5 => (ObjectiveKind::Walker, Some(1)),
        7 => (ObjectiveKind::Walker, Some(4)),
        8 => (ObjectiveKind::Walker, Some(6)),
        9 => (ObjectiveKind::Patron, None),
        10 | 11 => (ObjectiveKind::DestroyableBuilding, None),
        12 => (ObjectiveKind::BaseGuardian, Some(1)),
        14 => (ObjectiveKind::BaseGuardian, Some(4)),
        15 => (ObjectiveKind::BaseGuardian, Some(6)),
        _ => return None,
    };
    Some((kind, lane))
}

#[test]
fn net_worth_at_victory_tracks_the_final_sample_and_settled_balance() -> TestResult {
    let reports = reports()?;
    if let Some(failure) = NET_WORTH.differences_outside(
        "player net worth",
        reports.iter().flat_map(|report| {
            report.players.iter().map(|player| {
                (
                    format!("{}, slot {}", report.case, player.slot),
                    player.net_worth.map(u64::from),
                    player.expected_worth.clone(),
                )
            })
        }),
    ) {
        panic!("{failure}");
    }
    if let Some(failure) = TEAM_NET_WORTH.differences_outside(
        "team net worth",
        reports.iter().flat_map(|report| {
            report.teams.iter().map(|team| {
                (
                    format!("{}, {:?}", report.case, team.team),
                    team.net_worth,
                    team.expected_worth.clone(),
                )
            })
        }),
    ) {
        panic!("{failure}");
    }
    Ok(())
}

#[test]
fn published_player_counters_reach_the_summary_totals_during_finalization() -> TestResult {
    type Counter = fn(&PlayerTotals) -> Option<u32>;
    type Total = fn(&PlayerReport) -> u32;
    let reports = reports()?;
    let counters: [(&str, Counter, Total, Allowance); 4] = [
        (
            "hero damage",
            |totals| totals.hero_damage,
            |player| player.final_sample.player_damage,
            EXACT,
        ),
        (
            "hero healing",
            |totals| totals.hero_healing,
            |player| player.final_sample.player_healing,
            EXACT,
        ),
        (
            "objective damage",
            |totals| totals.objective_damage,
            |player| player.final_sample.boss_damage,
            EXACT,
        ),
        (
            "last hits",
            |totals| totals.last_hits,
            |player| player.last_hits,
            LAST_HITS,
        ),
    ];
    for (check, ours, valve, allowance) in counters {
        assert_within(
            check,
            reports.iter().flat_map(|report| {
                report.players.iter().map(move |player| {
                    (
                        format!("{}, slot {}", report.case, player.slot),
                        player.totals.as_ref().and_then(ours).map(u64::from),
                        u64::from(valve(player)),
                    )
                })
            }),
            allowance,
        );
    }
    Ok(())
}

#[test]
fn periodic_samples_follow_the_analysis_within_a_window_after_their_stamp() -> TestResult {
    type History = fn(&PlayerReport) -> Vec<(GameTick, Option<u32>)>;
    type Sample = fn(&PeriodicStats) -> u32;
    let reports = reports()?;
    let metrics: [(&str, History, Sample, Allowance); 4] = [
        (
            "net worth samples",
            |player| player.net_worth_history.clone(),
            |stats| stats.net_worth,
            NET_WORTH_SAMPLES,
        ),
        (
            "hero damage samples",
            |player| player.counter_history(|totals| totals.hero_damage),
            |stats| stats.player_damage,
            HERO_DAMAGE_SAMPLES,
        ),
        (
            "hero healing samples",
            |player| player.counter_history(|totals| totals.hero_healing),
            |stats| stats.player_healing,
            HERO_HEALING_SAMPLES,
        ),
        (
            "objective damage samples",
            |player| player.counter_history(|totals| totals.objective_damage),
            |stats| stats.boss_damage,
            OBJECTIVE_DAMAGE_SAMPLES,
        ),
    ];
    for (check, history, sample, allowance) in metrics {
        let mut unpublished = Vec::new();
        for report in reports {
            for player in &report.players {
                let history = history(player);
                for (tick, stats) in &player.samples {
                    let Some(tick) = *tick else { continue };
                    let valve = sample(stats);
                    if !is_published(&history, tick, valve) {
                        unpublished.push((
                            format!(
                                "{}, slot {}, sample at {} seconds",
                                report.case, player.slot, stats.time_stamp_s
                            ),
                            value_at(&history, tick).map(u64::from),
                            u64::from(valve),
                        ));
                    }
                }
            }
        }
        assert_within(check, unpublished, allowance);
    }
    Ok(())
}

#[test]
fn the_match_clock_at_victory_rounds_half_up_to_the_summary_duration() -> TestResult {
    for report in reports()? {
        assert_eq!(
            whole_seconds(f64::from(report.clock_seconds_at_victory) + 0.5),
            Some(u64::from(report.duration_s)),
            "{}: clock {} seconds at victory",
            report.case,
            report.clock_seconds_at_victory
        );
    }
    Ok(())
}

#[test]
fn recorded_pauses_match_the_summary_pauses() -> TestResult {
    for report in reports()? {
        let case = &report.case;
        let summary_pauses: Vec<&Pause> = report
            .summary_pauses
            .iter()
            .filter(|pause| pause.pause_duration_s > 0)
            .collect();
        assert_eq!(
            report.pauses.len(),
            summary_pauses.len(),
            "{case}: pause count"
        );
        for (ours, valve) in report.pauses.iter().zip(summary_pauses) {
            assert_eq!(
                whole_seconds(f64::from(ours.start_seconds)),
                Some(u64::from(valve.game_time_s)),
                "{case}: pause at {} seconds",
                ours.start_seconds
            );
            let duration_ticks = ours.duration_ticks.ok_or("a pause never resumes")?;
            assert_eq!(
                whole_seconds(f64::from(duration_ticks) * f64::from(report.tick_interval_seconds)),
                Some(u64::from(valve.pause_duration_s)),
                "{case}: pause at {} seconds lasts {duration_ticks} ticks",
                ours.start_seconds
            );
        }
    }
    Ok(())
}

#[test]
fn each_death_matches_the_summary_time_killer_and_respawn_duration() -> TestResult {
    let mut respawn_differences = Vec::new();
    for report in reports()? {
        for player in &report.players {
            let case = format!("{}, slot {}", report.case, player.slot);
            assert_eq!(
                player.deaths.len(),
                player.summary_deaths.len(),
                "{case}: deaths"
            );
            for (ours, valve) in player.deaths.iter().zip(&player.summary_deaths) {
                let time = valve.game_time_s;
                assert!(
                    is_within_the_second_after(ours.seconds, time),
                    "{case}: death at {} seconds, Valve {time}",
                    ours.seconds
                );
                let valve_killer = Some(valve.killer_player_slot)
                    .filter(|killer| *killer != LobbyPlayerSlot(0) && *killer != player.slot);
                assert_eq!(
                    ours.killer, valve_killer,
                    "{case}: death at {time} seconds, Valve's killer"
                );
                let respawn_seconds = ours.respawn_seconds.ok_or_else(|| {
                    format!("{case}: death at {time} seconds has no respawn time")
                })?;
                respawn_differences.push((
                    format!("{case}: respawn after the death at {time} seconds"),
                    f64::from(respawn_seconds) - f64::from(valve.death_duration_s),
                    f64::from(report.tick_interval_seconds),
                ));
            }
        }
    }
    check_respawn_rounding(respawn_differences)?;
    Ok(())
}

#[test]
fn respawn_rounding_rejects_a_tick_past_the_half_second_above() {
    let tick_seconds = 1.0 / 64.0;
    let seeded = 0.5 + tick_seconds;
    assert!(seeded <= 0.515_625, "the bound before AN-103 passed it");
    assert!(check_respawn_rounding([("seeded".to_owned(), seeded, tick_seconds)]).is_err());
    assert!(check_respawn_rounding([("measured".to_owned(), -seeded, tick_seconds)]).is_ok());
}

#[test]
fn structure_losses_match_the_summary_objectives() -> TestResult {
    for report in reports()? {
        let case = &report.case;
        let mut ours = BTreeMap::<_, Vec<&OurLoss>>::new();
        for loss in &report.losses {
            ours.entry((loss.kind, loss.owner, loss.lane))
                .or_default()
                .push(loss);
        }
        let mut clears = [Vec::new(), Vec::new()];
        for (&(kind, owner, _), losses) in &mut ours {
            losses.sort_by_key(|loss| loss.tick);
            if kind == ObjectiveKind::BaseGuardian {
                *losses = losses.iter().skip(1).step_by(2).copied().collect();
                clears[owner.opponent().index()].extend(losses.iter().map(|loss| loss.tick));
            }
        }
        for ticks in &mut clears {
            ticks.sort_unstable();
        }
        assert_eq!(
            clears, report.base_guardian_clears,
            "{case}: the second base guardian loss must clear a lane for the opposing team"
        );
        ours.retain(|_, losses| !losses.is_empty());
        let mut valve = BTreeMap::<_, Vec<u32>>::new();
        for objective in &report.objectives {
            let Some((kind, lane)) = objective_kind(objective.team_objective_id) else {
                continue;
            };
            let owner = Team::from_signed(objective.team + FIRST_ENTITY_TEAM)
                .and_then(MatchTeam::from_team)
                .ok_or("an objective of no team")?;
            if objective.destroyed_time_s == 0 {
                if kind == ObjectiveKind::BaseGuardian {
                    ours.remove(&(kind, owner, lane));
                }
                continue;
            }
            valve
                .entry((kind, owner, lane))
                .or_default()
                .push(objective.destroyed_time_s);
        }
        assert_eq!(
            ours.iter()
                .map(|(key, losses)| (*key, losses.len()))
                .collect::<Vec<_>>(),
            valve
                .iter()
                .map(|(key, times)| (*key, times.len()))
                .collect::<Vec<_>>(),
            "{case}: losses by kind, owner and lane"
        );
        for (key, losses) in &ours {
            let times = valve.get_mut(key).ok_or("a loss Valve does not list")?;
            times.sort_unstable();
            for (loss, &valve) in losses.iter().zip(times.iter()) {
                let ours = loss.seconds;
                assert!(
                    is_within_the_second_after(ours, valve),
                    "{case}: {key:?} lost at {ours} seconds, Valve {valve}"
                );
            }
        }
    }
    Ok(())
}

#[test]
fn golden_statue_times_match_the_summary_pickup_times() -> TestResult {
    for report in reports()? {
        for player in &report.players {
            assert_eq!(
                player
                    .statue_seconds
                    .iter()
                    .map(|&seconds| whole_seconds(f64::from(seconds)))
                    .collect::<Vec<_>>(),
                player
                    .statue_times
                    .iter()
                    .map(|&time| Some(u64::from(time)))
                    .collect::<Vec<_>>(),
                "{}, slot {}: golden statue pickups",
                report.case,
                player.slot
            );
        }
    }
    Ok(())
}

fn assert_within(
    check: &str,
    comparisons: impl IntoIterator<Item = (String, Option<u64>, u64)>,
    allowance: Allowance,
) {
    if let Some(failure) = allowance.differences_beyond(check, comparisons) {
        panic!("{failure}");
    }
}
