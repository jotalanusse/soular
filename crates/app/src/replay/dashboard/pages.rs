use std::rc::Rc;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{
    AnyElement, Context, Div, IntoElement, ParentElement as _, Pixels, Size, Stateful, Styled as _,
    Window, div,
};
use soular_analysis::GameTick;

use super::{Dashboard, DashboardPage, MapPresentation, Panel, PlacementMode, picker};
use crate::replay::map;
use crate::replay::scoreboard::ScoreboardLayout;
use crate::replay::transcript::EventRows;
use crate::theme::border::HAIRLINE;
use crate::theme::size::{
    MAX_MAP_CARD, MIN_COMPARISON_PANEL_WIDTH, MIN_MAP_CARD, MIN_MAP_PANEL_WIDTH,
};
use crate::theme::space::{CARD_INSET, SECTION_GAP};

const OVERVIEW_COLUMNS: u16 = 16;
const MAP_COLUMNS: u16 = 6;
const CHART_COLUMNS: u16 = OVERVIEW_COLUMNS - MAP_COLUMNS;
const MAP_VIEWPORT_HEIGHT_SHARE: f32 = 0.60;

#[derive(Clone, Copy, PartialEq)]
pub(super) struct DashboardLayout {
    pub(super) resize: crate::window_resize::Phase,
    viewport: Size<Pixels>,
    columns: u16,
    font_size: Pixels,
    rem_size: Pixels,
}

impl DashboardLayout {
    pub(super) fn new(
        page: DashboardPage,
        viewport: Size<Pixels>,
        window: &Window,
        cx: &gpui_kit::App,
    ) -> Self {
        let (columns, span, minimum) = match page {
            DashboardPage::Overview => (OVERVIEW_COLUMNS, MAP_COLUMNS, MIN_MAP_PANEL_WIDTH),
            DashboardPage::Comparison => (2, 1, MIN_COMPARISON_PANEL_WIDTH),
        };
        let mut layout = Self {
            resize: crate::window_resize::Phase::read(window.window_handle(), cx),
            viewport,
            columns,
            font_size: cx.theme().font_size,
            rem_size: window.rem_size(),
        };
        if layout.width(span) < minimum.to_pixels(layout.rem_size) {
            layout.columns = 1;
        }
        layout
    }

    pub(super) fn preserves_height(self, previous: Self, panel: Panel) -> bool {
        if self.font_size != previous.font_size || self.rem_size != previous.rem_size {
            return false;
        }
        match panel {
            Panel::Playback => self.viewport.width == previous.viewport.width,
            Panel::Scoreboard => {
                let layout =
                    |view: Self| ScoreboardLayout::new(view.width(CHART_COLUMNS), view.font_size);
                layout(self) == layout(previous)
            }
            Panel::Trend | Panel::Difference => {
                self.width(CHART_COLUMNS) == previous.width(CHART_COLUMNS)
                    && (self.columns == 1 || self.map_min_height() == previous.map_min_height())
            }
            Panel::Lineup | Panel::Map | Panel::Transcript => true,
        }
    }

    fn span(self, columns: u16) -> u16 {
        columns.min(self.columns)
    }

    fn width(self, columns: u16) -> Pixels {
        let gap = SECTION_GAP.to_pixels(self.rem_size);
        let track = (self.viewport.width + gap) / f32::from(self.columns);
        track * f32::from(self.span(columns)) - gap
    }

    fn map_min_height(self) -> Pixels {
        let limit =
            (self.viewport.height * MAP_VIEWPORT_HEIGHT_SHARE).clamp(MIN_MAP_CARD, MAX_MAP_CARD);
        limit.min(self.width(MAP_COLUMNS)) - (CARD_INSET.to_pixels(self.rem_size) + HAIRLINE) * 2.
    }
}

