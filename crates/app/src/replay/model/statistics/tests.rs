mod cohesion;
mod travel;

use std::collections::BTreeMap;
use std::ops::ControlFlow;

use soular_analysis::{
    GameTick, LobbyPlayerSlot, MatchEventKind, MatchTeam, Player, PlayerMetric, ReplayAnalysis,
};
use soular_corpus::Corpus;
use soular_demo::Demo;
use soular_test_support::TestResult;

use super::{Attribution, Measurement, Period, Scope, Statistic};
use crate::replay::charts::Plot;
use crate::replay::load::{map_artwork, replay_plan};
use crate::replay::model::PreparedReplay;
use crate::replay::selection::Selection;

const MELEE_PLAYERS: [LobbyPlayerSlot; 2] = [LobbyPlayerSlot(5), LobbyPlayerSlot(6)];

pub(in crate::replay) struct Expectations {
    values: Vec<(Statistic, GameTick, Scope, Option<u64>)>,
    differences: BTreeMap<Statistic, Vec<(GameTick, Option<i64>)>>,
    health: Vec<HealthChange>,
}

impl Expectations {
    pub(in crate::replay) fn read(replay: &ReplayAnalysis, ticks: &[GameTick]) -> TestResult<Self> {
        let roster: Vec<_> = replay
            .roster()
            .ok_or("no roster")?
            .iter()
            .map(|row| row.player)
            .collect();
        let mut values = Vec::new();
        let mut differences = BTreeMap::<Statistic, Vec<_>>::new();
        let mut samples = publication_ticks(replay, &roster)?;
        samples.extend_from_slice(ticks);
        samples.sort_unstable();
        samples.dedup();
        let map = replay.spatial().ok_or("missing positions")?;
        let mut travel = travel::reference(map);
        for tick in samples {
            let distances = travel(tick);
            for &statistic in Statistic::ALL {
                let mut players = BTreeMap::new();
                if statistic.attribution() == Attribution::Player {
                    for player in &roster {
                        let slot = player.lobby_player_slot;
                        let value = player_value(
                            replay,
                            *player,
                            statistic,
                            tick,
                            distances.get(&slot).copied().unwrap_or_default(),
                        )?;
                        values.push((statistic, tick, Scope::Player(slot), value));
                        players.insert(slot, value);
                    }
                }
                let [amber, sapphire] = [MatchTeam::Amber, MatchTeam::Sapphire]
                    .map(|team| team_value(replay, &roster, &players, team, statistic, tick));
                let (amber, sapphire) = (amber?, sapphire?);
                values.push((statistic, tick, Scope::Team(MatchTeam::Amber), amber));
                values.push((statistic, tick, Scope::Team(MatchTeam::Sapphire), sapphire));
                differences.entry(statistic).or_default().push((
                    tick,
                    amber
                        .zip(sapphire)
                        .and_then(|(amber, sapphire)| amber.checked_signed_diff(sapphire)),
                ));
            }
        }
        Ok(Self {
            values,
            differences,
            health: spectator_health_changes(replay, &roster)?,
        })
    }

    pub(in crate::replay) fn check(self, prepared: &PreparedReplay) {
        check_spectator_health(prepared, self.health);
        for (statistic, tick, scope, value) in self.values {
            assert_eq!(
                prepared.statistics.series(scope, statistic).value_at(tick),
                value,
                "{statistic:?}, {scope:?}, {tick}"
            );
        }
        for (statistic, samples) in self.differences {
            let amber = prepared.difference(&Selection::default(), statistic, MatchTeam::Amber);
            let sapphire =
                prepared.difference(&Selection::default(), statistic, MatchTeam::Sapphire);
            for (tick, expected) in samples {
                assert_eq!(
                    amber.value_at(tick),
                    expected,
                    "{statistic:?}, Amber, {tick}"
                );
                assert_eq!(
                    sapphire.value_at(tick),
                    expected.map(|value| -value),
                    "{statistic:?}, Sapphire, {tick}"
                );
            }
        }
    }
}

type HealthChange = (LobbyPlayerSlot, GameTick, Option<u64>, Option<u64>);

