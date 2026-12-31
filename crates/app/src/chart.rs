use gpui_kit::component::{ActiveTheme as _, StyledExt as _};
use gpui_kit::{
    App, AvailableSpace, Bounds, Div, InteractiveElement as _, IntoElement, ParentElement as _,
    PathBuilder, Pixels, Point, Styled as _, Window, canvas, div, fill, point, size,
};

use crate::theme::border::{CHART_DASH_GAP, CHART_DASH_HEIGHT, HAIRLINE};
use crate::theme::space::{CHIP_VERTICAL_INSET, ITEM_GAP, SECTION_GAP};
use crate::theme::text::{TextRole, TextStyled as _};

pub(crate) fn padded_limit(peak: u64) -> u64 {
    let padded = peak.saturating_add(peak.div_ceil(10)).max(2);
    let half_decade = (10_u64.pow(padded.ilog10()) / 2).max(1);
    padded
        .checked_next_multiple_of(half_decade)
        .unwrap_or(u64::MAX)
}

pub(crate) fn paint_grid(bounds: Bounds<Pixels>, zero: Pixels, window: &mut Window, cx: &App) {
    let line = |y| Bounds::new(point(bounds.left(), y), size(bounds.size.width, HAIRLINE));
    for y in [bounds.top(), bounds.center().y, bounds.bottom()] {
        if (y - zero).abs() >= HAIRLINE {
            window.paint_quad(fill(line(y), cx.theme().border));
        }
    }
    if bounds.top() <= zero && zero <= bounds.bottom() {
        window.paint_quad(fill(line(zero), cx.theme().input));
    }
}

pub(crate) fn paint_cursor(bounds: Bounds<Pixels>, x: Pixels, window: &mut Window, cx: &App) {
    let width = window
        .pixel_snap(HAIRLINE)
        .max(HAIRLINE / window.scale_factor());
    let left = window.pixel_snap(x - width / 2.);
    let line = Bounds::new(point(left, bounds.top()), size(width, bounds.size.height));
    window.paint_quad(fill(line, cx.theme().slider_bar));
}

pub(crate) fn dotted_columns(
    starts: impl IntoIterator<Item = Point<Pixels>>,
    bottom: Pixels,
    window: &Window,
) -> Option<gpui_kit::Path> {
    let device_pixel = HAIRLINE / window.scale_factor();
    let width = window.pixel_snap(HAIRLINE).max(device_pixel);
    let dash_height = window.pixel_snap(CHART_DASH_HEIGHT).max(device_pixel);
    let pitch = dash_height + window.pixel_snap(CHART_DASH_GAP);
    let mut lines = PathBuilder::stroke(width);
    let bottom = window.pixel_snap(bottom);
    for start in starts {
        let top = window.pixel_snap(start.y);
        let x = window.pixel_snap(start.x - width / 2.) + width / 2.;
        let mut y = bottom;
        while y > top {
            lines.move_to(point(x, y));
            lines.line_to(point(x, (y - dash_height).max(top)));
            y -= pitch;
        }
    }
    lines.build().ok()
}

pub(crate) fn value_chip(value: String, icon: Option<Div>, cx: &App) -> Div {
    div()
        .flex()
        .items_center()
        .gap(ITEM_GAP)
        .px(ITEM_GAP)
        .py(CHIP_VERTICAL_INSET)
        .rounded(cx.theme().radius)
        .border_1()
        .border_color(cx.theme().border)
        .bg(cx.theme().popover)
        .text_color(cx.theme().foreground)
        .text_role(TextRole::Figure)
        .font_semibold()
        .whitespace_nowrap()
        .children(icon)
        .child(value)
}

pub(crate) fn readout_layer(
    id: &'static str,
    chips: Vec<Div>,
    anchor: impl FnOnce(Bounds<Pixels>) -> Point<Pixels> + 'static,
) -> impl IntoElement {
    canvas(
        move |bounds, window, cx| {
            let mut stack = div()
                .debug_selector(move || format!("{id}-readout"))
                .flex()
                .flex_col()
                .items_start()
                .gap(ITEM_GAP)
                .max_w(bounds.size.width)
                .overflow_hidden()
                .children(chips)
                .into_any_element();
            let measured = stack.layout_as_root(
                size(AvailableSpace::MaxContent, AvailableSpace::MaxContent),
                window,
                cx,
            );
            let anchor = anchor(bounds);
            let gap = SECTION_GAP.to_pixels(window.rem_size());
            let right = anchor.x + gap;
            let left = if right + measured.width <= bounds.right() {
                right
            } else {
                anchor.x - gap - measured.width
            };
            let x = left.clamp(
                bounds.left(),
                (bounds.right() - measured.width).max(bounds.left()),
            );
            let y = (anchor.y - measured.height / 2.).clamp(
                bounds.top(),
                (bounds.bottom() - measured.height).max(bounds.top()),
            );
            stack.prepaint_at(point(x, y), window, cx);
            stack
        },
        |_, mut stack, window, cx| stack.paint(window, cx),
    )
    .absolute()
    .inset_0()
    .size_full()
}
