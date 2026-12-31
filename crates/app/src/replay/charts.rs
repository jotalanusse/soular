mod geometry;
mod overlay;
mod reading;
mod saved;

use std::cell::{Cell, OnceCell, RefCell};
use std::rc::Rc;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{
    Bounds, Context, Div, Entity, InteractiveElement as _, MouseButton, ParentElement as _, Pixels,
    Stateful, StatefulInteractiveElement as _, Styled as _, Window, canvas, div, point, px,
};

use soular_analysis::{GameTick, MatchTeam};

use crate::chart;

use self::geometry::{Axes, Geometry};
use self::reading::Reading;
use super::dashboard::Dashboard;
use super::event_overlay::{self, EventTrack};
use super::layout::{axis_text, panel};
use super::model::statistics::{Measurement, Statistic, Unit};
use super::model::step_history::{Sample, StepHistory};
use super::model::{MatchTime, PreparedReplay};
use super::playback::time_at_pointer;
use super::selection::Selection;
use super::team_label::team_marker;
use super::time_axis::TimeAxis;
use super::transport::SeekSurface;

pub(super) trait PlotHost: Sized + 'static {
    fn preview_tick(&mut self, surface: SeekSurface, tick: GameTick, cx: &mut Context<Self>);
    fn leave_plot(&mut self, surface: SeekSurface, cx: &mut Context<Self>);
    fn scrub_tick(&mut self, surface: SeekSurface, tick: GameTick, cx: &mut Context<Self>);
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum PlotId {
    Trend,
    Difference,
}

impl PlotId {
    const fn seek_surface(self) -> SeekSurface {
        match self {
            Self::Trend => SeekSurface::Trend,
            Self::Difference => SeekSurface::Difference,
        }
    }

    pub(super) const fn name(self) -> &'static str {
        match self {
            Self::Trend => "trend-chart",
            Self::Difference => "difference-chart",
        }
    }
}

pub(super) struct Plot {
    measurement: Measurement,
    floor: i64,
    axis_limit: i64,
    kind: PlotKind,
    series: Vec<PlotSeries>,
    geometry: RefCell<Geometry>,
    bounds: Cell<Option<Bounds<Pixels>>>,
    overlay: OnceCell<Entity<overlay::PlotOverlay>>,
}

impl Plot {
    #[cfg(test)]
    pub(super) fn trend_value_at(&self, team: MatchTeam, tick: GameTick) -> Option<i64> {
        self.readings(tick)
            .into_iter()
            .find(|reading| reading.team == Some(team))?
            .value
    }

    #[cfg(test)]
    pub(super) fn difference_value_at(&self, tick: GameTick) -> Option<i64> {
        self.readings(tick).first()?.value
    }

    pub(super) fn trend(
        prepared: &PreparedReplay,
        selection: &Selection,
        measurement: impl Into<Measurement>,
    ) -> Self {
        let measurement = measurement.into();
        let statistic = measurement.statistic;
        let series: Vec<_> = MatchTeam::ALL
            .into_iter()
            .filter_map(|team| {
                let series = prepared.selected_team_series(selection, statistic, team)?;
                if measurement.is_rolling() {
                    let history = measurement.team_history(prepared, &series, team);
                    Some(PlotSeries {
                        team: Some(team),
                        samples: history.samples,
                    })
                } else {
                    Some(PlotSeries::from_history(team, &series.values.samples))
                }
            })
            .collect();
        Self::new(measurement, PlotKind::Trend, series, prepared.time.victory)
    }

    pub(super) fn difference(
        prepared: &PreparedReplay,
        selection: &Selection,
        measurement: impl Into<Measurement>,
        trend: &Self,
    ) -> Self {
        let measurement = measurement.into();
        let statistic = measurement.statistic;
        let reference = prepared.winner.unwrap_or(MatchTeam::Amber);
        let difference = |left: Option<&[Sample<i64>]>, right: Option<&[Sample<i64>]>| {
            if statistic == Statistic::TeamCohesion && (left.is_none() || right.is_none()) {
                return Vec::new();
            }
            StepHistory::combine(left, right, i64::checked_sub).samples
        };
        let samples = if trend.measurement == measurement
            && (measurement.is_rolling() || statistic == Statistic::TeamCohesion)
        {
            let team_samples = |team| {
                trend
                    .series
                    .iter()
                    .find(|line| line.team == Some(team))
                    .map(|line| line.samples.as_slice())
            };
            difference(team_samples(reference), team_samples(reference.opponent()))
        } else if measurement.is_rolling() {
            let [left, right] = [reference, reference.opponent()].map(|team| {
                let selected = prepared.selected_team_series(selection, statistic, team)?;
                Some(measurement.team_history(prepared, &selected, team))
            });
            difference(
                left.as_ref().map(|s| s.samples.as_slice()),
                right.as_ref().map(|s| s.samples.as_slice()),
            )
        } else {
            prepared.difference(selection, statistic, reference).samples
        };
        Self::new(
            measurement,
            PlotKind::Difference(reference),
            vec![PlotSeries {
                team: None,
                samples,
            }],
            prepared.time.victory,
        )
    }

