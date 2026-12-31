use gpui_kit::component::{ActiveTheme as _, label::Label};
use gpui_kit::{
    App, Div, Hsla, InteractiveElement as _, ParentElement as _, Stateful, Styled as _, div,
};
use soular_game_data::ReplayMapArtwork;

use super::lanes::Lane;
use crate::theme::text::{TextRole, TextStyled as _};

pub(super) struct LaneHeading {
    pub(super) name: &'static str,
    color: Option<Hsla>,
}

impl LaneHeading {
    pub(super) fn new(lane: Lane, artwork: Option<&ReplayMapArtwork>) -> Self {
        Self {
            name: lane.name(),
            color: lane.color(artwork),
        }
    }

    pub(super) fn render(&self, app: &App) -> Stateful<Div> {
        let name = self.name;
        div()
            .id(name)
            .w_full()
            .flex_none()
            .flex()
            .flex_col()
            .items_center()
            .gap(crate::theme::space::ITEM_GAP)
            .child(
                div()
                    .debug_selector(move || format!("lane-name-{name}"))
                    .child(Label::new(name).text_role(TextRole::Group)),
            )
            .child(
                div()
                    .debug_selector(move || format!("lane-rule-{name}"))
                    .w_full()
                    .h(crate::theme::border::LANE_RULE)
                    .bg(self.color.unwrap_or(app.theme().muted_foreground)),
            )
    }
}
