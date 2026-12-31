use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use gpui_kit::component::scroll::Scrollbar;
use gpui_kit::{
    App, Context, IntoElement, ParentElement as _, Pixels, Render, Styled as _, Window, div,
};
use soular_analysis::{GameTick, MatchTeam};

use super::charts::{Plot, PlotHost, PlotId};
use super::event_overlay::EventTrack;
use super::model::statistics::Attribution;
use super::model::{CLOCK_MARK_MINUTES, MatchTime};
use super::scoreboard::saved_scoreboard;
use super::statistic_controls::{StatisticControls, Surface};
use super::time_axis::TimeAxis;
use super::transport::{SeekSurface, Transport};
use crate::library::model::SavedHistory;
use crate::library::records::SavedMatch;
use crate::theme::{size, space};

const MINUTE_MS: u64 = 60_000;

pub(crate) struct SavedLayout {
    pub(crate) is_beside: bool,
    width: Pixels,
    columns: u16,
}

impl SavedLayout {
    pub(crate) fn new(window: &Window, cx: &App) -> Self {
        let rem = window.rem_size();
        let width = crate::app::content_width(window, cx) - Scrollbar::width();
        let gap = space::SECTION_GAP.to_pixels(rem);
        let info = size::MATCH_INFO_WIDTH.to_pixels(rem) + gap;
        let pair = size::PROFILE_PANEL_MIN_WIDTH.to_pixels(rem) * 2. + gap;
        let is_beside = width >= pair + info;
        let columns = if width >= pair { 2 } else { 1 };
        Self {
            is_beside,
            width: if is_beside { width - info } else { width },
            columns,
        }
    }
}

pub(crate) struct SavedDashboard {
    history: Arc<SavedHistory>,
    reference: MatchTeam,
    time: MatchTime,
    marks: Arc<[(GameTick, u64)]>,
    samples: Vec<GameTick>,
    charts: [Chart; 2],
    events: Rc<EventTrack>,
    transport: Transport,
    open_player: OpenPlayer,
}

impl SavedDashboard {
    pub(crate) fn new(
        game: &SavedMatch,
        history: Arc<SavedHistory>,
        window: &mut Window,
        cx: &mut Context<Self>,
        open: impl Fn(String, &mut App) + 'static,
    ) -> Self {
        let reference = game.winner.unwrap_or(MatchTeam::Amber);
        let time = MatchTime::from_millis(game.duration_ms);
        let marks = (1..=u64::from(time.victory.0) / MINUTE_MS / CLOCK_MARK_MINUTES)
            .filter_map(|step| {
                let minutes = step * CLOCK_MARK_MINUTES;
                let at = u32::try_from(minutes * MINUTE_MS).ok()?;
                Some((GameTick(at), minutes))
            })
            .collect();
        let mut samples = vec![time.start, time.victory];
        samples.extend(
            history
                .players
                .iter()
                .flat_map(|player| player.samples.iter().map(|s| s.elapsed_ms))
                .chain(history.teams.iter().flatten().map(|s| s.elapsed_ms))
                .filter_map(|ms| u32::try_from(ms).ok().map(GameTick))
                .filter(|&tick| tick <= time.victory),
        );
        samples.sort_unstable();
        samples.dedup();
        let events = EventTrack::saved(game, &history);
        let charts = [
            (PlotId::Trend, Surface::Trend),
            (PlotId::Difference, Surface::Difference),
        ]
        .map(|(id, surface)| {
            let controls = StatisticControls::new(surface, window, cx, Self::changed);
            let plot = Rc::new(Plot::from_saved(
                &history,
                &samples,
                time,
                reference,
                id,
                controls.measurement(cx),
            ));
            Chart { id, controls, plot }
        });
        Self {
            history,
            reference,
            time,
            marks,
            samples,
            charts,
            events,
            transport: Transport::default(),
            open_player: Rc::new(open),
        }
    }

    fn changed(&mut self, _: Attribution, cx: &mut Context<Self>) {
        for chart in &mut self.charts {
            let measurement = chart.controls.measurement(cx);
            if chart.plot.measurement() != measurement {
                chart.plot = Rc::new(Plot::from_saved(
                    &self.history,
                    &self.samples,
                    self.time,
                    self.reference,
                    chart.id,
                    measurement,
                ));
            }
        }
        cx.notify();
    }

    fn sample(&self, at: GameTick) -> GameTick {
        let end = self.samples.partition_point(|&tick| tick <= at);
        self.samples[end.saturating_sub(1)]
    }

    fn refresh(&self, cx: &mut Context<Self>) {
        let tick = self.transport.tick(self.time);
        for chart in &self.charts {
            chart.plot.update_cursor(tick, self.transport.cursor(), cx);
        }
        cx.notify();
    }
}

impl PlotHost for SavedDashboard {
    fn preview_tick(&mut self, surface: SeekSurface, tick: GameTick, cx: &mut Context<Self>) {
        if self.transport.preview(surface, self.sample(tick)) {
            self.refresh(cx);
        }
    }

    fn leave_plot(&mut self, surface: SeekSurface, cx: &mut Context<Self>) {
        if self.transport.leave(surface, Instant::now()) {
            self.refresh(cx);
        }
    }

    fn scrub_tick(&mut self, surface: SeekSurface, tick: GameTick, cx: &mut Context<Self>) {
        self.transport.scrub(surface, self.sample(tick));
        self.refresh(cx);
    }
}

impl Render for SavedDashboard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let layout = SavedLayout::new(window, cx);
        let tick = self.transport.tick(self.time);
        let charts = self.charts.each_ref().map(|chart| {
            let axis = TimeAxis::Chart(chart.id.name()).draw(
                self.time,
                Arc::clone(&self.marks),
                0,
                u64::from(self.time.victory.0) / 1000,
                cx,
            );
            let panel = chart.plot.render_chart(
                self.time,
                axis,
                &self.events,
                chart.controls.render(cx),
                cx,
            );
            chart.plot.layers(
                panel.into_any_element(),
                self.time,
                tick,
                self.transport.cursor(),
                cx,
            )
        });
        let open = Rc::clone(&self.open_player);
        let scoreboard = saved_scoreboard(
            &self.history,
            u64::from(tick.0),
            layout.width,
            cx,
            move |_, id, cx| open(id, cx),
        );
        div()
            .flex()
            .flex_col()
            .gap(space::SECTION_GAP)
            .child(
                div()
                    .grid()
                    .grid_cols(layout.columns)
                    .gap(space::SECTION_GAP)
                    .children(charts),
            )
            .child(scoreboard)
    }
}

struct Chart {
    id: PlotId,
    controls: StatisticControls,
    plot: Rc<Plot>,
}

type OpenPlayer = Rc<dyn Fn(String, &mut App)>;