    fn new(
        measurement: Measurement,
        kind: PlotKind,
        mut series: Vec<PlotSeries>,
        victory: GameTick,
    ) -> Self {
        for line in &mut series {
            let through_victory = line
                .samples
                .partition_point(|sample| sample.tick <= victory);
            line.samples.truncate(through_victory);
            if !measurement.is_rolling() && measurement.statistic.unit() == Unit::Meters {
                for sample in &mut line.samples {
                    sample.value = sample.value.and_then(|value| {
                        let meters = measurement
                            .statistic
                            .unit()
                            .display_amount(value.unsigned_abs());
                        Some(value.signum() * i64::try_from(meters).ok()?)
                    });
                }
                line.samples.dedup_by_key(|sample| sample.value);
                line.samples.shrink_to_fit();
            }
        }
        let axis_limit = axis_limit(
            series.iter().flat_map(|line| line.samples.iter()),
            measurement,
        );
        let floor = if measurement.is_rolling()
            && series.iter().any(|line| {
                line.samples
                    .iter()
                    .any(|sample| sample.value.is_some_and(|v| v < 0))
            }) {
            -axis_limit
        } else {
            kind.floor(axis_limit)
        };
        Self {
            measurement,
            floor,
            axis_limit,
            kind,
            series,
            geometry: RefCell::default(),
            bounds: Cell::default(),
            overlay: OnceCell::new(),
        }
    }

    pub(super) const fn measurement(&self) -> Measurement {
        self.measurement
    }

    pub(super) fn render(
        self: &Rc<Self>,
        prepared: &PreparedReplay,
        events: &Rc<EventTrack>,
        controls: Div,
        cx: &Context<Dashboard>,
    ) -> Stateful<Div> {
        let axis = TimeAxis::Chart(self.kind.id().name()).replay(prepared, cx);
        self.render_chart(prepared.time, axis, events, controls, cx)
    }

    pub(super) fn render_chart<T: PlotHost>(
        self: &Rc<Self>,
        time: MatchTime,
        time_axis: Div,
        events: &Rc<EventTrack>,
        controls: Div,
        cx: &Context<T>,
    ) -> Stateful<Div> {
        let chart = self.chart(time, events, cx);
        let id = self.kind.id().name();
        let gutter = if matches!(
            self.measurement.statistic.unit(),
            Unit::Percent | Unit::Health
        ) || self.measurement.scale() > 1
        {
            crate::theme::size::RATE_AXIS_GUTTER
        } else {
            crate::theme::size::AXIS_GUTTER
        };
        let gap = crate::theme::space::SECTION_GAP;
        let axis = div()
            .w(gutter)
            .flex_none()
            .flex()
            .flex_col()
            .justify_between()
            .items_start()
            .children(
                reading::axis_labels(self.kind, self.axis_limit, self.floor, self.measurement)
                    .into_iter()
                    .enumerate()
                    .map(|(index, label)| {
                        div()
                            .debug_selector(move || format!("{id}-y-{index}"))
                            .child(axis_text(label, cx).id(("y-axis", index)))
                    }),
            );
        let plot = div()
            .flex()
            .flex_grow(1.)
            .gap(gap)
            .child(axis)
            .child(chart.min_w_0().flex_1());
        let times = div()
            .ml(gutter + gap)
            .px(crate::theme::border::HAIRLINE)
            .child(time_axis);
        panel(id, self.kind.title(self.measurement), Some(controls), cx).child(
            div()
                .flex()
                .flex_col()
                .flex_grow(1.)
                .child(plot)
                .child(times),
        )
    }

    fn readings(&self, tick: GameTick) -> Vec<Reading> {
        self.series
            .iter()
            .map(|line| match self.kind {
                PlotKind::Trend => Reading::metric(line, tick),
                PlotKind::Difference(reference) => {
                    Reading::difference(reference, line.value_at(tick))
                }
            })
            .collect()
    }

