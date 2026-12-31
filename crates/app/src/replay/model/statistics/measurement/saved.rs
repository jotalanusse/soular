#[cfg(test)]
mod tests;

use std::iter::Sum;

use soular_analysis::{GameTick, MatchTeam};

use super::{
    Aggregation, MILLIMETERS_PER_METER, Measurement, Rate, Statistic, Unit, change, percentage,
};
use crate::library::model::{PlayerValues, SavedHistory, SavedParticipant, TeamValues};
use crate::replay::model::statistics::cohesion;
use crate::replay::model::step_history::{Sample, StepHistory};
use crate::replay::model::{MatchTime, WindowClock};

impl Measurement {
    pub(in crate::replay) fn saved_team_history(
        self,
        history: &SavedHistory,
        time: MatchTime,
        team: MatchTeam,
    ) -> StepHistory<i64> {
        let mut rates = StepHistory::new();
        let values = match self.statistic.saved_field() {
            SavedField::Player(read) => team_totals(history, team, read),
            SavedField::Team(read) => {
                let mut totals = StepHistory::new();
                for sample in &history.teams[team.index()] {
                    if let Ok(elapsed_ms) = u32::try_from(sample.elapsed_ms) {
                        totals.record(GameTick(elapsed_ms), read(&sample.values));
                    }
                }
                totals
            }
            SavedField::Cohesion => team_samples(history, team, sampled_cohesion),
            SavedField::ParryRate => {
                rates = team_totals(history, team, |values| {
                    Some(Rate {
                        successes: values.melee_parries?,
                        attempts: values.incoming_melee_attacks?,
                    })
                });
                rates.percentages()
            }
        };
        let mut output = StepHistory::new();
        let Some(seconds) = self.period.seconds() else {
            for sample in values.samples {
                let amount = sample.value.and_then(|value| i64::try_from(value).ok());
                output.record(sample.tick, amount);
            }
            return output;
        };
        let clock = WindowClock::new(time, std::iter::empty());
        let window = clock.window(seconds);
        match self
            .statistic
            .definition()
            .source
            .aggregation(&values, time.start)
        {
            Aggregation::Percentage => window.changes(&rates, Some(Rate::default()), percentage),
            Aggregation::Change(opening) => window.changes(&values, opening, change),
            Aggregation::Average(average) => {
                for sample in &values.samples {
                    let mean = window.average_at(&values, sample.tick, average);
                    output.record(sample.tick, mean);
                }
                output
            }
        }
    }
}

enum SavedField {
    Player(fn(&PlayerValues) -> Option<u64>),
    Team(fn(&TeamValues) -> Option<u64>),
    ParryRate,
    Cohesion,
}

impl Statistic {
    #[expect(
        clippy::cast_precision_loss,
        reason = "Final player readings fit within the exact integer range of f64"
    )]
    pub(crate) fn saved_player_amount(self, values: &PlayerValues) -> Option<f64> {
        let SavedField::Player(read) = self.saved_field() else {
            return None;
        };
        let amount = read(values)? as f64;
        Some(if self.unit() == Unit::Meters {
            amount / f64::from(MILLIMETERS_PER_METER)
        } else {
            amount
        })
    }

    fn saved_field(self) -> SavedField {
        use SavedField::{ParryRate, Player, Team};
        match self {
            Self::NetWorth => Player(|values| values.net_worth),
            Self::HeroDamage => Player(|values| values.hero_damage),
            Self::HeroHealing => Player(|values| values.hero_healing),
            Self::ObjectiveDamage => Player(|values| values.objective_damage),
            Self::LastHits => Player(|values| values.last_hits),
            Self::DistanceTraveled => Player(|values| values.distance_mm),
            Self::Kills => Player(|values| values.kills),
            Self::Deaths => Player(|values| values.deaths),
            Self::Assists => Player(|values| values.assists),
            Self::LightMeleeHits => Player(|values| values.light_melee_hits),
            Self::HeavyMeleeHits => Player(|values| values.heavy_melee_hits),
            Self::MeleeParries => Player(|values| values.melee_parries),
            Self::TimesParried => Player(|values| values.times_parried),
            Self::ParryRate => ParryRate,
            Self::BagSouls => Player(|values| values.bag_souls),
            Self::CurrentHealth => Player(|values| values.current_health),
            Self::MaximumHealth => Player(|values| values.max_health),
            Self::GoldenStatueBuffs => Player(|values| values.golden_statue_buffs),
            Self::BridgeBuffs => Player(|values| values.bridge_buffs),
            Self::Rejuvenators => Player(|values| values.rejuvenators),
            Self::TeamCohesion => SavedField::Cohesion,
            Self::RiftsWon => Team(|values| values.rifts_won),
        }
    }
}

fn sampled_cohesion(players: &[&SavedParticipant], time: u64) -> Option<u64> {
    let tick = players.first()?.sample_at(time)?.tick;
    cohesion::score(players.iter().map(|player| {
        let sample = player
            .sample_at(time)
            .filter(|sample| sample.elapsed_ms == time && sample.tick == tick);
        sample.map_or((None, None), |reading| {
            (reading.values.is_alive, reading.values.position)
        })
    }))
}

fn team_totals<T: Sum>(
    history: &SavedHistory,
    team: MatchTeam,
    read: impl Fn(&PlayerValues) -> Option<T>,
) -> StepHistory<T> {
    team_samples(history, team, |players, time| {
        players
            .iter()
            .map(|player| read(&player.sample_at(time)?.values))
            .sum()
    })
}

fn team_samples<T>(
    history: &SavedHistory,
    team: MatchTeam,
    read: impl Fn(&[&SavedParticipant], u64) -> Option<T>,
) -> StepHistory<T> {
    let players = history
        .players
        .iter()
        .filter(|player| player.team == team)
        .collect::<Vec<_>>();
    let mut times = players
        .iter()
        .flat_map(|player| &player.samples)
        .filter_map(|sample| u32::try_from(sample.elapsed_ms).ok())
        .collect::<Vec<_>>();
    times.sort_unstable();
    times.dedup();
    let samples = times
        .into_iter()
        .map(|elapsed_ms| Sample {
            tick: GameTick(elapsed_ms),
            value: read(&players, u64::from(elapsed_ms)),
        })
        .collect();
    StepHistory { samples }
}
