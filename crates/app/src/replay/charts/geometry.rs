use gpui_kit::{Bounds, Path, PathBuilder, Pixels, Point, point, px};

use soular_analysis::{GameTick, MatchTeam};

use super::{PlotKind, PlotSeries, plot_number};
use crate::replay::event_overlay;
use crate::replay::model::MatchTime;
use crate::replay::model::statistics::LineShape;
use crate::replay::model::step_history::Sample;
use crate::theme::border::SERIES_STROKE;
use crate::window_resize::Phase;

const CONTINUOUS_BUCKET_WIDTH: Pixels = px(8.0);
const STEP_BUCKET_WIDTH: Pixels = px(1.0);
const MAX_INTERVALS_PER_PATH: usize = 1_024;
const CORNER_TRIM: Pixels = px(1.5);

#[derive(Clone, Copy)]
pub(super) struct Axes {
    pub(super) bounds: Bounds<Pixels>,
    pub(super) time: MatchTime,
    pub(super) limit: f64,
    pub(super) floor: f64,
}

impl Axes {
    pub(super) fn x(self, tick: GameTick) -> Pixels {
        event_overlay::tick_x(tick, self.time, self.bounds)
    }

    pub(super) fn y(self, value: i64) -> Pixels {
        let ratio = (plot_number(value) - self.floor) / (self.limit - self.floor);
        self.bounds.bottom() - self.bounds.size.height * pixel_ratio(ratio)
    }

    fn point(self, sample: Sample<i64>, value: i64) -> Point<Pixels> {
        point(self.x(sample.tick), self.y(value))
    }
}

#[derive(Default)]
pub(super) struct Geometry {
    bounds: Option<Bounds<Pixels>>,
    sample_width: Option<Pixels>,
    samples: Vec<Vec<Sample<i64>>>,
    pub(super) layers: Vec<Layer>,
}

impl Geometry {
    pub(super) fn update(
        &mut self,
        axes: Axes,
        kind: PlotKind,
        shape: LineShape,
        series: &[PlotSeries],
        resize: Phase,
    ) {
        let width = axes.bounds.size.width;
        let resample = self.sample_width.is_none()
            || (resize == Phase::Settled && self.sample_width != Some(width));
        if !resample && self.bounds == Some(axes.bounds) {
            return;
        }
        if resample {
            self.sample_width = Some(width);
            self.samples = series
                .iter()
                .map(|line| display_samples(axes, kind, shape, &line.samples))
                .collect();
        }
        self.bounds = Some(axes.bounds);
        self.layers.clear();
        for (line, samples) in series.iter().zip(&self.samples) {
            for start in (0..samples.len()).step_by(MAX_INTERVALS_PER_PATH) {
                let end = start + MAX_INTERVALS_PER_PATH;
                let until = samples.get(end).map_or(axes.time.victory, |next| next.tick);
                let batch = &samples[start..samples.len().min(end + 1)];
                match kind {
                    PlotKind::Trend => self.layers.push(Layer {
                        team: line.team,
                        stroke: series_stroke(axes, shape, batch, until),
                        area: None,
                    }),
                    PlotKind::Difference(reference) => {
                        self.layers
                            .extend(difference_layers(axes, reference, shape, batch, until));
                    }
                }
            }
        }
    }
}

pub(super) struct Layer {
    pub(super) team: Option<MatchTeam>,
    pub(super) stroke: Option<Path>,
    pub(super) area: Option<Path>,
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "GPUI expects single-precision pixel coordinates"
)]
fn pixel_ratio(ratio: f64) -> f32 {
    ratio as f32
}

fn display_samples(
    axes: Axes,
    kind: PlotKind,
    shape: LineShape,
    samples: &[Sample<i64>],
) -> Vec<Sample<i64>> {
    let width = match shape {
        LineShape::Step => STEP_BUCKET_WIDTH,
        LineShape::Continuous => CONTINUOUS_BUCKET_WIDTH,
    };
    let bucket =
        |tick| (f64::from(axes.bounds.size.width / width) * axes.time.fraction(tick)).floor();
    let mut visible = Vec::new();
    for run in samples.chunk_by(|a, b| match kind {
        PlotKind::Trend => a.value.is_some() == b.value.is_some(),
        PlotKind::Difference(_) => a.value.map(i64::signum) == b.value.map(i64::signum),
    }) {
        visible.push(run[0]);
        for group in run.chunk_by(|a, b| bucket(a.tick).total_cmp(&bucket(b.tick)).is_eq()) {
            let mut low = group[0];
            let mut high = group[0];
            for &sample in &group[1..] {
                if sample.value < low.value {
                    low = sample;
                }
                if sample.value > high.value {
                    high = sample;
                }
            }
            if shape == LineShape::Step {
                visible.push(group[0]);
            }
            let mut extremes = [low, high];
            extremes.sort_unstable_by_key(|sample| sample.tick);
            visible.extend(extremes);
            if shape == LineShape::Step {
                visible.push(group[group.len() - 1]);
            }
        }
        visible.push(run[run.len() - 1]);
    }
    visible.dedup_by_key(|sample| sample.tick);
    visible
}

