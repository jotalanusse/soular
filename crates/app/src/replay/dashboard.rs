mod pages;
mod panels;
mod tabs;
#[cfg(test)]
mod test_accessors;

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use gpui_kit::assets::IconName;
use gpui_kit::component::select::{SelectEvent, SelectState};
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Context, Div, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, Render, Size, Stateful, Styled as _, Subscription, Window, div, px,
    size,
};

use soular_analysis::{GameTick, LobbyPlayerSlot, MatchTeam};

use self::pages::DashboardLayout;
use self::panels::{Panel, Panels};
use super::charts::Plot;
use super::event_overlay::EventTrack;
use super::formations::Formations;
use super::lane_comparison::LaneComparison;
use super::lineup::{HeroLineup, LineupState};
use super::map::MapLayer;
use super::map::{
    MapCamera, MapFrames, MapLayers, MapPresentation, MarkerImages, PlacementMode, PlayerLayout,
    PresenceView, TrailPaths,
};
use super::model::statistics::Attribution;
use super::model::{PreparedReplay, Snapshot};
use super::playback::{self, SpeedItems};
use super::scoreboard::Scoreboard;
use super::scroll::ReplayScroll;
use super::selection::Selection;
use super::statistic_controls::{StatisticControls, Surface};
use crate::diagnostics::frame_rate::PlaybackFrameRate;
use crate::diagnostics::performance::PerformanceSampler;
use crate::picker::{self, Changed, Choices, Picker};
use crate::shortcuts::{PlaybackCommand, SKIP_SECONDS};
use crate::theme::space::{PAGE_INSET, SECTION_GAP};

use super::transcript::{EventType, TranscriptView};
use super::transport::{PlaybackSpeed, SeekSurface, Transport};

pub(super) struct Dashboard {
    prepared: Arc<PreparedReplay>,
    pub(super) sampler: Option<gpui_kit::WeakEntity<PerformanceSampler>>,
    panels: Panels,
    scoreboard: Scoreboard,
    lineup: HeroLineup,
    lane_comparison: LaneComparison,
    formations: Formations,
    selection: Selection,
    transcript: TranscriptView,
    trend_picker: StatisticControls,
    difference_picker: StatisticControls,
    speed: Entity<SelectState<SpeedItems>>,
    transport: Transport,
    snapshot: Snapshot,
    chart_cursor: Option<GameTick>,
    trend: Rc<Plot>,
    plotted_selection: Selection,
    events: Rc<EventTrack>,
    difference: Rc<Plot>,
    _subscriptions: [Subscription; 6],
    scroll: ReplayScroll,
    pub(super) layer_picker: Entity<Picker<MapLayer>>,
    event_picker: Entity<Picker<EventType>>,
    page: DashboardPage,
    pub(super) map_layers: MapLayers,
    pub(super) map_camera: MapCamera,
    marker_images: Rc<RefCell<MarkerImages>>,
    trail_paths: Rc<RefCell<TrailPaths>>,
    presence_view: PresenceView,
    map_frames: MapFrames,
    player_layout: Rc<RefCell<PlayerLayout>>,
    pub(super) frame_rate: PlaybackFrameRate,
    window: AnyWindowHandle,
}

