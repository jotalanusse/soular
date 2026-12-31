mod changelog;
pub(crate) mod dialog;
mod graphics;
mod report;
mod system;
mod update;

use std::time::Instant;

use gpui_kit::component::{ActiveTheme as _, label::Label};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Div, Entity, FocusHandle, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, ScrollHandle, SharedString, Styled, Task, Window, div,
};

use self::dialog::ReportDialog;
use self::update::UpdatePanel;
use crate::diagnostics::SystemInfo;
use crate::diagnostics::graphics::GraphicsInfo;
use crate::diagnostics::performance::PerformanceSampler;
use crate::replay::ReplayView;
use crate::theme;
use crate::theme::text::{TextRole, TextStyled as _};

const REPOSITORY: &str = "https://github.com/jotalanusse/soular";
const ISSUES: &str = "https://github.com/jotalanusse/soular/issues";

pub(crate) struct AboutPage {
    updates: Option<Entity<UpdatePanel>>,
    information_scroll: ScrollHandle,
    changelog_scroll: ScrollHandle,
    system: Option<SystemInfo>,
    collection: Option<Task<()>>,
    replay: Entity<ReplayView>,
    sampler: Entity<PerformanceSampler>,
    dialog: Option<ReportDialog>,
    report_task: Option<Task<()>>,
    close_focus: FocusHandle,
    report_focus: FocusHandle,
}

