use soular_analysis::{GameTick, LobbyPlayerSlot, MatchTeam, WorldPosition};

use crate::library::model::{PlayerValues, Sample, SavedHistory, SavedParticipant, TeamValues};
use crate::replay::model::MatchTime;
use crate::replay::model::statistics::{Measurement, Period, Statistic};

fn participant(
    slot: u32,
    team: MatchTeam,
    readings: impl IntoIterator<Item = (u64, PlayerValues)>,
) -> SavedParticipant {
    SavedParticipant {
        player_id: None,
        slot: LobbyPlayerSlot(slot),
        team,
        hero_id: None,
        names: Vec::new(),
        samples: readings
            .into_iter()
            .zip(100..)
            .map(|((elapsed_ms, values), tick)| Sample {
                tick: GameTick(tick),
                elapsed_ms,
                values,
            })
            .collect(),
    }
}

#[test]
fn team_totals_wait_for_every_participant_and_use_the_final_sample_on_a_tie() {
    let kills = |kills| PlayerValues {
        kills,
        ..PlayerValues::default()
    };
    let history = SavedHistory {
        players: vec![
            participant(
                1,
                MatchTeam::Amber,
                [(0, kills(Some(2))), (10_000, kills(Some(3)))],
            ),
            participant(
                2,
                MatchTeam::Amber,
                [
                    (0, kills(None)),
                    (5_000, kills(Some(1))),
                    (10_000, kills(Some(2))),
                    (10_000, kills(Some(4))),
                ],
            ),
            participant(3, MatchTeam::Sapphire, [(0, kills(Some(99)))]),
        ],
        ..SavedHistory::default()
    };
    let totals = Measurement::from(Statistic::Kills).saved_team_history(
        &history,
        MatchTime::from_millis(10_000),
        MatchTeam::Amber,
    );
    assert_eq!(totals.value_at(GameTick(4_999)), None);
    assert_eq!(totals.value_at(GameTick(5_000)), Some(3));
    assert_eq!(totals.value_at(GameTick(9_999)), Some(3));
    assert_eq!(totals.value_at(GameTick(10_000)), Some(7));
}

#[test]
fn parry_windows_pool_new_contacts_before_dividing_and_keep_empty_windows_unknown() {
    let contacts = |melee_parries, incoming_melee_attacks| PlayerValues {
        melee_parries: Some(melee_parries),
        incoming_melee_attacks: Some(incoming_melee_attacks),
        ..PlayerValues::default()
    };
    let history = SavedHistory {
        players: vec![
            participant(
                1,
                MatchTeam::Amber,
                [
                    (0, contacts(0, 0)),
                    (10_000, contacts(1, 1)),
                    (40_000, contacts(1, 2)),
                ],
            ),
            participant(
                2,
                MatchTeam::Amber,
                [
                    (0, contacts(0, 0)),
                    (10_000, contacts(0, 9)),
                    (40_000, contacts(2, 12)),
                ],
            ),
        ],
        ..SavedHistory::default()
    };
    let rates = |period| {
        Measurement::new(Statistic::ParryRate, period).saved_team_history(
            &history,
            MatchTime::from_millis(70_000),
            MatchTeam::Amber,
        )
    };
    let cumulative = rates(Period::Cumulative);
    assert_eq!(cumulative.value_at(GameTick(0)), None);
    assert_eq!(cumulative.value_at(GameTick(10_000)), Some(1000));
    assert_eq!(cumulative.value_at(GameTick(40_000)), Some(2143));
    let rolling = rates(Period::ThirtySeconds);
    assert_eq!(rolling.value_at(GameTick(39_999)), Some(1000));
    assert_eq!(rolling.value_at(GameTick(40_000)), Some(5000));
    assert_eq!(rolling.value_at(GameTick(70_000)), None);
}

#[test]
fn health_averages_weight_unchanged_intervals_and_a_short_final_interval_by_time() {
    let readings =
        [(0, 100), (10_000, 40), (20_000, 40), (25_000, 80)].map(|(elapsed_ms, health)| {
            (
                elapsed_ms,
                PlayerValues {
                    current_health: Some(health),
                    ..PlayerValues::default()
                },
            )
        });
    let history = SavedHistory {
        players: vec![participant(1, MatchTeam::Amber, readings)],
        ..SavedHistory::default()
    };
    let averages = Measurement::new(Statistic::CurrentHealth, Period::FiveMinutes)
        .saved_team_history(&history, MatchTime::from_millis(25_000), MatchTeam::Amber);
    assert_eq!(averages.value_at(GameTick(0)), Some(100_000));
    assert_eq!(averages.value_at(GameTick(20_000)), Some(70_000));
    assert_eq!(averages.value_at(GameTick(25_000)), Some(64_000));
    assert!(averages.samples.len() <= readings.len());
}

