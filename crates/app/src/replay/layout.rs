use gpui_kit::component::{ActiveTheme as _, label::Label};
use gpui_kit::{
    App, Axis, Div, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    Stateful, Styled, div,
};

use super::model::health::HealthLevel;
use crate::format::{Count, OrMissing};
use crate::theme::border::HAIRLINE;
use crate::theme::color;
use crate::theme::text::{TextRole, TextStyled as _};

#[derive(Clone, Copy)]
pub(super) struct HealthColors {
    pub(super) healthy: Hsla,
    pub(super) low: Hsla,
    pub(super) critical: Hsla,
    pub(super) unknown: Hsla,
}

impl HealthColors {
    pub(super) fn new() -> Self {
        Self {
            healthy: color::healthy(),
            low: color::low_health(),
            critical: color::critical(),
            unknown: color::unknown_health(),
        }
    }

    pub(super) const fn tint(self, level: HealthLevel) -> Hsla {
        match level {
            HealthLevel::Healthy => self.healthy,
            HealthLevel::Low => self.low,
            HealthLevel::Critical => self.critical,
            HealthLevel::Unknown => self.unknown,
        }
    }
}

pub(super) fn team_divider(axis: Axis, cx: &App) -> Div {
    let divider = div().flex_none().bg(cx.theme().border);
    match axis {
        Axis::Vertical => divider.w(HAIRLINE),
        Axis::Horizontal => divider.h(HAIRLINE),
    }
}

pub(crate) fn panel(
    id: &'static str,
    title: impl Into<SharedString>,
    action: Option<Div>,
    cx: &App,
) -> Stateful<Div> {
    let title = title.into();
    let heading = div()
        .id("panel-title")
        .debug_selector(move || format!("{id}-title"))
        .min_h(crate::theme::size::CONTROL)
        .flex()
        .items_center()
        .child(Label::new(title).text_role(TextRole::Panel));
    crate::theme::card(cx)
        .id(id)
        .debug_selector(move || format!("{id}-card"))
        .flex()
        .flex_col()
        .gap(crate::theme::space::SECTION_GAP)
        .child(
            div()
                .debug_selector(move || format!("{id}-heading"))
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(crate::theme::space::SECTION_GAP)
                .child(heading)
                .children(action),
        )
}

#[track_caller]
pub(super) fn note_text(text: impl Into<SharedString>, cx: &App) -> Label {
    Label::new(text)
        .text_role(TextRole::Note)
        .text_color(cx.theme().muted_foreground)
}

#[track_caller]
pub(super) fn axis_text(text: impl Into<SharedString>, cx: &App) -> Label {
    Label::new(text)
        .text_role(TextRole::Figure)
        .text_color(cx.theme().muted_foreground)
}

pub(super) fn name_label(name: impl IntoElement) -> Div {
    div()
        .min_w_0()
        .truncate()
        .text_left()
        .text_role(TextRole::Figure)
        .child(name)
}

pub(super) fn player_row_insets<T: Styled>(row: T) -> T {
    row.px(crate::theme::space::SECTION_GAP)
        .py(crate::theme::space::ITEM_GAP)
}

pub(super) fn optional_count(value: Option<u64>) -> String {
    OrMissing(value.map(Count)).to_string()
}
