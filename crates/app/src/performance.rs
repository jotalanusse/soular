mod details;
mod history_chart;
mod metric;
mod reading;
mod storage_overview;

use std::time::Duration;

use gpui_kit::component::{
    Sizable as _,
    label::Label,
    select::{Select, SelectEvent, SelectItem, SelectState},
};
use gpui_kit::{
    App, AppContext as _, Context, Div, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, Render, ScrollHandle, SharedString, Styled as _, Subscription,
    Window, div,
};

use crate::artwork::CacheStats;
use crate::configuration::Change;
use crate::diagnostics::graphics::GraphicsInfo;
use crate::diagnostics::performance::{HISTORY_RETENTION, PerformanceSampler};
use crate::storage;
use crate::theme::text::{TextRole, TextStyled as _};
use crate::theme::{self, space};
use metric::Metric;
use storage_overview::StorageOverview;

pub(crate) struct PerformancePage {
    sampler: Entity<PerformanceSampler>,
    graphics: GraphicsInfo,
    storage: Option<Entity<StorageOverview>>,
    artwork: Option<CacheStats>,
    scroll: ScrollHandle,
    range: Entity<SelectState<Vec<HistoryRange>>>,
    inspection_age: Option<Duration>,
    _selection: Subscription,
    _observation: Subscription,
    _display: Subscription,
}

impl PerformancePage {
    pub(crate) fn new(
        sampler: Entity<PerformanceSampler>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let observation = cx.observe(&sampler, |page, _, cx| {
            page.artwork = None;
            cx.notify();
        });
        let display = cx.observe_window_display(window, Self::capture_display);
        let saved = storage::configuration(cx).performance_range;
        let range = crate::picker::select_state(&HistoryRange::ALL, saved, window, cx);
        let selection = cx.subscribe(
            &range,
            |page, state, _: &SelectEvent<Vec<HistoryRange>>, cx| {
                if let Some(range) = state.read(cx).selected_value().copied() {
                    storage::update(cx, &Change::PerformanceRange(range));
                }
                page.inspection_age = None;
                cx.notify();
            },
        );
        let graphics = GraphicsInfo::capture(window, cx);
        tracing::debug!(
            event = "graphics.initialized",
            renderer = graphics.renderer,
            adapter_available = graphics.adapter.is_some(),
            software_emulated = graphics
                .adapter
                .as_ref()
                .map(|gpu| gpu.is_software_emulated),
            refresh_available = graphics.refresh_interval.is_some(),
            "graphics information captured"
        );
        Self {
            sampler,
            graphics,
            storage: None,
            artwork: None,
            scroll: ScrollHandle::new(),
            range,
            inspection_age: None,
            _selection: selection,
            _observation: observation,
            _display: display,
        }
    }

    pub(crate) fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.storage = Some(cx.new(StorageOverview::new));
        self.capture_display(window, cx);
    }

    pub(crate) fn leave(&mut self) {
        self.storage = None;
    }

    #[cfg(test)]
    pub(crate) fn show_sample(&self, cx: &mut App) {
        self.sampler.update(cx, PerformanceSampler::show_sample);
    }

    fn capture_display(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.graphics = GraphicsInfo::capture(window, cx);
        self.artwork = None;
        self.inspection_age = None;
        cx.notify();
    }

    fn selected_range(&self, cx: &App) -> HistoryRange {
        self.range
            .read(cx)
            .selected_value()
            .copied()
            .unwrap_or(HistoryRange::DEFAULT)
    }

    fn inspect(&mut self, age: Option<Duration>, cx: &mut Context<Self>) {
        let range = self.selected_range(cx);
        let history = &self.sampler.read(cx).history;
        let at = |age: Option<Duration>| {
            age.and_then(|age| history.sample_at_age(age, range.duration))
                .map(|s| s.at)
        };
        let changed = at(self.inspection_age) != at(age);
        self.inspection_age = age;
        if changed {
            cx.notify();
        }
    }

    fn range_controls(&self, cx: &App) -> Div {
        theme::page_controls()
            .child(Label::new("Time range").text_role(TextRole::Body))
            .child(
                div()
                    .debug_selector(|| "performance-range".into())
                    .w(theme::size::PICKER_WIDTH)
                    .child(
                        theme::picker_trigger(
                            Select::new(&self.range).with_size(theme::size::PICKER),
                            cx,
                        )
                        .id("history-range")
                        .menu_width(theme::size::PICKER_WIDTH),
                    ),
            )
    }

    fn content(&mut self, width: Pixels, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let rem_size = window.rem_size();
        let width = width - space::PAGE_INSET.to_pixels(rem_size) * 2.;
        let min = theme::size::MIN_HISTORY_CARD_WIDTH.to_pixels(rem_size);
        let range = self.selected_range(cx);
        let artwork = self.artwork.get_or_insert_with(|| CacheStats::read(cx));
        let sampler = self.sampler.read(cx);
        let history = &sampler.history;
        let selected = self
            .inspection_age
            .and_then(|age| history.sample_at_age(age, range.duration));
        let chart = |metric| history_chart::card(metric, history, selected, range, cx);
        let process = [Metric::Memory, Metric::Cpu, Metric::Gpu].map(chart);
        let playback = [Metric::Fps, Metric::FrameTime].map(chart);
        let details = [
            details::memory(sampler, cx),
            details::artwork(artwork, cx),
            details::graphics(sampler, &self.graphics, cx),
        ];
        let grid = |columns| div().grid().grid_cols(columns).gap(space::SECTION_GAP);
        let page = div()
            .p(space::PAGE_INSET)
            .flex()
            .flex_col()
            .gap(space::SECTION_GAP)
            .child(self.range_controls(cx));
        let chart_count = process.len() + playback.len();
        let columns = theme::card_columns(width, min, chart_count, rem_size);
        let charts = if usize::from(columns) == chart_count {
            page.child(grid(columns).children(process).children(playback))
        } else if columns >= 3 {
            page.child(grid(3).children(process))
                .child(grid(2).children(playback))
        } else {
            let [memory, cpu, gpu] = process;
            page.child(
                grid(columns)
                    .child(memory)
                    .child(cpu)
                    .child(gpu.col_span(columns))
                    .children(playback),
            )
        };
        let detail_columns = match columns {
            1 => 1,
            2 | 3 => 2,
            _ => 4,
        };
        let cards = grid(detail_columns)
            .children(details)
            .children(self.storage.clone());
        charts.child(cards)
    }
}

