use gpui_kit::component::{label::Label, tooltip::Tooltip};
use gpui_kit::{
    App, Div, ElementId, InteractiveElement as _, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div,
};

use crate::table;
use crate::theme::text::{TextRole, TextStyled as _};

pub(super) fn directory_row(id: impl Into<ElementId>, path: SharedString, cx: &App) -> Div {
    table::row(cx).child(
        div()
            .id(id)
            .min_w_0()
            .flex_1()
            .truncate()
            .child(
                Label::new(path.clone())
                    .id("directory-name")
                    .text_role(TextRole::Body)
                    .truncate(),
            )
            .tooltip(move |window, cx| Tooltip::new(path.clone()).build(window, cx)),
    )
}