#[test]
fn every_dashboard_statistic_matches_its_replay_source_at_the_cursor() -> TestResult {
    let Some(recording) = Corpus::open_workspace()?.regression_demo()? else {
        return Ok(());
    };
    let demo = Demo::open(&recording.path)?;
    let artwork = map_artwork(demo.info());
    let replay = replay_plan(artwork).analyze_demo(demo, |_| ControlFlow::Continue(()))?;
    let pickup_tick = GameTick(21_594);
    let expected = Expectations::read(&replay, &[GameTick(pickup_tick.0 - 1), pickup_tick])?;
    let parries = recent_parry_rates(&replay)?;
    let pair = cohesion::observed_pair(&replay)?;
    let prepared = PreparedReplay::from_replay(replay, artwork);
    expected.check(&prepared);
    check_single_player_differences(&prepared);
    check_team_statistic_selection(&prepared);
    check_melee_selection(&prepared, &parries)?;
    travel::check_selection(&prepared)?;
    pair.check_selection(&prepared);
    check_bag_pickup(&prepared, pickup_tick, 119)?;
    let buffs = prepared.statistics.series(
        Scope::Player(LobbyPlayerSlot(9)),
        Statistic::GoldenStatueBuffs,
    );
    assert_eq!(buffs.value_at(GameTick(43_211)), Some(2));
    assert_eq!(buffs.value_at(GameTick(43_212)), Some(6));
    Ok(())
}

fn spectator_health_changes(
    replay: &ReplayAnalysis,
    roster: &[Player],
) -> TestResult<Vec<HealthChange>> {
    let heroes = replay.hero_states().ok_or("no hero states")?;
    Ok(roster
        .iter()
        .flat_map(|player| {
            let slot = player.lobby_player_slot;
            heroes.changes(slot).iter().map(move |&(tick, frame)| {
                let health = frame.map(|frame| frame.spectator_health);
                (
                    slot,
                    tick,
                    health.map(|health| u64::from(health.current)),
                    health
                        .and_then(|health| health.maximum)
                        .map(|maximum| u64::from(maximum.get())),
                )
            })
        })
        .collect())
}

fn check_spectator_health(prepared: &PreparedReplay, changes: Vec<HealthChange>) {
    for (slot, tick, current, maximum) in changes {
        let value = |statistic| {
            prepared
                .statistics
                .series(Scope::Player(slot), statistic)
                .value_at(tick)
        };
        assert_eq!(
            (
                value(Statistic::CurrentHealth),
                value(Statistic::MaximumHealth)
            ),
            (current, maximum),
            "health of slot {slot:?} at {tick}"
        );
    }
}

fn check_single_player_differences(prepared: &PreparedReplay) {
    let slot = LobbyPlayerSlot(1);
    let mut selection = Selection::default();
    selection.toggle(slot);
    for statistic in Statistic::available_for(Attribution::Player) {
        let player = prepared.statistics.series(Scope::Player(slot), statistic);
        let difference = prepared.difference(&selection, statistic, MatchTeam::Amber);
        for tick in std::iter::once(prepared.time.start)
            .chain(player.samples.iter().map(|sample| sample.tick))
        {
            assert_eq!(
                difference.value_at(tick),
                player
                    .value_at(tick)
                    .and_then(|value| i64::try_from(value).ok()),
                "{statistic:?}, {tick}"
            );
        }
    }
}

fn check_team_statistic_selection(prepared: &PreparedReplay) {
    let tick = prepared.time.victory;
    let [amber, sapphire] = MatchTeam::ALL.map(|team| {
        i64::try_from(
            prepared
                .statistics
                .series(Scope::Team(team), Statistic::RiftsWon)
                .value_at(tick)
                .expect("recorded Rift wins"),
        )
        .expect("a Rift count fits i64")
    });
    let mut selection = Selection::default();
    selection.toggle(LobbyPlayerSlot(1));
    let difference = |selection: &Selection| {
        prepared
            .difference(selection, Statistic::RiftsWon, MatchTeam::Amber)
            .value_at(tick)
    };
    assert_eq!(difference(&selection), Some(amber - sapphire));
    selection.focus_team(&prepared.roster, MatchTeam::Sapphire);
    assert_eq!(difference(&selection), Some(-sapphire));
}

fn check_bag_pickup(prepared: &PreparedReplay, tick: GameTick, amount: u32) -> TestResult {
    let slot = prepared
        .transcript
        .iter()
        .filter(|event| event.tick() == tick)
        .find_map(|event| {
            let crate::replay::model::events::TranscriptEvent::Action(action) = event else {
                return None;
            };
            if let MatchEventKind::SoulBagPickedUp {
                player: Some(player),
                souls: Some(souls),
            } = action.kind
                && souls == amount
            {
                Some(player.lobby_player_slot)
            } else {
                None
            }
        })
        .ok_or("missing credited bag pickup")?;
    let history = prepared
        .statistics
        .series(Scope::Player(slot), Statistic::BagSouls);
    let previous = history
        .value_at(GameTick(tick.0 - 1))
        .ok_or("missing previous bag total")?;
    assert_eq!(history.value_at(tick), Some(previous + u64::from(amount)));
    Ok(())
}

fn publication_ticks(replay: &ReplayAnalysis, roster: &[Player]) -> TestResult<Vec<GameTick>> {
    let mut ticks = vec![replay.bounds().first_tick, replay.bounds().victory_tick];
    let counters = replay.player_counters().ok_or("missing counters")?;
    for player in roster {
        let history = counters.changes(player.lobby_player_slot);
        let &(tick, _) = history
            .get(history.len() / 2)
            .ok_or("missing counter history")?;
        ticks.extend([GameTick(tick.0.saturating_sub(1)), tick]);
    }
    ticks.sort_unstable();
    ticks.dedup();
    Ok(ticks)
}