fn append_rounded(
    paths: &mut [&mut PathBuilder],
    mut previous: Point<Pixels>,
    mut points: impl Iterator<Item = Point<Pixels>>,
) -> Point<Pixels> {
    let Some(mut corner) = points.next() else {
        return previous;
    };
    for next in points {
        let entry = trim_corner(corner, previous);
        let exit = trim_corner(corner, next);
        for path in &mut *paths {
            path.line_to(entry);
            path.curve_to(exit, corner);
        }
        previous = corner;
        corner = next;
    }
    for path in paths {
        path.line_to(corner);
    }
    corner
}

fn trim_corner(corner: Point<Pixels>, neighbor: Point<Pixels>) -> Point<Pixels> {
    let dx = neighbor.x - corner.x;
    let dy = neighbor.y - corner.y;
    let segment_length = px(dx.as_f32().hypot(dy.as_f32()));
    let fraction = if segment_length <= CORNER_TRIM * 4.0 {
        0.25
    } else {
        CORNER_TRIM / segment_length
    };
    point(corner.x + dx * fraction, corner.y + dy * fraction)
}

fn series_stroke(
    axes: Axes,
    shape: LineShape,
    samples: &[Sample<i64>],
    until: GameTick,
) -> Option<Path> {
    let mut stroke = PathBuilder::stroke(SERIES_STROKE);
    let mut runs = samples
        .chunk_by(|left, right| left.value.is_some() == right.value.is_some())
        .peekable();
    while let Some(run) = runs.next() {
        let Some(first) = run[0].value else {
            continue;
        };
        let first = axes.point(run[0], first);
        stroke.move_to(first);
        let last = append_run(axes, shape, run, first, &mut [&mut stroke]);
        let end = runs.peek().map_or(until, |next| next[0].tick);
        stroke.line_to(point(axes.x(end), last.y));
    }
    stroke.build().ok()
}

fn append_run(
    axes: Axes,
    shape: LineShape,
    run: &[Sample<i64>],
    first: Point<Pixels>,
    paths: &mut [&mut PathBuilder],
) -> Point<Pixels> {
    if shape == LineShape::Continuous {
        let points = run[1..]
            .iter()
            .filter_map(|sample| sample.value.map(|value| axes.point(*sample, value)));
        return append_rounded(paths, first, points);
    }
    let mut last = first;
    for sample in &run[1..] {
        if let Some(value) = sample.value {
            let next = axes.point(*sample, value);
            for path in &mut *paths {
                path.line_to(point(next.x, last.y));
                path.line_to(next);
            }
            last = next;
        }
    }
    last
}

