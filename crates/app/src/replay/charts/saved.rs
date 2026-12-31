use soular_analysis::{GameTick, MatchTeam};

use super::{Plot, PlotId, PlotKind, PlotSeries};
use crate::library::model::SavedHistory;
use crate::replay::model::MatchTime;
use crate::replay::model::statistics::{LineShape, Measurement};
use crate::replay::model::step_history::{Sample, StepHistory};

impl Plot {
    pub(in crate::replay) fn from_saved(
        history: &SavedHistory,
        sample_ticks: &[GameTick],
        time: MatchTime,
        reference: MatchTeam,
        id: PlotId,
        measurement: Measurement,
    ) -> Self {
        let values = |team| measurement.saved_team_history(history, time, team).samples;
        let (kind, series) = match id {
            PlotId::Trend => (
                PlotKind::Trend,
                MatchTeam::ALL
                    .into_iter()
                    .map(|team| PlotSeries {
                        team: Some(team),
                        samples: values(team),
                    })
                    .collect(),
            ),
            PlotId::Difference => {
                let samples = StepHistory::combine(
                    Some(&values(reference)),
                    Some(&values(reference.opponent())),
                    i64::checked_sub,
                )
                .samples;
                (
                    PlotKind::Difference(reference),
                    vec![PlotSeries {
                        team: None,
                        samples,
                    }],
                )
            }
        };
        let mut plot = Self::new(measurement, kind, series, time.victory);
        if measurement.statistic.shape() == LineShape::Continuous {
            for line in &mut plot.series {
                line.anchor_saved_samples(sample_ticks);
            }
        }
        plot
    }
}

impl PlotSeries {
    fn anchor_saved_samples(&mut self, ticks: &[GameTick]) {
        let mut points = Vec::with_capacity(ticks.len());
        let mut changes = self.samples.iter().copied().peekable();
        let mut value = None;
        for &tick in ticks {
            while let Some(change) = changes.next_if(|sample| sample.tick <= tick) {
                if change.tick < tick {
                    points.push(change);
                }
                value = change.value;
            }
            points.push(Sample { tick, value });
        }
        points.extend(changes);
        self.samples = points;
    }
}

#[cfg(test)]
mod tests {
    use soular_analysis::{LobbyPlayerSlot, WorldPosition};

    use super::*;
    use crate::library::model::{PlayerValues, Sample as RecordedSample, SavedParticipant};
    use crate::replay::model::statistics::{Period, Statistic};

    fn distance_plots(readings: &[(u32, Option<u64>, u64)], period: Period) -> [Plot; 2] {
        let players = [(0, MatchTeam::Amber), (1, MatchTeam::Sapphire)].map(|(slot, team)| {
            SavedParticipant {
                player_id: None,
                slot: LobbyPlayerSlot(slot),
                team,
                hero_id: None,
                names: Vec::new(),
                samples: readings
                    .iter()
                    .map(|&(at, amber, sapphire)| RecordedSample {
                        tick: GameTick(at),
                        elapsed_ms: u64::from(at),
                        values: PlayerValues {
                            distance_mm: match team {
                                MatchTeam::Amber => amber,
                                MatchTeam::Sapphire => Some(sapphire),
                            },
                            ..PlayerValues::default()
                        },
                    })
                    .collect(),
            }
        });
        let history = SavedHistory {
            players: players.into(),
            ..SavedHistory::default()
        };
        let time = MatchTime::from_millis(readings.last().map_or(0, |row| row.0));
        let ticks = readings
            .iter()
            .map(|row| GameTick(row.0))
            .collect::<Vec<_>>();
        let metric = Measurement::new(Statistic::DistanceTraveled, period);
        [PlotId::Trend, PlotId::Difference]
            .map(|id| Plot::from_saved(&history, &ticks, time, MatchTeam::Amber, id, metric))
    }

    fn points(line: &PlotSeries) -> Vec<(u32, Option<i64>)> {
        line.samples
            .iter()
            .map(|sample| (sample.tick.0, sample.value))
            .collect()
    }