impl Dashboard {
    pub(super) fn new(
        prepared: Arc<PreparedReplay>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut controls =
            |surface| StatisticControls::new(surface, window, cx, Self::measurement_changed);
        let trend_picker = controls(Surface::Trend);
        let difference_picker = controls(Surface::Difference);
        let lane_picker = controls(Surface::LaneComparison);
        #[cfg(feature = "frame-bench")]
        let layers = super::frame_bench::map_layers();
        #[cfg(not(feature = "frame-bench"))]
        let layers = MapLayers::default();
        let layer_picker = layers.picker(window, cx);
        let transcript = TranscriptView::new(&prepared.transcript, &EventType::ALL);
        let event_picker = cx.new(|cx| event_picker(window, cx));
        let speed = playback::speed_state(window, cx);
        let subscriptions = Self::subscriptions(&layer_picker, &event_picker, &speed, window, cx);
        let selection = Selection::default();
        let trend = Rc::new(Plot::trend(
            &prepared,
            &selection,
            trend_picker.measurement(cx),
        ));
        Self {
            sampler: None,
            panels: Panels::new(cx),
            scoreboard: Scoreboard::new(&prepared),
            lineup: HeroLineup::new(&prepared, cx),
            lane_comparison: LaneComparison::new(&prepared, lane_picker),
            formations: Formations::new(window, cx),
            layer_picker,
            event_picker,
            chart_cursor: None,
            snapshot: prepared.snapshot(prepared.time.victory),
            difference: Rc::new(Plot::difference(
                &prepared,
                &selection,
                difference_picker.measurement(cx),
                &trend,
            )),
            trend,
            plotted_selection: selection.clone(),
            events: EventTrack::new(&prepared, None),
            transcript,
            prepared,
            selection,
            trend_picker,
            difference_picker,
            speed,
            transport: Transport::default(),
            _subscriptions: subscriptions,
            scroll: ReplayScroll::default(),
            page: DashboardPage::Overview,
            map_layers: layers,
            map_camera: MapCamera::default(),
            marker_images: Rc::default(),
            trail_paths: Rc::default(),
            presence_view: PresenceView::default(),
            map_frames: MapFrames::default(),
            player_layout: Rc::default(),
            frame_rate: PlaybackFrameRate::default(),
            window: window.window_handle(),
        }
    }

