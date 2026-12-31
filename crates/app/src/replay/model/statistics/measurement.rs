mod saved;

use std::fmt::{self, Display, Formatter};

use soular_analysis::{GameTick, MatchTeam};

use crate::format::ScaledCount;

use super::super::PreparedReplay;
use super::super::step_history::StepHistory;
use super::team_series::SelectedTeamSeries;
use super::window::Average;
use super::{COHESION_SCALE, MILLIMETERS_PER_METER, Rate, Scope, Source, Statistic, Unit};

const HEALTH_SCALE: u32 = 1_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Period {
    #[default]
    Cumulative,
    ThirtySeconds,
    OneMinute,
    FiveMinutes,
}

impl Period {
    pub(crate) const ALL: [Self; 4] = [
        Self::Cumulative,
        Self::ThirtySeconds,
        Self::OneMinute,
        Self::FiveMinutes,
    ];

    pub(crate) const fn seconds(self) -> Option<u16> {
        match self {
            Self::Cumulative => None,
            Self::ThirtySeconds => Some(30),
            Self::OneMinute => Some(60),
            Self::FiveMinutes => Some(300),
        }
    }

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Cumulative => "Cumulative",
            Self::ThirtySeconds => "30 seconds",
            Self::OneMinute => "1 minute",
            Self::FiveMinutes => "5 minutes",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Measurement {
    pub(crate) statistic: Statistic,
    pub(crate) period: Period,
}

impl Measurement {
    pub(crate) const fn new(statistic: Statistic, period: Period) -> Self {
        Self { statistic, period }
    }

    pub(in crate::replay) const fn is_rolling(self) -> bool {
        self.period.seconds().is_some()
    }

    pub(in crate::replay) const fn title(self) -> &'static str {
        match (self.statistic, self.is_rolling()) {
            (Statistic::NetWorth, true) => "Net worth change",
            (Statistic::CurrentHealth, true) => "Average health",
            (Statistic::MaximumHealth, true) => "Average maximum health",
            _ => self.statistic.label(),
        }
    }

    pub(in crate::replay) const fn scale(self) -> u32 {
        match (self.statistic.unit(), self.is_rolling()) {
            (Unit::Cohesion, _) => COHESION_SCALE,
            (Unit::Meters, true) => MILLIMETERS_PER_METER,
            (Unit::Health, true) => HEALTH_SCALE,
            _ => 1,
        }
    }

    pub(in crate::replay) const fn display_step(self) -> u32 {
        match self.statistic.unit() {
            Unit::Cohesion => COHESION_SCALE / 100,
            Unit::Health => self.scale(),
            Unit::Meters if self.is_rolling() => MILLIMETERS_PER_METER / 100,
            Unit::Meters
            | Unit::Percent
            | Unit::Souls
            | Unit::Damage
            | Unit::Healing
            | Unit::Count(_, _) => 1,
        }
    }

    pub(in crate::replay) fn value_label(self, value: i64) -> String {
        if self.statistic.unit() == Unit::Cohesion {
            let step = u64::from(self.display_step());
            let hundredths = (value.unsigned_abs() + step / 2) / step;
            let sign = if value < 0 && hundredths != 0 {
                "-"
            } else {
                ""
            };
            return format!("{sign}{}.{:02}", hundredths / 100, hundredths % 100);
        }
        if self.statistic.unit() == Unit::Percent {
            return Rate::display(value.unsigned_abs()).to_string();
        }
        ScaledCount {
            value,
            scale: self.scale(),
            step: self.display_step(),
        }
        .to_string()
    }

    pub(in crate::replay) fn value_at(
        self,
        replay: &PreparedReplay,
        scope: Scope,
        tick: GameTick,
    ) -> Option<i64> {
        let series = replay.statistics.series(scope, self.statistic);
        let Some(seconds) = self.period.seconds() else {
            return i64::try_from(self.statistic.unit().display_amount(series.value_at(tick)?))
                .ok();
        };
        let window = replay.window_clock.window(seconds);
        match self
            .statistic
            .definition()
            .source
            .aggregation(series, replay.time.start)
        {
            Aggregation::Percentage => {
                let rates = replay.statistics.rates(scope, self.statistic)?;
                window.change_at(rates, tick, Some(Rate::default()), percentage)
            }
            Aggregation::Average(average) => window.average_at(series, tick, average),
            Aggregation::Change(opening) => window.change_at(series, tick, opening, change),
        }
    }

    pub(in crate::replay) fn team_history(
        self,
        replay: &PreparedReplay,
        selected: &SelectedTeamSeries<'_>,
        team: MatchTeam,
    ) -> StepHistory<i64> {
        let Some(seconds) = self.period.seconds() else {
            unreachable!("the original view uses its existing histories");
        };
        let window = replay.window_clock.window(seconds);
        match self
            .statistic
            .definition()
            .source
            .aggregation(&selected.values, replay.time.start)
        {
            Aggregation::Percentage => {
                let Some(rates) = replay.statistics.selected_rates(
                    team,
                    self.statistic,
                    selected.players.as_deref(),
                ) else {
                    return StepHistory::new();
                };
                window.changes(&rates, Some(Rate::default()), percentage)
            }
            Aggregation::Average(average) => window.averages(&selected.values, average),
            Aggregation::Change(opening) => window.changes(&selected.values, opening, change),
        }
    }
}

impl From<Statistic> for Measurement {
    fn from(statistic: Statistic) -> Self {
        Self::new(statistic, Period::Cumulative)
    }
}

impl Display for Measurement {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str(self.title())?;
        if self.is_rolling() {
            write!(f, " · last {}", self.period.label())?;
        }
        Ok(())
    }
}

enum Aggregation {
    Change(Option<u64>),
    Average(Average),
    Percentage,
}

impl Source {
    fn aggregation(self, series: &StepHistory<u64>, start: GameTick) -> Aggregation {
        match self {
            Self::Economy => Aggregation::Change(series.value_at(start)),
            Self::Movement
            | Self::PublishedTotal
            | Self::PlayerMetric(_)
            | Self::Pickup
            | Self::TeamEvent => Aggregation::Change(Some(0)),
            Self::Gauge => Aggregation::Average(Average::Complete {
                scale: HEALTH_SCALE,
            }),
            Self::Cohesion => Aggregation::Average(Average::Available),
            Self::Rate => Aggregation::Percentage,
        }
    }
}

fn change(first: u64, last: u64) -> Option<i64> {
    last.checked_signed_diff(first)
}

fn percentage(first: Rate, last: Rate) -> Option<i64> {
    let rate = Rate {
        successes: last.successes.checked_sub(first.successes)?,
        attempts: last.attempts.checked_sub(first.attempts)?,
    };
    i64::try_from(rate.basis_points()?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rolling_percentages_use_new_contacts_and_keep_no_attempts_distinct_from_zero() {
        let prior = Rate {
            successes: 3,
            attempts: 10,
        };
        assert_eq!(percentage(prior, prior), None);
        assert_eq!(
            percentage(
                prior,
                Rate {
                    successes: 3,
                    attempts: 11
                }
            ),
            Some(0)
        );
        assert_eq!(
            percentage(
                prior,
                Rate {
                    successes: 4,
                    attempts: 13
                }
            ),
            Some(3333)
        );
    }
}
