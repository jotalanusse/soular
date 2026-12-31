use std::rc::{Rc, Weak};

use gpui_kit::{
    AnyElement, App, AppContext as _, AvailableSpace, Context, IntoElement, ParentElement as _,
    Render, StyleRefinement, Styled as _, Window, canvas, div, point,
};
use soular_analysis::GameTick;

use super::{Axes, MatchTime, Plot, Reading};
use crate::chart;
use crate::replay::marker_geometry::centered_square;
use crate::replay::team_label::paint_team_marker;

pub(super) struct PlotOverlay {
    plot: Weak<Plot>,
    time: MatchTime,
    tick: GameTick,
    cursor: Option<GameTick>,
}

impl Plot {
    pub(in crate::replay) fn layers<T: 'static>(
        self: &Rc<Self>,
        panel: AnyElement,
        time: MatchTime,
        tick: GameTick,
        cursor: Option<GameTick>,
        cx: &mut Context<T>,
    ) -> AnyElement {
        let overlay = self.overlay.get_or_init(|| {
            cx.new(|_| PlotOverlay {
                plot: Rc::downgrade(self),
                time,
                tick,
                cursor,
            })
        });
        div()
            .relative()
            .min_w_0()
            .grid()
            .grid_cols(1)
            .child(panel)
            .child(
                overlay
                    .clone()
                    .cached(StyleRefinement::default().absolute().inset_0().size_full()),
            )
            .into_any_element()
    }

    pub(in crate::replay) fn update_cursor(
        &self,
        tick: GameTick,
        cursor: Option<GameTick>,
        cx: &mut App,
    ) {
        if let Some(overlay) = self.overlay.get() {
            overlay.update(cx, |overlay, cx| {
                overlay.tick = tick;
                overlay.cursor = cursor;
                cx.notify();
            });
        }
    }
}

impl Render for PlotOverlay {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let plot = self.plot.upgrade();
        let (time, tick, cursor) = (self.time, self.tick, self.cursor);
        canvas(
            move |_, window, cx| {
                let plot = plot?;
                let area = plot.bounds.get()?;
                if !window.content_mask().bounds.intersects(&area) {
                    return None;
                }
                let readings = plot.readings(tick);
                let mut readout = div()
                    .relative()
                    .size_full()
                    .child(plot.readout(&readings, time, tick, cx))
                    .into_any_element();
                readout.prepaint_as_root(
                    area.origin,
                    area.size.map(AvailableSpace::Definite),
                    window,
                    cx,
                );
                Some((plot.axes(area, time), readings, readout))
            },
            move |_, layer, window, cx| {
                let Some((axes, readings, mut readout)) = layer else {
                    return;
                };
                if let Some(cursor) = cursor {
                    paint_cursor(axes, cursor, &readings, window, cx);
                }
                readout.paint(window, cx);
            },
        )
        .size_full()
    }
}

fn paint_cursor(axes: Axes, tick: GameTick, readings: &[Reading], window: &mut Window, cx: &App) {
    let x = axes.x(tick);
    chart::paint_cursor(axes.bounds, x, window, cx);
    for reading in readings {
        if let (Some(team), Some(value)) = (reading.team, reading.value) {
            paint_team_marker(
                team,
                centered_square(point(x, axes.y(value)), crate::theme::size::TEAM_MARKER),
                crate::theme::color::team(team).accent,
                window,
            );
        }
    }
}