fn difference_layers(
    axes: Axes,
    reference: MatchTeam,
    shape: LineShape,
    samples: &[Sample<i64>],
    until: GameTick,
) -> Vec<Layer> {
    let mut strokes = [
        PathBuilder::stroke(SERIES_STROKE),
        PathBuilder::stroke(SERIES_STROKE),
    ];
    let mut areas = [PathBuilder::fill(), PathBuilder::fill()];
    let mut ties = PathBuilder::stroke(SERIES_STROKE);
    let zero = axes.y(0);
    let mut has_previous_value = false;
    let mut runs = samples
        .chunk_by(|left, right| left.value.map(i64::signum) == right.value.map(i64::signum))
        .peekable();

    while let Some(run) = runs.next() {
        let Some(first) = run[0].value else {
            has_previous_value = false;
            continue;
        };
        let next = runs.peek().map(|next| next[0]);
        let end = next.map_or(until, |next| next.tick);
        let left = point(axes.x(run[0].tick), zero);
        let right = point(axes.x(end), zero);
        if first == 0 {
            ties.move_to(left);
            ties.line_to(right);
        } else {
            let side = usize::from(first < 0);
            let stroke = &mut strokes[side];
            let area = &mut areas[side];
            let first_point = axes.point(run[0], first);
            stroke.move_to(if has_previous_value {
                left
            } else {
                first_point
            });
            if has_previous_value {
                stroke.line_to(first_point);
            }
            area.move_to(left);
            area.line_to(first_point);
            let last = append_run(axes, shape, run, first_point, &mut [stroke, area]);
            let endpoint = point(right.x, last.y);
            stroke.line_to(endpoint);
            if next.is_some_and(|next| next.value.is_some()) {
                stroke.line_to(right);
            }
            area.line_to(endpoint);
            area.line_to(right);
            area.close();
        }
        has_previous_value = true;
    }

    strokes
        .into_iter()
        .zip(areas)
        .zip([reference, reference.opponent()])
        .map(|((stroke, area), team)| Layer {
            team: Some(team),
            stroke: stroke.build().ok(),
            area: area.build().ok(),
        })
        .chain([Layer {
            team: None,
            stroke: ties.build().ok(),
            area: None,
        }])
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::replay::drawn_paths::drawn;
    use gpui_kit::size;

    fn axes(width: Pixels) -> Axes {
        Axes {
            bounds: Bounds::new(point(px(0.0), px(0.0)), size(width, px(100.0))),
            time: MatchTime::test_span(GameTick(1_000)),
            limit: 50.0,
            floor: -50.0,
        }
    }

    #[test]
    fn continuous_samples_keep_extrema_and_endpoints_with_width_based_density() {
        let samples = (0..=1_000)
            .map(|tick| Sample {
                tick: GameTick(tick),
                value: Some(match tick {
                    110 => 40,
                    120 => -40,
                    _ => i64::from(tick % 20),
                }),
            })
            .collect::<Vec<_>>();
        let compact = display_samples(
            axes(px(80.0)),
            PlotKind::Trend,
            LineShape::Continuous,
            &samples,
        );
        let wide = display_samples(
            axes(px(320.0)),
            PlotKind::Trend,
            LineShape::Continuous,
            &samples,
        );
        assert!(compact.len() <= 24);
        assert!(compact.len() < wide.len() && wide.len() <= 84);
        for visible in [compact, wide] {
            assert_eq!(visible.first().map(|sample| sample.tick), Some(GameTick(0)));
            assert_eq!(
                visible.last().map(|sample| sample.tick),
                Some(GameTick(1_000))
            );
            assert!(visible.iter().any(|sample| sample.tick == GameTick(110)));
            assert!(visible.iter().any(|sample| sample.tick == GameTick(120)));
            assert!(visible.windows(2).all(|pair| pair[0].tick < pair[1].tick));
        }
    }

    #[test]
    fn moving_or_stretching_a_plot_reuses_samples_but_repositions_its_paths() {
        let lines = [PlotSeries {
            team: Some(MatchTeam::Amber),
            samples: (0..=1_000)
                .map(|tick| Sample {
                    tick: GameTick(tick),
                    value: Some(i64::from(tick % 21)),
                })
                .collect(),
        }];
        let mut plot = axes(px(80.));
        let mut geometry = Geometry::default();
        let stroke =
            |geometry: &Geometry| drawn(geometry.layers[0].stroke.clone().expect("stroke")).bounds;
        geometry.update(
            plot,
            PlotKind::Trend,
            LineShape::Continuous,
            &lines,
            Phase::Settled,
        );
        let old = stroke(&geometry);
        let samples = geometry.samples[0].as_ptr();
        let count = geometry.samples[0].len();
        plot.bounds.origin = point(px(25.), px(12.));
        plot.bounds.size.height = px(200.);
        geometry.update(
            plot,
            PlotKind::Trend,
            LineShape::Continuous,
            &lines,
            Phase::Settled,
        );
        assert_eq!(samples, geometry.samples[0].as_ptr());
        let moved = stroke(&geometry);
        assert!(moved.left() > old.left());
        assert!(moved.size.height > old.size.height);

        plot.bounds.size.width = px(320.);
        geometry.update(
            plot,
            PlotKind::Trend,
            LineShape::Continuous,
            &lines,
            Phase::Active,
        );
        assert_eq!(geometry.samples[0].len(), count);
        assert!(stroke(&geometry).right() > moved.right());
        geometry.update(
            plot,
            PlotKind::Trend,
            LineShape::Continuous,
            &lines,
            Phase::Settled,
        );
        assert!(geometry.samples[0].len() > count);
        assert!(stroke(&geometry).right() > moved.right());
    }

    #[test]
    fn continuous_lines_preserve_gaps_even_within_a_single_display_bucket() {
        let plot = axes(px(80.));
        let samples = [
            (0, Some(5)),
            (402, Some(10)),
            (415, None),
            (485, Some(25)),
            (490, Some(40)),
            (1_000, Some(30)),
        ]
        .map(|(tick, value)| Sample {
            tick: GameTick(tick),
            value,
        });
        for kind in [PlotKind::Trend, PlotKind::Difference(MatchTeam::Amber)] {
            let visible = display_samples(plot, kind, LineShape::Continuous, &samples);
            let gap = visible
                .iter()
                .position(|s| s.value.is_none())
                .expect("missing observation");
            assert_eq!(visible[gap - 1].tick, GameTick(402));
            assert_eq!(visible[gap].tick, GameTick(415));
            assert_eq!(visible[gap + 1].tick, GameTick(485));
        }
    }

    #[test]
    fn corner_rounding_is_limited_by_pixels_and_neighbor_spacing() {
        let corner = point(px(5.0), px(5.0));
        assert_eq!(
            trim_corner(corner, point(px(15.0), px(5.0))),
            point(px(6.5), px(5.0))
        );
        assert_eq!(
            trim_corner(corner, point(px(5.0), px(1.0))),
            point(px(5.0), px(4.0))
        );
        assert_eq!(trim_corner(corner, corner), corner);
    }

    #[test]
    fn dense_steps_preserve_spikes_and_draw_across_path_boundaries() {
        let mut axes = axes(px(2_000.));
        axes.time = MatchTime::test_span(GameTick(60_000));
        let line = PlotSeries {
            team: Some(MatchTeam::Amber),
            samples: (0..=60_000)
                .map(|tick| Sample {
                    tick: GameTick(tick),
                    value: Some(if tick == 7_003 {
                        49
                    } else {
                        i64::from(tick % 19) + 1
                    }),
                })
                .collect(),
        };
        let visible = display_samples(axes, PlotKind::Trend, LineShape::Step, &line.samples);
        assert!(visible.len() < 8_010);
        assert!(
            visible
                .iter()
                .any(|s| s.tick == GameTick(7_003) && s.value == Some(49))
        );
        for kind in [PlotKind::Trend, PlotKind::Difference(MatchTeam::Amber)] {
            let mut geometry = Geometry::default();
            geometry.update(
                axes,
                kind,
                LineShape::Step,
                std::slice::from_ref(&line),
                Phase::Settled,
            );
            let paths = geometry
                .layers
                .iter()
                .filter(|l| l.team == line.team)
                .map(|l| drawn(l.stroke.clone().expect("dense stroke")))
                .collect::<Vec<_>>();
            assert!(paths.len() > 1);
            assert!(paths.iter().all(|path| !path.curves.is_empty()));
            for pair in paths.windows(2) {
                assert!(pair[0].bounds.right() >= pair[1].bounds.left());
            }
            assert!(paths[0].bounds.left() <= axes.x(GameTick(0)));
            assert!(paths.last().unwrap().bounds.right() >= axes.x(axes.time.victory));
        }
    }

    #[test]
    fn stepped_difference_fill_waits_for_the_exact_change_tick() {
        let axes = axes(px(100.));
        let samples = [(0, 10), (400, 40), (800, -20)].map(|(tick, value)| Sample {
            tick: GameTick(tick),
            value: Some(value),
        });
        let layers = difference_layers(
            axes,
            MatchTeam::Amber,
            LineShape::Step,
            &samples,
            axes.time.victory,
        );
        let fill = drawn(layers[0].area.clone().expect("positive fill"));
        let upper_edge = fill
            .points()
            .filter(|point| point.y < axes.y(10))
            .map(|point| point.x)
            .min_by(|a, b| a.partial_cmp(b).unwrap());
        assert_eq!(upper_edge, Some(axes.x(GameTick(400))));
        assert_eq!(
            drawn(layers[1].area.clone().expect("negative fill"))
                .bounds
                .left(),
            axes.x(GameTick(800))
        );
    }

    #[test]
    fn difference_fills_meet_at_the_switch_tick_and_leave_unrecorded_spans_empty() {
        let axes = axes(px(80.0));
        let samples = [
            (0, Some(16)),
            (75, Some(36)),
            (175, Some(12)),
            (250, Some(-20)),
            (350, Some(-8)),
            (450, Some(-24)),
            (500, None),
            (750, Some(48)),
            (1_000, Some(0)),
        ]
        .map(|(tick, value)| Sample {
            tick: GameTick(tick),
            value,
        });
        let layers = difference_layers(
            axes,
            MatchTeam::Sapphire,
            LineShape::Continuous,
            &samples,
            axes.time.victory,
        );
        let above = drawn(layers[0].area.clone().expect("positive area"));
        let below = drawn(layers[1].area.clone().expect("negative area"));
        assert_eq!(layers[0].team, Some(MatchTeam::Sapphire));
        assert_eq!(layers[1].team, Some(MatchTeam::Amber));
        assert_eq!(above.bounds.bottom(), axes.y(0));
        assert_eq!(below.bounds.top(), axes.y(0));
        assert_eq!(below.bounds.left(), axes.x(GameTick(250)));
        assert_eq!(below.bounds.right(), axes.x(GameTick(500)));
        assert!(above.curves.iter().all(|curve| {
            curve.iter().all(|end| end.x <= axes.x(GameTick(250)))
                || curve.iter().all(|end| end.x >= axes.x(GameTick(750)))
        }));
    }
}