    fn subscriptions(
        layer_picker: &Entity<Picker<MapLayer>>,
        event_picker: &Entity<Picker<EventType>>,
        speed: &Entity<SelectState<SpeedItems>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> [Subscription; 6] {
        [
            cx.on_release(|view, app| {
                view.presence_view.release(app);
                view.marker_images.borrow_mut().release(app);
            }),
            cx.subscribe(layer_picker, |view, picker, _: &Changed, cx| {
                tracing::debug!(
                    event = "ui.layers_changed",
                    layer_count = picker.read(cx).selected().len(),
                    "map layers changed"
                );
                let layers = MapLayers::from_selected(picker.read(cx).selected());
                view.set_map_layers(layers, cx);
            }),
            cx.subscribe(event_picker, |view, picker, _: &Changed, cx| {
                view.set_event_filter(&picker, cx);
            }),
            cx.subscribe(speed, |view, state, _: &SelectEvent<SpeedItems>, cx| {
                if let Some(speed) = state.read(cx).selected_value().copied() {
                    view.set_speed(speed, cx);
                }
            }),
            cx.observe_window_activation(window, |view, _, _| view.scroll.reset()),
            cx.observe_window_visibility(window, |view, visibility, _, cx| {
                view.frame_rate.interrupt();
                if visibility.is_visible() {
                    view.schedule_playback_frame(cx);
                }
            }),
        ]
    }

    fn set_event_filter(&mut self, picker: &Entity<Picker<EventType>>, cx: &mut Context<Self>) {
        let selected = picker.read(cx).selected();
        tracing::debug!(
            event = "ui.event_filter_changed",
            type_count = selected.len(),
            "match event filter changed"
        );
        self.transcript
            .set_types(&self.prepared.transcript, selected);
        self.panels.invalidate(Panel::Transcript, cx);
        cx.notify();
    }

    fn set_speed(&mut self, speed: PlaybackSpeed, cx: &mut Context<Self>) {
        self.transport.set_speed(speed, Instant::now());
        tracing::debug!(
            event = "playback.speed_changed",
            multiplier = speed.multiplier(),
            "playback speed changed"
        );
        self.panels.invalidate(Panel::Playback, cx);
        cx.notify();
    }

    fn set_map_layers(&mut self, layers: MapLayers, cx: &mut Context<Self>) {
        if layers.visible(MapLayer::Players) && !self.map_layers.visible(MapLayer::Players) {
            self.player_layout
                .borrow_mut()
                .reset_at(self.transport.tick(self.prepared.time));
        }
        self.map_layers = layers;
        cx.notify();
    }

    pub(super) fn toggle_hero(&mut self, slot: LobbyPlayerSlot, cx: &mut Context<Self>) {
        self.selection.toggle(slot);
        self.selection_changed(cx);
    }

    pub(super) fn focus_team(&mut self, team: MatchTeam, cx: &mut Context<Self>) {
        self.selection.focus_team(&self.prepared.roster, team);
        self.selection_changed(cx);
    }

    fn selection_changed(&mut self, cx: &mut Context<Self>) {
        tracing::debug!(
            event = "ui.selection_changed",
            all_players = self.selection.is_all(),
            team_selected = self.selection.focused_team().is_some(),
            "player selection changed"
        );
        self.refresh_readings(cx);
        self.lineup.invalidate_all(cx);
        for panel in [
            Panel::Scoreboard,
            Panel::Transcript,
            Panel::Trend,
            Panel::Difference,
            Panel::Playback,
        ] {
            self.panels.invalidate(panel, cx);
        }
        cx.notify();
    }

    pub(super) fn measurement_changed(&mut self, scope: Attribution, cx: &mut Context<Self>) {
        if scope == Attribution::Team {
            self.refresh_readings(cx);
            self.panels.remeasure_charts(cx);
        }
        cx.notify();
    }

    fn cursor_changed(&mut self, cx: &mut Context<Self>) {
        self.update_tick(cx);
        let cursor = self.transport.cursor();
        if self.chart_cursor != cursor {
            self.chart_cursor = cursor;
            self.trend.update_cursor(self.snapshot.tick, cursor, cx);
            self.difference
                .update_cursor(self.snapshot.tick, cursor, cx);
        }
        self.panels.invalidate(Panel::Playback, cx);
        self.schedule_playback_frame(cx);
        cx.notify();
    }

    fn update_tick(&mut self, cx: &mut Context<Self>) {
        let tick = self.selected_tick();
        if tick == self.snapshot.tick {
            return;
        }
        let next = self.prepared.snapshot(tick);
        if self.snapshot.teams != next.teams
            || self
                .snapshot
                .players
                .iter()
                .zip(&next.players)
                .any(|(a, b)| a.score != b.score)
        {
            self.panels.invalidate_reading(Panel::Scoreboard, cx);
        }
        self.lineup.invalidate_changed(&self.snapshot, &next, cx);
        if self
            .transcript
            .frontier(&self.prepared.transcript, self.snapshot.tick)
            != self.transcript.frontier(&self.prepared.transcript, tick)
        {
            self.panels.invalidate_reading(Panel::Transcript, cx);
        }
        self.snapshot = next;
    }

    fn playback_position_changed(&mut self, cx: &mut Context<Self>) {
        if self.selected_tick() != self.snapshot.tick {
            self.cursor_changed(cx);
        } else if self.page == DashboardPage::Overview && self.prepared.map.is_some() {
            self.panels.invalidate(Panel::Map, cx);
        }
    }

    pub(super) fn pin_tick(&mut self, tick: GameTick, cx: &mut Context<Self>) {
        self.transport.seek(tick, Instant::now());
        self.player_layout.borrow_mut().reset();
        self.cursor_changed(cx);
    }

    pub(super) fn playback_command(
        &mut self,
        command: PlaybackCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match command {
            PlaybackCommand::Toggle => self.toggle_playback(cx),
            PlaybackCommand::Rewind | PlaybackCommand::Forward => {
                let ticks = i64::from(self.prepared.time.ticks_for_seconds(SKIP_SECONDS));
                let offset = if command == PlaybackCommand::Rewind {
                    -ticks
                } else {
                    ticks
                };
                let tick = self.prepared.time.step(self.selected_tick(), offset);
                self.pin_tick(tick, cx);
            }
            PlaybackCommand::Faster | PlaybackCommand::Slower => {
                let delta = if command == PlaybackCommand::Faster {
                    1
                } else {
                    -1
                };
                let Some(speed) = self.transport.adjacent_speed(delta) else {
                    return;
                };
                self.speed.update(cx, |picker, cx| {
                    picker.set_selected_value(&speed, window, cx);
                });
                self.set_speed(speed, cx);
            }
        }
    }

    pub(super) fn toggle_playback(&mut self, cx: &mut Context<Self>) {
        self.transport.toggle(self.prepared.time, Instant::now());
        self.playback_activity(cx);
        self.cursor_changed(cx);
    }

    fn playback_activity(&self, cx: &mut Context<Self>) {
        tracing::debug!(
            event = "playback.state_changed",
            playing = self.transport.is_playing(),
            tick = self.selected_tick().0,
            "playback state changed"
        );
        if let Some(sampler) = &self.sampler {
            let _ = sampler.update(cx, |sampler, _| sampler.mark());
        }
    }

    fn schedule_playback_frame(&mut self, cx: &mut Context<Self>) {
        if !self.transport.is_advancing() {
            self.frame_rate.interrupt();
        }
        if !self.transport.claim_frame() {
            return;
        }
        let dashboard = cx.weak_entity();
        let window = self.window;
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, _| {
                window.on_next_frame(move |window, cx| {
                    let _ = dashboard.update(cx, |view, cx| view.playback_frame(window, cx));
                });
            });
        });
    }

    fn playback_frame(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.transport.frame_delivered();
        if !window.is_visible() {
            self.frame_rate.interrupt();
            return;
        }
        if !self.transport.is_advancing() {
            return;
        }
        let now = Instant::now();
        self.frame_rate.record(now);
        let changed = self.transport.advance(self.prepared.time, now);
        if !self.transport.is_playing() {
            self.playback_activity(cx);
            self.cursor_changed(cx);
            return;
        }
        if changed {
            self.playback_position_changed(cx);
        }
        self.schedule_playback_frame(cx);
    }

    pub(super) fn select_page(&mut self, page: DashboardPage, cx: &mut Context<Self>) {
        self.transport.clear_preview(Instant::now());
        if self.page != page {
            tracing::debug!(
                event = "ui.replay_tab_changed",
                from = self.page.label(),
                to = page.label(),
                "replay tab changed"
            );
            self.scroll.reset();
            self.scroll
                .page(page)
                .set_offset(gpui_kit::Point::default());
            if self.page == DashboardPage::Overview {
                self.presence_view.release(cx);
            }
            self.player_layout
                .borrow_mut()
                .reset_at(self.transport.tick(self.prepared.time));
            self.page = page;
        }
        self.cursor_changed(cx);
    }

    pub(super) fn lineup_state(&self) -> LineupState<'_> {
        LineupState {
            selection: &self.selection,
            snapshot: &self.snapshot,
        }
    }

    fn render_lineup(&self, width: Pixels, window: &Window, cx: &Context<Self>) -> Stateful<Div> {
        self.lineup.render(self.lineup_state(), width, window, cx)
    }

    fn selected_tick(&self) -> GameTick {
        self.transport.tick(self.prepared.time)
    }

    fn playback_bar(&self, cx: &Context<Self>) -> Div {
        let seek = playback::seek_slider(
            &self.prepared,
            self.transport.tick(self.prepared.time),
            &self.events,
            cx,
        );
        playback::transport_bar(&self.prepared, &self.transport, &self.speed, seek, cx)
    }
}

