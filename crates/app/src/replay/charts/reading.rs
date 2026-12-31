use soular_analysis::{GameTick, MatchTeam};

use super::super::model::statistics::{Measurement, Rate, Unit};
use super::{PlotKind, PlotSeries, plot_number};
use crate::format::{Compact, Decimal, MAX_DECIMALS, MISSING};

pub(super) struct Reading {
    pub(super) team: Option<MatchTeam>,
    pub(super) value: Option<i64>,
}

impl Reading {
    pub(super) fn metric(line: &PlotSeries, tick: GameTick) -> Self {
        Self {
            team: line.team,
            value: line.value_at(tick),
        }
    }

    pub(super) fn chip_text(&self, kind: PlotKind, measurement: Measurement) -> String {
        match (kind, self.value) {
            (_, None) => MISSING.to_owned(),
            (PlotKind::Difference(_), Some(0)) => "Tied".to_owned(),
            (PlotKind::Trend, Some(value)) => amount_text(measurement, value),
            (PlotKind::Difference(_), Some(value)) => {
                let amount = value.saturating_abs();
                let step = i64::from(measurement.display_step());
                if amount < step / 2 {
                    format!("<{}", measurement.value_label(step))
                } else if measurement.statistic.unit() == Unit::Percent {
                    format!("+{}", points(value.unsigned_abs()))
                } else {
                    format!("+{}", amount_text(measurement, amount))
                }
            }
        }
    }

    pub(super) fn difference(reference: MatchTeam, value: Option<i64>) -> Self {
        let team = value
            .filter(|&value| value != 0)
            .map(|value| leading_team(reference, value));
        Self { team, value }
    }
}

pub(super) fn axis_labels(
    kind: PlotKind,
    limit: i64,
    floor: i64,
    measurement: Measurement,
) -> [String; 3] {
    let unit = measurement.statistic.unit();
    if matches!(unit, Unit::Health | Unit::Count(_, _)) || measurement.scale() > 1 {
        return [limit, limit.midpoint(floor), floor].map(|v| measurement.value_label(v));
    }
    if matches!(unit, Unit::Percent) {
        let top = plot_number(limit) / 100.;
        let (ticks, suffix) = match kind {
            PlotKind::Trend => ([top, top / 2., 0.], "%"),
            PlotKind::Difference(_) => ([top, 0., -top], " pp"),
        };
        return ticks.map(|value| {
            format!(
                "{}{suffix}",
                Decimal {
                    value,
                    decimals: MAX_DECIMALS
                }
            )
        });
    }
    let middle = if (limit + floor) % 2 == 0 {
        axis_label(limit.midpoint(floor))
    } else {
        Decimal {
            value: plot_number(limit + floor) / 2.,
            decimals: 1,
        }
        .to_string()
    };
    [axis_label(limit), middle, axis_label(floor)]
}

fn points(amount: u64) -> String {
    format!(
        "{} pp",
        Decimal {
            value: Rate::display(amount).percent,
            decimals: 2
        }
    )
}

fn amount_text(measurement: Measurement, value: i64) -> String {
    match measurement.statistic.unit() {
        Unit::Souls | Unit::Damage | Unit::Healing => Compact { value, decimals: 1 }.to_string(),
        Unit::Cohesion | Unit::Percent | Unit::Meters | Unit::Health | Unit::Count(_, _) => {
            measurement.value_label(value)
        }
    }
}

fn axis_label(value: i64) -> String {
    Compact {
        value,
        decimals: MAX_DECIMALS,
    }
    .to_string()
}

fn leading_team(reference: MatchTeam, value: i64) -> MatchTeam {
    if value > 0 {
        reference
    } else {
        reference.opponent()
    }
}

#[cfg(test)]
mod tests {
    use soular_analysis::{GameTick, MatchTeam};

    use super::super::super::model::step_history::Sample;
    use super::*;
    use crate::replay::model::statistics::{Period, Statistic};