    fn axes(&self, bounds: Bounds<Pixels>, time: MatchTime) -> Axes {
        Axes {
            bounds: event_overlay::time_bounds(bounds),
            time,
            limit: plot_number(self.axis_limit),
            floor: plot_number(self.floor),
        }
    }

    fn readout(
        self: &Rc<Self>,
        readings: &[Reading],
        time: MatchTime,
        tick: GameTick,
        cx: &gpui_kit::App,
    ) -> impl gpui_kit::IntoElement + use<> {
        let plot = Rc::clone(self);
        let id = self.kind.id().name();
        let chips = readings
            .iter()
            .map(|reading| {
                chart::value_chip(
                    reading.chip_text(self.kind, self.measurement),
                    reading
                        .team
                        .map(|team| team_marker(team, crate::theme::color::team(team).accent)),
                    cx,
                )
            })
            .collect();
        let mut values = readings.iter().filter_map(|reading| reading.value);
        let center = values.next().map(|first| {
            let (low, high) = values.fold((first, first), |(low, high), value| {
                (low.min(value), high.max(value))
            });
            low.midpoint(high)
        });
        chart::readout_layer(id, chips, move |bounds| {
            let axes = plot.axes(bounds, time);
            point(
                axes.x(tick),
                center.map_or_else(|| bounds.center().y, |value| axes.y(value)),
            )
        })
    }

    fn chart<T: PlotHost>(
        self: &Rc<Self>,
        time: MatchTime,
        events: &Rc<EventTrack>,
        cx: &Context<T>,
    ) -> Stateful<Div> {
        let id = self.kind.id();
        let measuring = Rc::clone(self);
        let painting = Rc::clone(self);
        let canvas = canvas(
            move |area, _, _| measuring.bounds.set(Some(area)),
            move |area, (), window, cx| painting.paint(area, time, window, cx),
        )
        .size_full();
        let surface = div()
            .relative()
            .size_full()
            .min_h(crate::theme::size::MIN_PLOT_HEIGHT)
            .child(canvas)
            .child(event_overlay::event_markers(
                Rc::clone(events),
                time,
                id.seek_surface(),
                cx,
            ));
        let hover = Rc::clone(self);
        let click = Rc::clone(self);
        div()
            .id("plot")
            .debug_selector(move || id.name().to_owned())
            .relative()
            .rounded(crate::theme::border::SMALL_RADIUS)
            .border_1()
            .border_color(gpui_kit::transparent_black())
            .on_mouse_move(
                cx.listener(move |view, event: &gpui_kit::MouseMoveEvent, _, cx| {
                    if let Some(area) = hover.bounds.get().map(event_overlay::time_bounds) {
                        view.preview_tick(
                            id.seek_surface(),
                            time_at_pointer(time, area, event.position.x),
                            cx,
                        );
                    }
                }),
            )
            .on_hover(cx.listener(move |view, hovered: &bool, _, cx| {
                if !hovered {
                    view.leave_plot(id.seek_surface(), cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |view, event: &gpui_kit::MouseDownEvent, _, cx| {
                    if let Some(area) = click.bounds.get().map(event_overlay::time_bounds) {
                        view.scrub_tick(
                            id.seek_surface(),
                            time_at_pointer(time, area, event.position.x),
                            cx,
                        );
                    }
                }),
            )
            .child(surface)
    }

    fn paint(
        &self,
        bounds: Bounds<Pixels>,
        time: MatchTime,
        window: &mut Window,
        cx: &gpui_kit::App,
    ) {
        if bounds.size.width <= px(0.0) {
            return;
        }
        let axes = self.axes(bounds, time);
        let bounds = axes.bounds;
        let theme = cx.theme();
        let mut geometry = self.geometry.borrow_mut();
        geometry.update(
            axes,
            self.kind,
            self.measurement.statistic.shape(),
            &self.series,
            crate::window_resize::Phase::read(window.window_handle(), cx),
        );
        for layer in &geometry.layers {
            if let (Some(team), Some(area)) = (layer.team, &layer.area) {
                window.paint_path(area.clone(), crate::theme::color::team(team).fill);
            }
        }
        chart::paint_grid(bounds, axes.y(0), window, cx);
        for layer in &geometry.layers {
            if let Some(stroke) = &layer.stroke {
                let color = layer.team.map_or(theme.foreground, |team| {
                    crate::theme::color::team(team).accent
                });
                window.paint_path(stroke.clone(), color);
            }
        }
    }
}

#[derive(Clone, Copy)]
enum PlotKind {
    Trend,
    Difference(MatchTeam),
}

impl PlotKind {
    const fn id(self) -> PlotId {
        match self {
            Self::Trend => PlotId::Trend,
            Self::Difference(_) => PlotId::Difference,
        }
    }

    fn title(self, measurement: Measurement) -> String {
        match self {
            Self::Trend => measurement.title().to_owned(),
            Self::Difference(_) => format!("{} difference", measurement.title()),
        }
    }

    const fn floor(self, axis_limit: i64) -> i64 {
        match self {
            Self::Trend => 0,
            Self::Difference(_) => -axis_limit,
        }
    }
}

struct PlotSeries {
    team: Option<MatchTeam>,
    samples: Vec<Sample<i64>>,
}

impl PlotSeries {
    fn from_history(team: MatchTeam, samples: &[Sample<u64>]) -> Self {
        Self {
            team: Some(team),
            samples: samples
                .iter()
                .map(|sample| Sample {
                    tick: sample.tick,
                    value: sample.value.and_then(|value| i64::try_from(value).ok()),
                })
                .collect(),
        }
    }

    fn value_at(&self, tick: GameTick) -> Option<i64> {
        super::model::step_history::value_at(&self.samples, tick)
    }
}

#[expect(
    clippy::cast_precision_loss,
    reason = "plot coordinates are approximate while readouts are exact"
)]
fn plot_number(value: i64) -> f64 {
    value as f64
}

fn axis_limit<'sample>(
    samples: impl Iterator<Item = &'sample Sample<i64>>,
    measurement: Measurement,
) -> i64 {
    let peak = samples
        .filter_map(|sample| sample.value)
        .map(i64::unsigned_abs)
        .max()
        .unwrap_or(0);
    let limit = chart::padded_limit(peak);
    let step = u64::from(measurement.display_step());
    let limit = if step > 1
        || matches!(
            measurement.statistic.unit(),
            Unit::Health | Unit::Count(_, _)
        ) {
        limit.checked_next_multiple_of(2 * step).unwrap_or(u64::MAX)
    } else {
        limit
    };
    limit.min(i64::MAX.unsigned_abs()).cast_signed()
}

