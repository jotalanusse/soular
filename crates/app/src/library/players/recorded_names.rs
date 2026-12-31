use gpui_kit::assets::IconName;
use gpui_kit::component::{label::Label, popover::Popover};
use gpui_kit::{
    App, InteractiveElement as _, ParentElement as _, StatefulInteractiveElement as _, Styled as _,
};

use super::column;
use crate::theme::{
    self, ButtonRole, size, space,
    text::{TextRole, TextStyled as _},
};

pub(super) fn recorded_names(id: &'static str, aliases: &[String], cx: &App) -> Popover {
    let aliases = aliases.to_vec();
    let title = "Recorded names";
    Popover::new(id)
        .trigger(
            theme::icon_button(id, IconName::ChevronDown, ButtonRole::Compact, cx)
                .debug_selector(move || format!("{id}-trigger"))
                .accessibility_label(title)
                .tooltip(title),
        )
        .content(move |_, _, _| {
            column()
                .debug_selector(move || format!("{id}-list"))
                .w(size::PICKER_MENU_WIDTH)
                .child(Label::new(title).text_role(TextRole::Group))
                .child(
                    column()
                        .gap(space::ITEM_GAP)
                        .max_h(size::PICKER_MENU_MAX_HEIGHT)
                        .id("name-history")
                        .overflow_y_scroll()
                        .children(
                            aliases
                                .iter()
                                .map(|name| Label::new(name.clone()).truncate()),
                        ),
                )
        })
}
