use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, StyledExt as _,
    button::Button,
    empty::{Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyMedia},
    label::Label,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Context, Div, ExternalPaths, InteractiveElement as _, ParentElement as _, Stateful,
    Styled as _, div,
};

use crate::replay::ReplayView;
use crate::theme::size;
use crate::theme::text::{TextRole, TextStyled as _};

use super::failure::{failure, warning};
use super::game_logo;

pub(in crate::replay) fn library(view: &ReplayView, cx: &Context<ReplayView>) -> Div {
    div().flex().flex_col().flex_1().child(empty(view, cx))
}

fn empty(view: &ReplayView, cx: &Context<ReplayView>) -> Div {
    let header = EmptyHeader::new()
        .media(EmptyMedia::new().child(game_logo(size::LIBRARY_MARK, cx)))
        .description(
            EmptyDescription::new()
                .child("Follow players, inspect events, and compare both teams in a local replay."),
        );
    div()
        .flex_1()
        .flex()
        .items_center()
        .justify_center()
        .min_h(size::LIBRARY_MIN_HEIGHT)
        .child(
            Empty::new().p_0().header(header).content(
                EmptyContent::new()
                    .gap(crate::theme::space::SECTION_GAP)
                    .child(drop_zone(view, cx))
                    .children(
                        view.selection_error
                            .map(|error| warning("replay-selection-error", error.message())),
                    )
                    .children(
                        view.failure
                            .as_ref()
                            .map(|failed| failure(&failed.reason, cx)),
                    ),
            ),
        )
}

fn open_button(view: &ReplayView, cx: &Context<ReplayView>) -> Button {
    crate::theme::button("choose-replay", crate::theme::ButtonRole::Primary)
        .debug_selector(|| "choose-replay".into())
        .label("Open replay")
        .when(view.is_choosing_replay(), crate::theme::disabled_button)
        .on_click(cx.listener(|view, _, _, cx| view.choose_replay(cx)))
}

fn drop_zone(view: &ReplayView, cx: &Context<ReplayView>) -> Stateful<Div> {
    let theme = cx.theme();
    crate::theme::card(cx)
        .id("replay-drop-zone")
        .debug_selector(|| "replay-drop-zone".to_owned())
        .min_h(size::DROP_TARGET_HEIGHT)
        .justify_center()
        .w_full()
        .flex()
        .flex_col()
        .items_center()
        .gap(crate::theme::space::SECTION_GAP)
        .border_dashed()
        .border_color(theme.input)
        .drag_over::<ExternalPaths>(|style, paths, _, cx| {
            let theme = cx.theme();
            let border = if paths.paths().len() == 1 {
                theme.ring
            } else {
                theme.danger
            };
            style.bg(theme.accent).border_color(border)
        })
        .on_drop(cx.listener(|view, paths: &ExternalPaths, _, cx| {
            view.drop_replay(paths, cx);
        }))
        .child(
            Label::new("Drop a .dem or .dem.zst file here")
                .text_role(TextRole::Body)
                .font_semibold(),
        )
        .child(open_button(view, cx).outline().icon(IconName::FolderOpen))
}