#[cfg(test)]
mod tests {
    use super::{Measurement, PlotKind, Sample, axis_limit};
    use crate::replay::model::statistics::{Period, Statistic};
    use soular_analysis::{GameTick, MatchTeam};

    #[test]
    fn small_ranges_keep_three_distinct_ticks_at_the_display_precision() {
        for (stat, period, peak, expected) in [
            (Statistic::CurrentHealth, Period::FiveMinutes, 0, 2_000),
            (
                Statistic::MaximumHealth,
                Period::ThirtySeconds,
                1_500,
                2_000,
            ),
            (Statistic::DistanceTraveled, Period::OneMinute, 4, 20),
            (Statistic::TeamCohesion, Period::Cumulative, 1, 20_000),
            (Statistic::TeamCohesion, Period::OneMinute, 1, 20_000),
            (Statistic::Kills, Period::Cumulative, 2, 4),
        ] {
            let sample = Sample {
                tick: GameTick(1),
                value: Some(peak),
            };
            let metric = Measurement::new(stat, period);
            assert_eq!(axis_limit([&sample].into_iter(), metric), expected);
        }
    }

    #[test]
    fn chart_scale_adds_headroom_before_rounding_up() {
        let metric = Statistic::NetWorth.into();
        for (peak, expected) in [
            (0, 2),
            (1, 2),
            (2, 3),
            (9, 10),
            (10, 15),
            (50, 55),
            (65, 75),
            (90, 100),
            (91, 150),
            (650, 750),
            (6_500, 7_500),
            (65_000, 75_000),
            (650_000, 750_000),
            (6_500_000, 7_500_000),
            (i64::MAX, i64::MAX),
        ] {
            for value in [peak, -peak] {
                let samples = [Some(0), Some(value), None, Some(0)].map(|value| Sample {
                    tick: GameTick(0),
                    value,
                });
                let limit = axis_limit(samples.iter(), metric);
                assert_eq!(limit, expected, "peak {value}");
                assert_eq!(PlotKind::Trend.floor(limit), 0);
                assert_eq!(
                    PlotKind::Difference(MatchTeam::Amber).floor(limit),
                    -expected
                );
            }
        }
        assert_eq!(axis_limit([].iter(), metric), 2);
        let missing = Sample {
            tick: GameTick(0),
            value: None,
        };
        assert_eq!(axis_limit([missing].iter(), metric), 2);
    }
}