#[test]
fn rolling_wealth_subtracts_opening_balances_and_distance_stays_in_millimeters() {
    let readings = [(0, 500, 0), (10_000, 400, 25_515)].map(|(elapsed_ms, balance, distance)| {
        (
            elapsed_ms,
            PlayerValues {
                net_worth: Some(balance),
                distance_mm: Some(distance),
                ..PlayerValues::default()
            },
        )
    });
    let history = SavedHistory {
        players: vec![participant(1, MatchTeam::Amber, readings)],
        ..SavedHistory::default()
    };
    let end = |statistic, period| {
        Measurement::new(statistic, period)
            .saved_team_history(&history, MatchTime::from_millis(10_000), MatchTeam::Amber)
            .value_at(GameTick(10_000))
    };
    assert_eq!(end(Statistic::NetWorth, Period::Cumulative), Some(400));
    assert_eq!(end(Statistic::NetWorth, Period::OneMinute), Some(-100));
    for period in Period::ALL {
        assert_eq!(end(Statistic::DistanceTraveled, period), Some(25_515));
    }
}

#[test]
fn rift_wins_are_read_once_from_the_correct_team_without_requiring_a_roster() {
    let mut history = SavedHistory::default();
    history.teams[MatchTeam::Sapphire.index()].push(Sample {
        tick: GameTick(42),
        elapsed_ms: 10_000,
        values: TeamValues { rifts_won: Some(1) },
    });
    let rifts = |team| {
        Measurement::from(Statistic::RiftsWon).saved_team_history(
            &history,
            MatchTime::from_millis(10_000),
            team,
        )
    };
    assert_eq!(rifts(MatchTeam::Amber).value_at(GameTick(10_000)), None);
    assert_eq!(rifts(MatchTeam::Sapphire).value_at(GameTick(9_999)), None);
    assert_eq!(
        rifts(MatchTeam::Sapphire).value_at(GameTick(10_000)),
        Some(1)
    );
}

#[test]
fn saved_cohesion_never_combines_stale_or_different_tick_positions() {
    let reading = |x_units| PlayerValues {
        position: Some(WorldPosition {
            x_units,
            y_units: 0.,
            z_units: 0.,
        }),
        is_alive: Some(true),
        ..PlayerValues::default()
    };
    let team = MatchTeam::Amber;
    let times = [0, 10_000, 20_000, 30_000, 40_000, 50_000];
    let first = participant(1, team, times.map(|time| (time, reading(0.))));
    let mut other = participant(
        2,
        team,
        [
            (0, PlayerValues::default()),
            (10_000, reading(0.)),
            (20_000, reading(0.)),
            (30_000, reading(787.401_55)),
            (40_000, reading(0.)),
            (50_000, reading(0.)),
        ],
    );
    other.samples[2].tick = GameTick(101);
    other.samples.remove(4);
    let history = SavedHistory {
        players: vec![first, other],
        ..SavedHistory::default()
    };
    let interval = MatchTime::from_millis(50_000);
    let scores = |period| {
        Measurement::new(Statistic::TeamCohesion, period)
            .saved_team_history(&history, interval, team)
    };
    let current = scores(Period::Cumulative);
    for time in [0, 20_000, 40_000] {
        assert_eq!(current.value_at(GameTick(time)), None);
    }
    let rolling = scores(Period::OneMinute);
    assert_eq!(rolling.value_at(GameTick(10_000)), Some(100_000_000));
    assert_eq!(rolling.value_at(GameTick(40_000)), None);
    let label = Measurement::from(Statistic::TeamCohesion);
    assert_eq!(
        current
            .value_at(GameTick(30_000))
            .map(|value| label.value_label(value))
            .as_deref(),
        Some("91.79")
    );
    assert_eq!(
        rolling
            .value_at(GameTick(50_000))
            .map(|value| label.value_label(value))
            .as_deref(),
        Some("95.90")
    );
}
