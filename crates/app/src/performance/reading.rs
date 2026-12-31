use gpui_kit::{Div, ParentElement as _, Styled as _, div};

use crate::theme::text::{TextRole, TextStyled as _};

pub(super) fn reading(value: String) -> Div {
    div()
        .text_role(TextRole::Panel)
        .whitespace_nowrap()
        .child(value)
}
