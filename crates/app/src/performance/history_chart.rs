use std::cell::Cell;
use std::rc::Rc;
use std::time::Instant;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{
    App, Bounds, Context, Div, InteractiveElement as _, IntoElement, MouseMoveEvent,
    ParentElement as _, PathBuilder, Pixels, Point, Stateful, StatefulInteractiveElement as _,
    Styled as _, Window, canvas, div, fill, point, px, size,
};

use super::reading::reading;
use super::{HistoryRange, Metric, PerformancePage};
use crate::chart;
use crate::diagnostics::performance::{History, Sample};
use crate::format::{Clock, MISSING};
use crate::replay::layout::panel;
use crate::theme::text::{TextRole, TextStyled as _};
use crate::theme::{self, space};

#[derive(Clone, Copy)]
struct Plot {
    metric: Metric,
    limit: f64,
    end: Option<Instant>,
    range: HistoryRange,
}

impl Plot {
    fn surface(
        self,
        history: &History,
        selected: Option<Sample>,
        cx: &Context<PerformancePage>,
    ) -> impl IntoElement {
        let id = self.metric.id();
        let page = cx.entity();
        let bounds = Rc::new(Cell::new(Bounds::default()));
        let measured = bounds.clone();
        let graph = canvas(
            move |area, _, _| measured.set(area),
            move |area, (), window, cx| {
                let history = &page.read(cx).sampler.read(cx).history;
                self.paint(area, history, selected, window, cx);
            },
        )
        .size_full();
        let mut surface = div()
            .id("plot")
            .debug_selector(move || format!("{id}-plot"))
            .relative()
            .flex_1()
            .min_w_0()
            .on_mouse_move(cx.listener(move |page, event: &MouseMoveEvent, _, cx| {
                let area = bounds.get();
                if area.size.width > px(0.) {
                    let fraction =
                        ((area.right() - event.position.x) / area.size.width).clamp(0., 1.);
                    let age = self.range.duration.mul_f32(fraction);
                    page.inspect(Some(age), cx);
                }
            }))
            .on_hover(cx.listener(|page, hovered: &bool, _, cx| {
                if !hovered {
                    page.inspect(None, cx);
                }
            }))
            .child(graph);
        if !history
            .samples_in(self.range.duration)
            .any(|s| self.metric.value(s).is_some())
        {
            surface = surface.child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .bg(cx.theme().group_box)
                            .px(space::ITEM_GAP)
                            .text_role(TextRole::Note)
                            .child(self.metric.empty_message()),
                    ),
            );
        }
        if let Some(sample) = selected
            && let Some(value) = self.metric.format(&sample)
        {
            let chip = chart::value_chip(value, None, cx);
            surface = surface.child(chart::readout_layer(id, vec![chip], move |area| {
                self.position(area, sample).unwrap_or_else(|| area.center())
            }));
        }
        surface
    }

    fn x(self, bounds: Bounds<Pixels>, at: Instant) -> Pixels {
        let age = self.end.unwrap_or(at).saturating_duration_since(at);
        bounds.right() - bounds.size.width * age.div_duration_f32(self.range.duration)
    }

    fn position(self, bounds: Bounds<Pixels>, sample: Sample) -> Option<Point<Pixels>> {
        #[expect(
            clippy::cast_possible_truncation,
            reason = "a normalized ordinate fits in an f32"
        )]
        let ratio = (self.metric.value(&sample)? / self.limit).clamp(0., 1.) as f32;
        Some(point(
            self.x(bounds, sample.at),
            bounds.bottom() - bounds.size.height * ratio,
        ))
    }

    fn paint(
        self,
        bounds: Bounds<Pixels>,
        history: &History,
        selected: Option<Sample>,
        window: &mut Window,
        cx: &App,
    ) {
        chart::paint_grid(bounds, bounds.bottom(), window, cx);
        for at in history.events_in(self.range.duration) {
            let height = space::SECTION_GAP.to_pixels(window.rem_size());
            window.paint_quad(fill(
                Bounds::new(
                    point(self.x(bounds, at), bounds.bottom() - height),
                    size(theme::border::HAIRLINE, height),
                ),
                cx.theme().muted_foreground,
            ));
        }
        let mut path = PathBuilder::stroke(theme::border::SERIES_STROKE);
        let mut connected = false;
        for &sample in history.samples_in(self.range.duration) {
            let Some(p) = self.position(bounds, sample) else {
                connected = false;
                continue;
            };
            if !connected || sample.is_segment_start {
                path.move_to(p);
                path.line_to(p + point(theme::border::HAIRLINE, px(0.)));
            } else {
                path.line_to(p);
            }
            connected = true;
        }
        if let Ok(trace) = path.build() {
            window.paint_path(trace, cx.theme().primary);
        }
        if let Some(sample) = selected {
            chart::paint_cursor(bounds, self.x(bounds, sample.at), window, cx);
            if let Some(p) = self.position(bounds, sample) {
                let side = theme::size::TEAM_MARKER;
                let origin = p - point(side / 2., side / 2.);
                window.paint_quad(
                    fill(Bounds::new(origin, size(side, side)), cx.theme().primary)
                        .corner_radii(side / 2.),
                );
            }
        }
    }
}

pub(super) fn card(
    metric: Metric,
    history: &History,
    selected: Option<Sample>,
    range: HistoryRange,
    cx: &Context<PerformancePage>,
) -> Stateful<Div> {
    let id = metric.id();
    let value = metric
        .latest(history, range.duration)
        .unwrap_or_else(|| MISSING.into());
    let (limit, labels) = metric.scale(history, range.duration);
    let scale = div()
        .flex_none()
        .w(theme::size::HISTORY_AXIS_WIDTH)
        .flex()
        .flex_col()
        .justify_between()
        .children(labels);
    let plot = Plot {
        metric,
        limit,
        end: history.samples.back().map(|s| s.at),
        range,
    };
    let axis = div()
        .flex()
        .justify_between()
        .ml(theme::size::HISTORY_AXIS_WIDTH + space::SECTION_GAP)
        .child(format!("−{}", range.label))
        .children(selected.zip(plot.end).map(|(sample, end)| {
            let age = end.saturating_duration_since(sample.at);
            format!("−{}", Clock(age.as_secs()))
        }))
        .child("Now");
    let chart = div()
        .id("history")
        .flex()
        .flex_col()
        .gap(space::ITEM_GAP)
        .text_role(TextRole::Figure)
        .text_color(cx.theme().muted_foreground)
        .child(
            div()
                .flex()
                .gap(space::SECTION_GAP)
                .h(theme::size::HISTORY_PLOT_HEIGHT)
                .flex_none()
                .child(scale)
                .child(plot.surface(history, selected, cx)),
        )
        .child(axis);
    panel(id, metric.label(), None, cx)
        .min_w_0()
        .child(reading(value))
        .child(chart)
}
