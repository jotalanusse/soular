use std::sync::Arc;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{
    App, AvailableSpace, Bounds, Div, InteractiveElement as _, IntoElement as _, MouseButton,
    ParentElement as _, Pixels, Styled as _, WeakEntity, canvas, div, point, px, size,
};
use soular_analysis::GameTick;

use crate::format::Clock;
use crate::theme::text::TextRole;

use super::charts::PlotHost as _;
use super::dashboard::Dashboard;
use super::model::{MatchTime, PreparedReplay};
use super::transport::SeekSurface;
use super::{event_overlay, layout::axis_text};

const TICK_HEIGHT: Pixels = px(3.);
const GAP: Pixels = px(4.);

pub(super) enum TimeAxis {
    Chart(&'static str),
    Timeline(WeakEntity<Dashboard>),
}

impl TimeAxis {
    pub(super) fn replay(self, prepared: &PreparedReplay, cx: &App) -> Div {
        self.draw(
            prepared.time,
            Arc::clone(&prepared.time_marks),
            prepared.elapsed_seconds(prepared.time.start),
            prepared.elapsed_seconds(prepared.time.victory),
            cx,
        )
    }

    pub(super) fn draw(
        self,
        time: MatchTime,
        marks: Arc<[(GameTick, u64)]>,
        start: u64,
        end: u64,
        cx: &App,
    ) -> Div {
        let start = Clock(start).to_string();
        let end = Clock(end).to_string();
        div().child(
            canvas(
                move |bounds, window, cx| {
                    let plot = event_overlay::time_bounds(bounds);
                    let mut measure = |tick: GameTick, text: String, suffix: String| {
                        let mut label = self.label(tick, text, suffix, cx).into_any_element();
                        let width = label
                            .layout_as_root(AvailableSpace::min_size(), window, cx)
                            .width;
                        let x = event_overlay::tick_x(tick, time, plot);
                        let left = (x - width / 2.)
                            .min(bounds.right() - width)
                            .max(bounds.left());
                        (
                            label,
                            Interval {
                                left,
                                right: left + width,
                            },
                            x,
                        )
                    };
                    let first = measure(time.start, start.clone(), "start".into());
                    let mut labels = vec![first];
                    if time.victory > time.start {
                        let last = measure(time.victory, end.clone(), "end".into());
                        let mut inner = Vec::new();
                        let mut spans = Vec::new();
                        for &(tick, minute) in marks.iter() {
                            if tick <= time.start || tick >= time.victory {
                                continue;
                            }
                            let text = Clock(minute * 60).to_string();
                            if text == start || text == end {
                                continue;
                            }
                            let measured = measure(tick, text, minute.to_string());
                            spans.push((minute / super::model::CLOCK_MARK_MINUTES, measured.1));
                            inner.push(Some(measured));
                        }
                        for index in visible(&spans, labels[0].1, last.1) {
                            labels.extend(inner[index].take());
                        }
                        labels.push(last);
                    }
                    for (label, span, _) in &mut labels {
                        label.prepaint_at(point(span.left, bounds.top() + TICK_HEIGHT), window, cx);
                    }
                    labels
                },
                |bounds, labels, window, cx| {
                    for (mut label, _, x) in labels {
                        window.paint_quad(gpui_kit::fill(
                            Bounds::new(point(x, bounds.top()), size(px(1.), TICK_HEIGHT)),
                            cx.theme().border,
                        ));
                        label.paint(window, cx);
                    }
                },
            )
            .w_full()
            .h(height(cx)),
        )
    }

    fn label(&self, tick: GameTick, text: String, suffix: String, cx: &App) -> Div {
        let label = div().child(axis_text(text, cx).id(("time-label", tick.0)));
        let id = match self {
            Self::Chart(id) => *id,
            Self::Timeline(_) => "timeline",
        };
        let label = label.debug_selector(move || format!("{id}-time-{suffix}"));
        let Self::Timeline(dashboard) = self else {
            return label;
        };
        let preview = dashboard.clone();
        let seek = dashboard.clone();
        label
            .cursor_pointer()
            .on_mouse_move(move |event, _, cx| {
                if event.pressed_button.is_none() {
                    let _ = preview.update(cx, |view, cx| {
                        view.preview_tick(SeekSurface::Timeline, tick, cx);
                    });
                    cx.stop_propagation();
                }
            })
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                let _ = seek.update(cx, |view, cx| {
                    view.scrub_tick(SeekSurface::Timeline, tick, cx);
                });
                cx.stop_propagation();
            })
    }
}

#[derive(Clone, Copy)]
struct Interval {
    left: Pixels,
    right: Pixels,
}

pub(super) fn height(cx: &App) -> Pixels {
    TICK_HEIGHT
        + TextRole::Figure
            .line_height()
            .to_pixels(cx.theme().font_size)
}

fn visible(indices: &[(u64, Interval)], start: Interval, end: Interval) -> Vec<usize> {
    let max = indices.last().map_or(0, |(ordinal, _)| *ordinal);
    for stride in 1..=max {
        let mut previous = start.right;
        let mut selected = Vec::new();
        let mut fits = true;
        for (index, (ordinal, span)) in indices.iter().enumerate() {
            if ordinal % stride != 0 || span.left < start.right + GAP || span.right + GAP > end.left
            {
                continue;
            }
            if span.left < previous + GAP {
                fits = false;
                break;
            }
            selected.push(index);
            previous = span.right;
        }
        if fits {
            return selected;
        }
    }
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measured_labels_thin_in_regular_five_minute_steps_and_keep_both_ends_clear() {
        let span = |left: f32, width: f32| Interval {
            left: px(left),
            right: px(left + width),
        };
        let marks: Vec<_> = (1_u16..=7)
            .map(|i| (u64::from(i), span(f32::from(i) * 20., 27.)))
            .collect();
        assert_eq!(visible(&marks, span(0., 10.), span(151., 28.)), [1, 3, 5]);
        let marks: Vec<_> = (1_u16..=7)
            .map(|i| (u64::from(i), span(f32::from(i) * 12., 27.)))
            .collect();
        assert_eq!(visible(&marks, span(0., 2.), span(116., 20.)), [2, 5]);
    }
}