impl Dashboard {
    pub(super) fn page_content(&mut self, layout: DashboardLayout, cx: &mut Context<Self>) -> Div {
        let mut panel = |kind| self.panels.element(kind, layout, cx);
        let grid = div().grid().grid_cols(layout.columns).gap(SECTION_GAP);
        if self.page == DashboardPage::Comparison {
            return grid
                .child(cell(
                    1,
                    self.lane_comparison.render(
                        &self.prepared,
                        self.snapshot.tick,
                        &self.selection,
                        cx,
                    ),
                ))
                .child(cell(
                    1,
                    self.formations.render(
                        &self.prepared,
                        self.snapshot.tick,
                        &self.selection,
                        layout.width(1),
                        cx,
                    ),
                ));
        }
        let left = layout.span(MAP_COLUMNS);
        let right = layout.span(CHART_COLUMNS);
        let grid = grid
            .child(cell(layout.columns, panel(Panel::Lineup)))
            .child(cell(left, panel(Panel::Map)));
        let trend = panel(Panel::Trend);
        let difference = panel(Panel::Difference);
        let events = div()
            .relative()
            .child(div().absolute().inset_0().child(panel(Panel::Transcript)));
        let scoreboard = panel(Panel::Scoreboard);
        let time = self.prepared.time;
        let tick = self.snapshot.tick;
        let trend = self.trend.layers(trend, time, tick, self.chart_cursor, cx);
        let difference = self
            .difference
            .layers(difference, time, tick, self.chart_cursor, cx);
        let grid = grid.child(chart_pair(trend, difference).col_span(right));
        if layout.columns == 1 {
            return grid.child(
                div()
                    .col_span_full()
                    .grid()
                    .grid_cols(1)
                    .grid_rows(2)
                    .gap(SECTION_GAP)
                    .child(events)
                    .child(scoreboard),
            );
        }
        grid.child(events.col_span(left))
            .child(cell(right, scoreboard))
    }

    pub(super) fn panel_content(
        &mut self,
        kind: Panel,
        layout: DashboardLayout,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match kind {
            Panel::Map => self
                .map_panel(layout.map_min_height(), cx)
                .unwrap_or_else(|| map::unavailable(cx))
                .into_any_element(),
            Panel::Lineup => self
                .render_lineup(layout.viewport.width, window, cx)
                .into_any_element(),
            Panel::Playback => self.playback_bar(cx).into_any_element(),
            Panel::Scoreboard => self
                .scoreboard
                .render(
                    &self.snapshot,
                    &self.selection,
                    layout.width(CHART_COLUMNS),
                    cx,
                )
                .into_any_element(),
            Panel::Transcript => self
                .transcript_panel(layout.width(MAP_COLUMNS), cx)
                .absolute()
                .inset_0()
                .into_any_element(),
            Panel::Trend | Panel::Difference => {
                let (plot, control) = if kind == Panel::Trend {
                    (&self.trend, &self.trend_picker)
                } else {
                    (&self.difference, &self.difference_picker)
                };
                plot.render(&self.prepared, &self.events, control.render(cx), cx)
                    .into_any_element()
            }
        }
    }

    pub(in crate::replay) fn map_panel(
        &mut self,
        min_height: Pixels,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let map = self.prepared.map.as_ref()?;
        let position = self.transport.position(self.prepared.time);
        let match_paused = self.prepared.is_paused_at(position.tick);
        let following =
            (!match_paused && position.subtick > 0.0 && position.tick < self.prepared.time.victory)
                .then(|| GameTick(position.tick.0 + 1))
                .filter(|&next| !self.prepared.is_paused_at(next));
        let placement = self
            .transport
            .playback_start()
            .map_or(PlacementMode::Fixed, |start| PlacementMode::Playback {
                start,
            });
        let frame = self
            .map_frames
            .display(map, position, following, placement)?;
        Some(map.render(
            &frame,
            &self.prepared,
            MapPresentation {
                min_height,
                scroll: self.scroll.map.clone(),
                layer_picker: &self.layer_picker,
                camera: self.map_camera,
                layers: self.map_layers,
                selection: &self.selection,
                player_layout: Rc::clone(&self.player_layout),
                marker_images: self.marker_images.clone(),
                trail_paths: Rc::clone(&self.trail_paths),
                presence_view: &mut self.presence_view,
            },
            cx,
        ))
    }

    fn transcript_panel(&self, width: Pixels, cx: &Context<Self>) -> Stateful<Div> {
        let filter = picker::field(
            "transcript-filter-trigger",
            &self.event_picker,
            crate::theme::size::PICKER_WIDTH,
        );
        crate::replay::layout::panel("match-events", "Match events", Some(filter), cx).child(
            self.transcript.render(
                EventRows {
                    prepared: self.prepared.clone(),
                    selection: self.selection.clone(),
                },
                self.snapshot.tick,
                width,
                self.scroll.transcript.clone(),
                cx,
            ),
        )
    }
}

fn cell(columns: u16, content: impl IntoElement) -> Div {
    div()
        .col_span(columns)
        .grid()
        .grid_cols(1)
        .min_w_0()
        .child(content)
}

fn chart_pair(trend: AnyElement, difference: AnyElement) -> Div {
    div()
        .grid()
        .grid_cols(1)
        .grid_rows(2)
        .min_w_0()
        .gap(SECTION_GAP)
        .child(trend)
        .child(difference)
}