impl Render for PerformancePage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::scroll::page("performance-page", &self.scroll, cx, Self::content)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct HistoryRange {
    pub(crate) duration: Duration,
    label: &'static str,
}

impl HistoryRange {
    pub(crate) const DEFAULT: Self = Self {
        duration: Duration::from_mins(5),
        label: "5 minutes",
    };
    pub(crate) const ALL: [Self; 3] = [
        Self {
            duration: Duration::from_mins(1),
            label: "1 minute",
        },
        Self::DEFAULT,
        Self {
            duration: HISTORY_RETENTION,
            label: "10 minutes",
        },
    ];
}

impl SelectItem for HistoryRange {
    type Value = Self;

    fn title(&self) -> SharedString {
        self.label.into()
    }

    fn value(&self) -> &Self {
        self
    }
}

#[cfg(test)]
mod tests {
    use gpui::{AppContext as _, GpuSpecs, VisualTestContext, px, size};
    use soular_test_support::{TemporaryDirectory, TestResult};

    use super::{HistoryRange, PerformancePage, PerformanceSampler};
    use crate::configuration::Change;
    use crate::replay::ReplayView;
    use crate::storage::{
        self,
        tests::{flush, install_temporary},
    };
    use crate::test_support::{bounds, click, open_window, pixels, test_context};
    use crate::theme;

    #[test]
    fn performance_range_persists_across_sessions() -> TestResult {
        let root = TemporaryDirectory::new("performance-preferences")?;
        let mut cx = test_context();
        install_temporary(&mut cx, root.path())?;
        cx.update(|app| {
            storage::update(app, &Change::PerformanceRange(HistoryRange::ALL[0]));
        });
        let (window, page) = open_window(&mut cx, |window, app| {
            let replay = app.new(|_| ReplayView::default());
            let sampler = app.new(|cx| PerformanceSampler::new(replay.downgrade(), cx));
            app.new(|cx| PerformancePage::new(sampler, window, cx))
        })?;
        let mut visual = VisualTestContext::from_window(window, &cx);
        assert_eq!(
            cx.read(|app| page.read(app).selected_range(app).duration.as_secs()),
            60
        );
        click(&mut visual, "performance-range")?;
        cx.refresh()?;
        visual.simulate_keystrokes("down down enter");
        cx.refresh()?;
        flush(&mut cx)?;
        assert_eq!(
            cx.read(storage::configuration)
                .performance_range
                .duration
                .as_secs(),
            600
        );
        cx.quit();
        Ok(())
    }

    #[test]
    fn long_adapter_names_wrap_above_the_activity_readings() -> TestResult {
        let mut cx = test_context();
        let (window, page) = open_window(&mut cx, |window, app| {
            let replay = app.new(|_| ReplayView::default());
            let sampler = app.new(|cx| PerformanceSampler::new(replay.downgrade(), cx));
            sampler.update(app, PerformanceSampler::show_sample);
            app.new(|cx| PerformancePage::new(sampler, window, cx))
        })?;
        let mut visual = VisualTestContext::from_window(window, &cx);
        let width = pixels(&mut visual, theme::size::MIN_HISTORY_CARD_WIDTH)
            + pixels(&mut visual, theme::space::PAGE_INSET) * 2.;
        cx.simulate_window_resize(window, size(width, px(2000.)));
        cx.refresh()?;
        let short = bounds(&mut visual, "performance-adapter")?;
        page.update(&mut cx, |page, cx| {
            page.graphics.adapter = Some(GpuSpecs {
                device_name:
                    "Discrete graphics adapter with a long device name and a driver suffix".into(),
                ..Default::default()
            });
            cx.notify();
        });
        cx.refresh()?;
        let device = bounds(&mut visual, "performance-adapter")?;
        let activity = bounds(&mut visual, "performance-activity")?;
        let card = bounds(&mut visual, "performance-graphics-card")?;
        assert!(
            device.size.height > short.size.height,
            "{device:?}, {short:?}"
        );
        assert!(device.bottom() <= activity.top());
        assert!(device.is_contained_within(&card));
        assert!(activity.is_contained_within(&card));
        Ok(())
    }
}
