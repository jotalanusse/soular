use gpui_kit::component::{
    ActiveTheme as _,
    button::{Button, ButtonVariants as _},
    label::Label,
};
use gpui_kit::{
    App, ClipboardItem, ElementId, InteractiveElement as _, ParentElement as _, Styled, div,
};
use soular_analysis::MatchId;

use crate::theme::text::{TextRole, TextStyled as _};

#[derive(Clone, Copy)]
pub(super) enum Identifier {
    Match,
    Steam,
    FriendCode,
}

impl Identifier {
    pub(super) const fn label(self) -> &'static str {
        match self {
            Self::Match => "Match ID",
            Self::Steam => "Steam ID",
            Self::FriendCode => "Friend code",
        }
    }
}

pub(super) fn button(
    id: impl Into<ElementId>,
    kind: Identifier,
    value: String,
    cx: &App,
) -> Button {
    let role = TextRole::Figure;
    let label = Label::new(value.clone()).text_color(cx.theme().foreground);
    let text = div()
        .flex()
        .items_center()
        .size_full()
        .text_role(role)
        .hover(Styled::underline)
        .child(label);
    copy_button(id, kind, value)
        .w_full()
        .h(role.line_height())
        .child(text)
}

pub(super) fn match_id(key: &'static str, id: MatchId, cx: &App) -> Button {
    button((key, id.0), Identifier::Match, id.0.to_string(), cx)
        .debug_selector(move || format!("{key}-{}", id.0))
}

pub(super) fn match_title(id: impl Into<ElementId>, match_id: u64, cx: &App) -> Button {
    copy_button(id, Identifier::Match, match_id.to_string())
        .child(Label::new(format!("Match {match_id}")).text_color(cx.theme().foreground))
}

fn copy_button(id: impl Into<ElementId>, kind: Identifier, value: String) -> Button {
    let label = kind.label();
    let hint = format!("Copy {label}");
    Button::new(id)
        .text()
        .accessibility_label(hint.clone())
        .tooltip(hint)
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            cx.write_to_clipboard(ClipboardItem::new_string(value.clone()));
            crate::toast::success(format!("{label} copied"), window, cx);
        })
}