    #[test]
    fn saved_cohesion_keeps_unobserved_and_solo_spans_out_of_both_charts() {
        let ticks = [0, 10_000, 20_000, 30_000].map(GameTick);
        let players = (0..4)
            .map(|slot| SavedParticipant {
                player_id: None,
                slot: LobbyPlayerSlot(slot),
                team: if slot < 2 {
                    MatchTeam::Amber
                } else {
                    MatchTeam::Sapphire
                },
                hero_id: None,
                names: Vec::new(),
                samples: ticks
                    .into_iter()
                    .map(|tick| RecordedSample {
                        tick,
                        elapsed_ms: u64::from(tick.0),
                        values: PlayerValues {
                            is_alive: Some(slot != 0 || tick != GameTick(20_000)),
                            position: (slot != 0 || tick != GameTick(10_000)).then_some(
                                WorldPosition {
                                    x_units: 10.0,
                                    y_units: 20.0,
                                    z_units: 30.0,
                                },
                            ),
                            ..PlayerValues::default()
                        },
                    })
                    .collect(),
            })
            .collect();
        let history = SavedHistory {
            players,
            ..SavedHistory::default()
        };
        let time = MatchTime::from_millis(30_000);
        let [trend, difference] = [PlotId::Trend, PlotId::Difference].map(|id| {
            Plot::from_saved(
                &history,
                &ticks,
                time,
                MatchTeam::Amber,
                id,
                Statistic::TeamCohesion.into(),
            )
        });
        let full = Some(100_000_000);
        for (tick, expected) in ticks.into_iter().zip([full, None, None, full]) {
            assert_eq!(trend.trend_value_at(MatchTeam::Amber, tick), expected);
            assert_eq!(trend.trend_value_at(MatchTeam::Sapphire, tick), full);
            assert_eq!(difference.difference_value_at(tick), expected.map(|_| 0));
        }
    }

    #[test]
    fn saved_lines_hold_the_rounded_value_until_the_last_flat_sample_and_preserve_gaps() {
        let [trend, difference] = distance_plots(
            &[
                (0, Some(10_000), 3_000),
                (10_000, Some(10_400), 3_000),
                (20_000, Some(20_000), 4_000),
                (30_000, None, 4_000),
                (40_000, None, 4_000),
                (50_000, Some(23_000), 5_000),
            ],
            Period::Cumulative,
        );
        assert_eq!(
            points(&trend.series[0]),
            [
                (0, Some(10)),
                (10_000, Some(10)),
                (20_000, Some(20)),
                (30_000, None),
                (40_000, None),
                (50_000, Some(23)),
            ]
        );
        assert_eq!(
            points(&difference.series[0]),
            [
                (0, Some(7)),
                (10_000, Some(7)),
                (20_000, Some(16)),
                (30_000, None),
                (40_000, None),
                (50_000, Some(18)),
            ]
        );
        assert_eq!(
            trend.trend_value_at(MatchTeam::Amber, GameTick(49_999)),
            None
        );
        assert_eq!(difference.difference_value_at(GameTick(49_999)), None);
    }

    #[test]
    fn saved_rolling_lines_keep_plateaus_and_window_expirations_between_readings() {
        let [trend, difference] = distance_plots(
            &[
                (0, Some(10_000), 3_000),
                (10_000, Some(10_000), 3_000),
                (20_000, Some(20_000), 4_000),
                (45_000, Some(25_000), 6_000),
            ],
            Period::ThirtySeconds,
        );
        assert_eq!(
            points(&trend.series[0]),
            [
                (0, Some(10_000)),
                (10_000, Some(10_000)),
                (20_000, Some(20_000)),
                (30_000, Some(10_000)),
                (45_000, Some(15_000)),
            ]
        );
        assert_eq!(
            points(&difference.series[0]),
            [
                (0, Some(7_000)),
                (10_000, Some(7_000)),
                (20_000, Some(16_000)),
                (30_000, Some(9_000)),
                (45_000, Some(12_000)),
            ]
        );
    }
}