fn player_value(
    replay: &ReplayAnalysis,
    player: Player,
    statistic: Statistic,
    tick: GameTick,
    distance_mm: u64,
) -> TestResult<Option<u64>> {
    let slot = player.lobby_player_slot;
    let counters = replay.player_counters().and_then(|c| c.at(slot, tick));
    let health = replay
        .hero_states()
        .and_then(|h| h.at(slot, tick))
        .map(|frame| frame.spectator_health);
    let credit = |metric| -> TestResult<_> {
        Ok(Some(
            replay
                .player_series(metric)
                .ok_or("no player series")?
                .iter()
                .filter(|o| o.tick <= tick && o.subject == player)
                .map(|o| u64::from(o.amount))
                .sum(),
        ))
    };
    let value = match statistic {
        Statistic::NetWorth => replay
            .player_net_worth()
            .ok_or("no player net worth")?
            .iter()
            .rev()
            .find(|o| o.player == player && o.tick <= tick)
            .and_then(|o| o.net_worth)
            .map(u64::from),
        Statistic::HeroDamage => counters.and_then(|c| c.hero_damage).map(u64::from),
        Statistic::ObjectiveDamage => counters.and_then(|c| c.objective_damage).map(u64::from),
        Statistic::HeroHealing => counters.and_then(|c| c.hero_healing).map(u64::from),
        Statistic::LastHits => counters.and_then(|c| c.last_hits).map(u64::from),
        Statistic::DistanceTraveled => Some(distance_mm),
        Statistic::LightMeleeHits => credit(PlayerMetric::LightMeleeHits)?,
        Statistic::HeavyMeleeHits => credit(PlayerMetric::HeavyMeleeHits)?,
        Statistic::MeleeParries => credit(PlayerMetric::MeleeParries)?,
        Statistic::TimesParried => credit(PlayerMetric::TimesParried)?,
        Statistic::ParryRate => expected_parry_rate(replay, &[player], |t| t <= tick),
        Statistic::GoldenStatueBuffs => credit(PlayerMetric::GoldenStatueBuffs)?,
        Statistic::Kills => credit(PlayerMetric::Kills)?,
        Statistic::Deaths => credit(PlayerMetric::Deaths)?,
        Statistic::Assists => credit(PlayerMetric::Assists)?,
        Statistic::CurrentHealth => health.map(|health| u64::from(health.current)),
        Statistic::MaximumHealth => health
            .and_then(|health| health.maximum)
            .map(|maximum| u64::from(maximum.get())),
        Statistic::Rejuvenators | Statistic::BridgeBuffs | Statistic::BagSouls => Some(
            replay
                .transcript()
                .ok_or("missing transcript")?
                .iter()
                .take_while(|e| e.tick <= tick)
                .filter_map(|e| match (statistic, e.kind) {
                    (
                        Statistic::Rejuvenators,
                        MatchEventKind::RejuvenatorClaimed { player: Some(p) },
                    )
                    | (
                        Statistic::BridgeBuffs,
                        MatchEventKind::BridgeBuffPickedUp { player: p, .. },
                    ) if p == player => Some(1),
                    (
                        Statistic::BagSouls,
                        MatchEventKind::SoulBagPickedUp {
                            player: Some(p),
                            souls,
                        },
                    ) if p == player => souls.map(u64::from),
                    _ => None,
                })
                .sum(),
        ),
        Statistic::TeamCohesion | Statistic::RiftsWon => {
            return Err(format!("no player attribution for {statistic:?}").into());
        }
    };
    Ok(value)
}