    #[test]
    fn cohesion_shows_two_decimal_places_on_both_charts_without_a_unit_suffix() {
        let difference = PlotKind::Difference(MatchTeam::Amber);
        for period in [Period::Cumulative, Period::OneMinute] {
            let metric = Measurement::new(Statistic::TeamCohesion, period);
            assert_eq!(
                axis_labels(PlotKind::Trend, 100_000_000, 0, metric),
                ["100.00", "50.00", "0.00"]
            );
            assert_eq!(
                axis_labels(difference, 25_000_000, -25_000_000, metric),
                ["25.00", "0.00", "-25.00"]
            );
            for (value, trend, lead) in [
                (Some(72_300_000), "72.30", "+72.30"),
                (Some(9_995_000), "10.00", "+10.00"),
                (Some(1), "0.00", "<0.01"),
                (None, "—", "—"),
            ] {
                let reading = Reading::difference(MatchTeam::Amber, value);
                assert_eq!(reading.chip_text(PlotKind::Trend, metric), trend);
                assert_eq!(reading.chip_text(difference, metric), lead);
            }
        }
    }

    #[test]
    fn distance_uses_hundredths_without_turning_a_small_lead_into_a_tie() {
        let measure = Measurement::new(Statistic::DistanceTraveled, Period::OneMinute);
        assert_eq!(
            axis_labels(PlotKind::Trend, 20, 0, measure),
            ["0.02", "0.01", "0"]
        );
        assert_eq!(
            axis_labels(PlotKind::Trend, 500, -500, measure),
            ["0.5", "0", "-0.5"]
        );
        assert_eq!(amount_text(measure, -505), "-0.51");
        assert_eq!(amount_text(measure, 1_234_567), "1,234.57");
        let kind = PlotKind::Difference(MatchTeam::Amber);
        let tiny = Reading::difference(MatchTeam::Amber, Some(-4));
        assert_eq!(tiny.team, Some(MatchTeam::Sapphire));
        assert_eq!(tiny.chip_text(kind, measure), "<0.01");
        assert_eq!(
            Reading::difference(MatchTeam::Amber, Some(5)).chip_text(kind, measure),
            "+0.01"
        );
    }

    #[test]
    fn health_labels_use_whole_hp_even_when_the_average_is_fractional() {
        let kind = PlotKind::Difference(MatchTeam::Amber);
        for stat in [Statistic::CurrentHealth, Statistic::MaximumHealth] {
            assert_eq!(amount_text(stat.into(), 2_475), "2,475");
            for period in [
                Period::ThirtySeconds,
                Period::OneMinute,
                Period::FiveMinutes,
            ] {
                let measure = Measurement::new(stat, period);
                assert_eq!(amount_text(measure, 2_475_499), "2,475");
                assert_eq!(amount_text(measure, 2_475_500), "2,476");
                assert_eq!(
                    axis_labels(PlotKind::Trend, 5_000_000, 0, measure),
                    ["5,000", "2,500", "0"]
                );
                assert_eq!(
                    axis_labels(kind, 5_000_000, -5_000_000, measure),
                    ["5,000", "0", "-5,000"]
                );
                for (value, expected) in [
                    (0, "Tied"),
                    (-499, "<1"),
                    (500, "+1"),
                    (1_100_800, "+1,101"),
                ] {
                    let lead = Reading::difference(MatchTeam::Amber, Some(value));
                    assert_eq!(lead.chip_text(kind, measure), expected);
                    assert_eq!(lead.value, Some(value));
                }
            }
        }
    }

