use gpui_kit::component::{ActiveTheme as _, label::Label};
use gpui_kit::{
    App, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce,
    Styled as _, Window, div,
};

use crate::format::MISSING;
use crate::library::records::PlayerOutcome;
use crate::theme::{
    self, border, opacity, size,
    text::{TextRole, TextStyled as _},
};

#[derive(IntoElement)]
pub(crate) struct OutcomeBadge {
    outcome: PlayerOutcome,
}

impl OutcomeBadge {
    pub(crate) fn new(outcome: PlayerOutcome) -> Self {
        Self { outcome }
    }
}

impl RenderOnce for OutcomeBadge {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let (label, color) = match self.outcome {
            PlayerOutcome::Win => ("Win", theme::color::healthy()),
            PlayerOutcome::Loss => ("Loss", theme::color::critical()),
            PlayerOutcome::Unknown => (MISSING, cx.theme().muted_foreground),
        };
        let dimensions = size::OUTCOME_BADGE;
        div()
            .debug_selector(|| "outcome".into())
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .w(dimensions.width)
            .h(dimensions.height)
            .rounded(border::SMALL_RADIUS)
            .bg(color.alpha(opacity::MARKER_FILL))
            .child(
                Label::new(label)
                    .text_role(TextRole::Body)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(color)
                    .line_height(dimensions.height),
            )
    }
}