impl AboutPage {
    pub(crate) fn new(
        replay: Entity<ReplayView>,
        sampler: Entity<PerformanceSampler>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            updates: UpdatePanel::start(window, cx),
            information_scroll: ScrollHandle::new(),
            changelog_scroll: ScrollHandle::new(),
            system: None,
            collection: None,
            replay,
            sampler,
            dialog: None,
            report_task: None,
            close_focus: cx.focus_handle(),
            report_focus: cx.focus_handle(),
        }
    }

    pub(crate) fn has_dialog(&self) -> bool {
        self.dialog.is_some()
    }

    pub(crate) fn open(&mut self, cx: &mut Context<Self>) {
        self.dialog = None;
        self.information_scroll
            .set_offset(gpui_kit::Point::default());
        self.changelog_scroll.set_offset(gpui_kit::Point::default());
        cx.notify();
        if self.system.is_none() && self.collection.is_none() {
            let worker = cx.background_spawn(async {
                let start = Instant::now();
                let system = SystemInfo::collect();
                tracing::debug!(
                    event = "diagnostics.system_collected",
                    elapsed_ms = start.elapsed().as_millis(),
                    processor_available = system.processor.is_some(),
                    memory_available = system.usable_memory.is_some(),
                    board_available = system.board.is_some(),
                    "system information collected"
                );
                system
            });
            self.collection = Some(cx.spawn(async move |view, cx| {
                let system = worker.await;
                let _ = view.update(cx, |view, cx| {
                    view.system = Some(system);
                    cx.notify();
                });
            }));
        }
    }

    #[cfg(test)]
    pub(crate) fn show_system(&mut self, system: SystemInfo) {
        self.system = Some(system);
    }

    fn open_report(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(system) = &self.system else { return };
        let summary = crate::storage::request(cx, "library_summary", |db, profile| {
            crate::database::usage::library_summary(&mut db.connection, profile)
        });
        let replay = self.replay.read(cx);
        let graphics = GraphicsInfo::capture(window, cx);
        let text = report::debug_report(
            system,
            &graphics,
            replay.playback_fps(cx),
            replay.game_version(),
            replay.failure_variant(),
            self.sampler.read(cx),
        );
        let errors = crate::logging::recent_errors();
        self.report_task = Some(cx.spawn_in(window, async move |view, cx| {
            let summary = summary.await;
            let text = report::finish(text, summary.as_ref().ok(), &errors);
            let _ = view.update_in(cx, |view, window, cx| {
                view.report_task = None;
                view.dialog = Some(ReportDialog::new(text));
                tracing::debug!(event = "report.previewed", "debug report preview opened");
                view.close_focus.focus(window, cx);
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn dismiss_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dialog.take().is_some() {
            self.report_focus.focus(window, cx);
            cx.notify();
        }
    }

    pub(crate) fn leave(&mut self) {
        self.report_task = None;
        self.dialog = None;
    }

    fn overview(&self, layout: FieldLayout, cx: &Context<Self>) -> Div {
        let theme = cx.theme();
        let is_modal = self.has_dialog();
        let version = panel("about-version", "Version", cx)
            .child(fields([
                field("Application version", env!("SOULAR_VERSION"), layout, cx),
                field(
                    "Project repository",
                    theme::link("project-repository", REPOSITORY, REPOSITORY, cx)
                        .underline()
                        .disabled(is_modal),
                    layout,
                    cx,
                ),
            ]))
            .children(self.updates.clone());
        let system = panel("about-system", "System information", cx).child(fields(
            system::rows(self.system.as_ref())
                .map(|(key, value)| field(key, Label::new(value), layout, cx)),
        ));
        let report = theme::button("create-report", theme::ButtonRole::Ordinary)
            .debug_selector(|| "create-report".into())
            .outline()
            .track_focus(&self.report_focus)
            .when(
                self.system.is_none() || self.report_task.is_some() || is_modal,
                theme::disabled_button,
            )
            .label("Create a debug report")
            .on_click(cx.listener(|view, _, window, cx| view.open_report(window, cx)));
        let footer = div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(theme::space::CARD_INSET)
            .child(
                div()
                    .debug_selector(|| "about-credit".into())
                    .text_color(theme.muted_foreground)
                    .child("Made with love by @jotalanusse"),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(theme::space::SECTION_GAP)
                    .child(
                        theme::link("report-problem", ISSUES, "Report a problem", cx)
                            .disabled(is_modal),
                    )
                    .child(report),
            );
        div()
            .flex()
            .flex_col()
            .gap(theme::space::SECTION_GAP)
            .child(version)
            .child(system)
            .child(footer)
    }
}

impl Render for AboutPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let information = crate::scroll::page(
            "about-page",
            &self.information_scroll,
            cx,
            |view, width, window, cx| {
                let layout =
                    if width < theme::size::MIN_ABOUT_COLUMN_WIDTH.to_pixels(window.rem_size()) {
                        FieldLayout::Stacked
                    } else {
                        FieldLayout::Inline
                    };
                view.overview(layout, cx)
            },
        );
        let changes = crate::scroll::page(
            "changelog-page",
            &self.changelog_scroll,
            cx,
            |_, _, _, cx| changelog::notes(cx),
        );
        let page = div()
            .flex()
            .size_full()
            .p(theme::space::PAGE_INSET)
            .gap(theme::space::SECTION_GAP)
            .child(information.flex_1().min_w_0())
            .child(changes.flex_1().min_w_0());
        div()
            .debug_selector(|| "about-region".into())
            .relative()
            .size_full()
            .child(page)
            .children(
                self.dialog
                    .as_ref()
                    .map(|dialog| dialog.render(&self.close_focus, window, cx)),
            )
    }
}

#[derive(Clone, Copy)]
enum FieldLayout {
    Inline,
    Stacked,
}

fn panel(id: &'static str, title: impl Into<SharedString>, cx: &App) -> gpui_kit::Stateful<Div> {
    crate::replay::layout::panel(id, title, None, cx)
}

fn fields(items: impl IntoIterator<Item = Div>) -> Div {
    div().flex().flex_col().children(items)
}

fn field(
    key: impl Into<SharedString>,
    value: impl IntoElement,
    layout: FieldLayout,
    cx: &App,
) -> Div {
    let stacked = matches!(layout, FieldLayout::Stacked);
    let key = key.into();
    let row_selector = key.clone();
    let selector = key.clone();
    let value_selector = key.clone();
    div()
        .debug_selector(move || format!("about-row-{row_selector}"))
        .min_w_0()
        .flex()
        .items_start()
        .gap(theme::space::SECTION_GAP)
        .when(stacked, |row| row.flex_col().gap(theme::space::LINE_GAP))
        .py(theme::space::SECTION_GAP)
        .border_t_1()
        .border_color(cx.theme().border)
        .child(
            div()
                .debug_selector(move || format!("about-field-{selector}"))
                .flex_none()
                .when(!stacked, |label| label.w(theme::size::FIELD_LABEL_WIDTH))
                .text_role(TextRole::Body)
                .text_color(cx.theme().muted_foreground)
                .child(key),
        )
        .child(
            div()
                .debug_selector(move || format!("about-value-{value_selector}"))
                .when(!stacked, Styled::flex_1)
                .when(stacked, Styled::w_full)
                .min_w_0()
                .child(value),
        )
}