#[cfg(feature = "frame-bench")]
impl Dashboard {
    pub(super) fn trial_frame(
        &mut self,
        start: GameTick,
        elapsed: std::time::Duration,
        cx: &mut Context<Self>,
    ) {
        let position = self.prepared.time.elapsed_position(start.into(), elapsed);
        self.transport.trial_position(start, position);
        let is_new_tick = self.selected_tick() != self.snapshot.tick;
        self.playback_position_changed(cx);
        if is_new_tick && super::frame_bench::is_every_panel_per_tick() {
            self.lineup.invalidate_all(cx);
            for panel in [Panel::Transcript, Panel::Scoreboard] {
                self.panels.invalidate(panel, cx);
            }
        }
    }

    pub(super) fn marker_bytes(&self) -> usize {
        self.marker_images.borrow().bytes()
    }

    pub(super) fn trial_tick(&self) -> GameTick {
        self.selected_tick()
    }
}

#[cfg(any(test, feature = "frame-bench"))]
impl Dashboard {
    pub(super) fn panel_draws(&self, cx: &gpui_kit::App) -> [usize; 7] {
        let mut draws = self.panels.draws(cx);
        draws[Panel::Lineup.index()] = self.lineup.card_draws(cx);
        draws
    }
}

impl Dashboard {
    fn refresh_readings(&mut self, cx: &Context<Self>) {
        let trend = self.trend_picker.measurement(cx);
        let difference = self.difference_picker.measurement(cx);
        let changed = self.plotted_selection != self.selection;
        if self.plotted_selection.focused_team() != self.selection.focused_team() {
            self.events = EventTrack::new(&self.prepared, self.selection.focused_team());
        }
        if changed {
            self.plotted_selection.clone_from(&self.selection);
        }
        if changed || self.trend.measurement() != trend {
            self.trend = Rc::new(Plot::trend(&self.prepared, &self.selection, trend));
        }
        if changed || self.difference.measurement() != difference {
            self.difference = Rc::new(Plot::difference(
                &self.prepared,
                &self.selection,
                difference,
                &self.trend,
            ));
        }
    }

