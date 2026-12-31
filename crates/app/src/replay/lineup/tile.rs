use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, StyledExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, Div, ElementId, Img, InteractiveElement as _, Pixels, Stateful,
    StatefulInteractiveElement as _, Styled as _, div,
};

use super::layout::{COLUMNS, span};
use crate::theme::space::ITEM_GAP;
use crate::theme::text::{TextRole, TextStyled as _};

#[derive(Clone, Copy)]
pub(super) struct TileStyle {
    pub(super) side: Pixels,
    pub(super) tone: crate::artwork::Tone,
}

pub(super) fn grid_width(tile: Pixels, cx: &App) -> Pixels {
    span(COLUMNS, tile, ITEM_GAP.to_pixels(cx.theme().font_size))
}

pub(super) fn grid(tile: Pixels, rows: u16, cx: &App) -> Div {
    div()
        .grid()
        .grid_cols(COLUMNS)
        .grid_rows(rows)
        .flex_none()
        .w(grid_width(tile, cx))
        .h(span(rows, tile, ITEM_GAP.to_pixels(cx.theme().font_size)))
        .gap(ITEM_GAP)
}

pub(super) fn frame(
    id: impl Into<ElementId>,
    name: Option<&'static str>,
    cx: &App,
) -> Stateful<Div> {
    div()
        .id(id)
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size_full()
        .rounded(cx.theme().radius)
        .overflow_hidden()
        .bg(cx.theme().group_box)
        .text_role(TextRole::Body)
        .font_semibold()
        .when_some(name, |tile, name| {
            tile.tooltip(move |window, cx| Tooltip::new(name).build(window, cx))
        })
}

pub(super) fn artwork(
    path: &'static str,
    side: Pixels,
    tone: crate::artwork::Tone,
    cx: &App,
) -> Img {
    crate::artwork::icon(path, side, tone).rounded(cx.theme().radius)
}