fn team_value(
    replay: &ReplayAnalysis,
    roster: &[Player],
    players: &BTreeMap<LobbyPlayerSlot, Option<u64>>,
    team: MatchTeam,
    statistic: Statistic,
    tick: GameTick,
) -> TestResult<Option<u64>> {
    match statistic {
        Statistic::NetWorth => Ok(replay
            .team_net_worth()
            .ok_or("no team net worth")?
            .iter()
            .rev()
            .find(|sample| sample.tick <= tick)
            .and_then(|sample| sample.total(team))),
        Statistic::TeamCohesion => Ok(cohesion::reference(replay, roster, team, tick)),
        Statistic::RiftsWon => {
            let events = replay.transcript().ok_or("missing transcript")?;
            let wins = events.iter().filter(|event| event.tick <= tick
                && matches!(event.kind, MatchEventKind::RiftWon { team: winner } if team == winner));
            Ok(Some(u64::try_from(wins.count())?))
        }
        Statistic::ParryRate => {
            let selected: Vec<_> = roster
                .iter()
                .copied()
                .filter(|player| player.team == team)
                .collect();
            Ok(expected_parry_rate(replay, &selected, |t| t <= tick))
        }
        Statistic::DistanceTraveled
        | Statistic::LightMeleeHits
        | Statistic::HeavyMeleeHits
        | Statistic::MeleeParries
        | Statistic::TimesParried
        | Statistic::HeroDamage
        | Statistic::HeroHealing
        | Statistic::ObjectiveDamage
        | Statistic::GoldenStatueBuffs
        | Statistic::LastHits
        | Statistic::Kills
        | Statistic::Deaths
        | Statistic::Assists
        | Statistic::BagSouls
        | Statistic::CurrentHealth
        | Statistic::MaximumHealth
        | Statistic::BridgeBuffs
        | Statistic::Rejuvenators => Ok(roster
            .iter()
            .filter(|player| player.team == team)
            .map(|player| players[&player.lobby_player_slot])
            .sum()),
    }
}

fn expected_parry_rate(
    replay: &ReplayAnalysis,
    players: &[Player],
    includes: impl Fn(GameTick) -> bool,
) -> Option<u64> {
    let contacts = |metric| {
        replay
            .player_series(metric)
            .expect("melee series")
            .iter()
            .filter(|entry| includes(entry.tick) && players.contains(&entry.subject))
            .map(|entry| u64::from(entry.amount))
            .sum::<u64>()
    };
    let successes = contacts(PlayerMetric::MeleeParries);
    let attempts = contacts(PlayerMetric::IncomingMeleeAttacks);
    (successes * 10_000 + attempts / 2).checked_div(attempts)
}

fn recent_parry_rates(replay: &ReplayAnalysis) -> TestResult<Vec<(GameTick, Option<u64>)>> {
    let clock = replay.match_clock().ok_or("no match clock")?;
    let players = replay
        .roster()
        .ok_or("no roster")?
        .iter()
        .map(|row| row.player)
        .filter(|player| MELEE_PLAYERS.contains(&player.lobby_player_slot))
        .collect::<Vec<_>>();
    let mut expected = Vec::new();
    for hit in replay
        .player_series(PlayerMetric::IncomingMeleeAttacks)
        .ok_or("no melee attacks")?
    {
        if !players.contains(&hit.subject) {
            continue;
        }
        let start = clock.game_time_at(hit.tick) - 60.;
        let rate = expected_parry_rate(replay, &players, |tick| {
            tick <= hit.tick && clock.game_time_at(tick) > start
        });
        expected.push((hit.tick, rate));
    }
    assert!(
        expected
            .iter()
            .any(|(_, rate)| rate.is_some_and(|v| v > 0 && v < 10_000))
    );
    Ok(expected)
}

fn check_melee_selection(
    prepared: &PreparedReplay,
    recent: &[(GameTick, Option<u64>)],
) -> TestResult {
    let mut selection = Selection::default();
    for picked in MELEE_PLAYERS {
        selection.toggle(picked);
    }
    let rolling = Measurement::new(Statistic::ParryRate, Period::OneMinute);
    let trend = Plot::trend(prepared, &selection, rolling);
    for &(tick, expected) in recent {
        assert_eq!(
            trend.trend_value_at(MatchTeam::Amber, tick),
            expected.map(i64::try_from).transpose()?,
            "at tick {tick}"
        );
    }
    let selected =
        |statistic| prepared.selected_team_series(&selection, statistic, MatchTeam::Amber);
    for (statistic, expected) in [
        (Statistic::LightMeleeHits, 3),
        (Statistic::HeavyMeleeHits, 16),
    ] {
        let hits = selected(statistic).ok_or("missing melee hits")?;
        assert_eq!(hits.values.value_at(prepared.time.victory), Some(expected));
    }
    let heavy = selected(Statistic::HeavyMeleeHits).ok_or("missing heavy hits")?;
    assert_eq!(heavy.values.value_at(GameTick(19_013)), Some(0));
    assert_eq!(heavy.values.value_at(GameTick(19_014)), Some(1));
    let parries = selected(Statistic::MeleeParries).ok_or("missing parries")?;
    assert_eq!(parries.values.value_at(GameTick(22_246)), Some(0));
    assert_eq!(parries.values.value_at(GameTick(22_247)), Some(1));
    let rate = selected(Statistic::ParryRate).ok_or("missing parry rate")?;
    assert_eq!(rate.values.value_at(prepared.time.start), None);
    assert_eq!(rate.values.value_at(prepared.time.victory), Some(602));
    assert_eq!(
        prepared
            .difference(&selection, Statistic::ParryRate, MatchTeam::Sapphire)
            .value_at(prepared.time.victory),
        Some(-602)
    );
    Ok(())
}