    pub(crate) fn pause(&mut self, cx: &mut Context<Self>) {
        self.scroll.reset();
        self.frame_rate.interrupt();
        self.transport.clear_preview(Instant::now());
        if self.transport.is_playing() {
            self.toggle_playback(cx);
        } else {
            self.cursor_changed(cx);
        }
    }
}

impl Dashboard {
    fn content(
        &mut self,
        viewport: Size<Pixels>,
        gutter: Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let insets = PAGE_INSET.to_pixels(window.rem_size()) * 2.;
        let width = (viewport.width - insets - gutter).max(px(0.));
        let layout = DashboardLayout::new(self.page, size(width, viewport.height), window, cx);
        let page = self.page_content(layout, cx);
        let playback = self.panels.element(Panel::Playback, layout, cx);
        let fixed_row = || div().flex_none().min_w_0().px(PAGE_INSET).mr(gutter);
        div()
            .id("replay-dashboard")
            .relative()
            .size_full()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .py(PAGE_INSET)
            .gap(SECTION_GAP)
            .child(self.scroll.capture(self.page))
            .child(fixed_row().key_context("ReplayTabs").child(self.tabs(cx)))
            .child(
                crate::scroll::scroll_area_with_gutter(
                    "replay-content",
                    self.scroll.page(self.page),
                    div()
                        .px(PAGE_INSET)
                        .child(page.relative().w_full().min_w_0()),
                    gutter,
                )
                .flex_1(),
            )
            .child(fixed_row().child(playback))
    }
}

impl super::charts::PlotHost for Dashboard {
    fn preview_tick(&mut self, surface: SeekSurface, tick: GameTick, cx: &mut Context<Self>) {
        if self.transport.preview(surface, tick) {
            self.cursor_changed(cx);
        }
    }
    fn leave_plot(&mut self, surface: SeekSurface, cx: &mut Context<Self>) {
        if self.transport.leave(surface, Instant::now()) {
            self.cursor_changed(cx);
        }
    }
    fn scrub_tick(&mut self, surface: SeekSurface, tick: GameTick, cx: &mut Context<Self>) {
        self.transport.scrub(surface, tick);
        self.player_layout.borrow_mut().reset();
        self.cursor_changed(cx);
    }
}

impl Render for Dashboard {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::scroll::measured(
            self.scroll.page(self.page).clone(),
            cx.entity(),
            Self::content,
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DashboardPage {
    Overview,
    Comparison,
}

impl DashboardPage {
    pub(super) const ALL: [Self; 2] = [Self::Overview, Self::Comparison];

    const fn label(self) -> &'static str {
        match self {
            Self::Overview => "Overview",
            Self::Comparison => "Comparison",
        }
    }
}

fn event_picker(window: &mut Window, cx: &mut Context<Picker<EventType>>) -> Picker<EventType> {
    Picker::new(
        "Event types",
        "Search event types",
        EventType::ALL.to_vec(),
        Choices::Multiple(IconName::ListFilter, EventType::ALL.to_vec()),
        window,
        cx,
    )
}