    #[test]
    fn percentage_charts_distinguish_rates_from_percentage_point_leads() {
        let kind = PlotKind::Difference(MatchTeam::Amber);
        let stat = Measurement::from(Statistic::ParryRate);
        let lead = Reading::difference(MatchTeam::Amber, Some(-1275));
        assert_eq!(lead.team, Some(MatchTeam::Sapphire));
        assert_eq!(lead.chip_text(kind, stat), "+12.75 pp");
        assert_eq!(
            axis_labels(kind, 2500, -2500, stat),
            ["25 pp", "0 pp", "-25 pp"]
        );
        assert_eq!(
            axis_labels(PlotKind::Trend, 2500, 0, stat),
            ["25%", "12.5%", "0%"]
        );
    }

    #[test]
    fn metric_chips_use_the_visible_series_at_the_cursor_tick() {
        let line = PlotSeries {
            team: Some(MatchTeam::Amber),
            samples: [(10, Some(1)), (14, Some(39_456)), (15, None)]
                .map(|(tick, value)| Sample {
                    tick: GameTick(tick),
                    value,
                })
                .into(),
        };
        for (tick, kills, net_worth, raw) in [
            (9, "—", "—", None),
            (10, "1", "1", Some(1)),
            (13, "1", "1", Some(1)),
            (14, "39,456", "39.5k", Some(39_456)),
            (15, "—", "—", None),
        ] {
            for (metric, expected) in [(Statistic::Kills, kills), (Statistic::NetWorth, net_worth)]
            {
                let reading = Reading::metric(&line, GameTick(tick));
                assert_eq!(reading.team, Some(MatchTeam::Amber));
                assert_eq!(reading.chip_text(PlotKind::Trend, metric.into()), expected);
                assert_eq!(reading.value, raw);
            }
        }
    }

    #[test]
    fn difference_chips_identify_the_side_with_the_higher_value() {
        for reference in MatchTeam::ALL {
            let deaths = Reading::difference(reference, Some(-2));
            assert_eq!(deaths.team, Some(reference.opponent()));
            assert_eq!(
                deaths.chip_text(PlotKind::Difference(reference), Statistic::Deaths.into()),
                "+2"
            );
            for (value, team, text) in [
                (Some(850), Some(reference), "+850"),
                (Some(15_000), Some(reference), "+15k"),
                (Some(-15_250), Some(reference.opponent()), "+15.3k"),
                (Some(-1_200_000), Some(reference.opponent()), "+1.2M"),
                (Some(-1), Some(reference.opponent()), "+1"),
                (Some(0), None, "Tied"),
                (None, None, "—"),
            ] {
                let reading = Reading::difference(reference, value);
                assert_eq!(
                    (
                        reading.team,
                        reading.value,
                        reading
                            .chip_text(PlotKind::Difference(reference), Statistic::NetWorth.into())
                            .as_str()
                    ),
                    (team, value, text)
                );
            }
        }
    }

    #[test]
    fn the_middle_grid_label_is_halfway_between_the_limits() {
        assert_eq!(
            axis_labels(PlotKind::Trend, 3, 0, Statistic::NetWorth.into()),
            ["3", "1.5", "0"]
        );
        assert_eq!(
            axis_labels(PlotKind::Trend, 150, 0, Statistic::NetWorth.into()),
            ["150", "75", "0"]
        );
        assert_eq!(
            axis_labels(PlotKind::Trend, 75_000, 0, Statistic::NetWorth.into()),
            ["75k", "37.5k", "0"]
        );
        assert_eq!(
            axis_labels(PlotKind::Trend, 7_500, 0, Statistic::NetWorth.into()),
            ["7.5k", "3.75k", "0"]
        );
        assert_eq!(
            axis_labels(
                PlotKind::Difference(MatchTeam::Amber),
                75_000,
                -75_000,
                Statistic::NetWorth.into()
            ),
            ["75k", "0", "-75k"]
        );
    }

    #[test]
    fn axis_labels_keep_the_exact_tick_mark_value() {
        assert_eq!(axis_label(1_500), "1.5k");
        assert_eq!(axis_label(3_000), "3k");
        assert_eq!(axis_label(-1_500), "-1.5k");
    }
}
