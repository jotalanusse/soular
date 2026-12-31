#[cfg(test)]
mod tests;

use gpui_kit::base::{ElementExt as _, InteractiveElementExt as _, ScrollBounce};
use gpui_kit::component::scroll::{ScrollableElement as _, Scrollbar, ScrollbarHandle};
use gpui_kit::{
    App, Context, Div, Entity, InteractiveElement as _, IntoElement, ParentElement as _, Pixels,
    ScrollHandle, Size, StatefulInteractiveElement as _, Styled, Window, canvas, div, px,
};

pub(crate) fn page<V: 'static>(
    id: &'static str,
    scroll: &ScrollHandle,
    cx: &Context<V>,
    body: impl Fn(&mut V, Pixels, &mut Window, &mut Context<V>) -> Div + 'static,
) -> Div {
    let scroll = scroll.clone();
    div().size_full().min_h_0().child(measured(
        scroll.clone(),
        cx.entity(),
        move |view, viewport, gutter, window, cx| {
            let width = (viewport.width - gutter).max(Pixels::ZERO);
            let content = body(view, width, window, cx);
            scroll_area_with_gutter(id, &scroll, content, gutter)
        },
    ))
}

pub(crate) fn measured<V: 'static, E: IntoElement>(
    scroll: ScrollHandle,
    view: Entity<V>,
    render: impl Fn(&mut V, Size<Pixels>, Pixels, &mut Window, &mut Context<V>) -> E + 'static,
) -> impl IntoElement + Styled {
    measured_by(view, move |_, _| gutter(&scroll), render)
}

pub(crate) fn measured_by<V: 'static, E: IntoElement, M: Copy + PartialEq>(
    view: Entity<V>,
    measure: impl Fn(&Entity<V>, &App) -> M + 'static,
    render: impl Fn(&mut V, Size<Pixels>, M, &mut Window, &mut Context<V>) -> E + 'static,
) -> impl IntoElement + Styled {
    canvas(
        move |bounds, window, app| {
            let prepaint = |value: M, window: &mut Window, app: &mut App| {
                let mut content = view.update(app, |view, cx| {
                    render(view, bounds.size, value, window, cx).into_any_element()
                });
                content.prepaint_as_root(bounds.origin, bounds.size.into(), window, app);
                content
            };
            let previous = measure(&view, app);
            window
                .transact(|window| {
                    let content = prepaint(previous, window, app);
                    let current = measure(&view, app);
                    if previous == current {
                        Ok(content)
                    } else {
                        Err(current)
                    }
                })
                .unwrap_or_else(|current| prepaint(current, window, app))
        },
        |_, mut content, window, app| content.paint(window, app),
    )
    .size_full()
    .min_w_0()
    .min_h_0()
}

pub(crate) fn scroll_area_with_gutter(
    id: &'static str,
    scroll: &ScrollHandle,
    content: Div,
    gutter: Pixels,
) -> Div {
    scroll_container(id, scroll, content)
        .relative()
        .pr(gutter)
        .vertical_scrollbar(scroll)
}

pub(crate) fn overflows(scroll: &impl ScrollbarHandle) -> bool {
    scroll.content_size().height > scroll.viewport_bounds().size.height
}

pub(crate) fn gutter(scroll: &impl ScrollbarHandle) -> Pixels {
    if overflows(scroll) {
        Scrollbar::width()
    } else {
        px(0.)
    }
}

pub(crate) fn with_gutter<H: ScrollbarHandle + Clone>(container: Div, scroll: &H) -> Div {
    let width = gutter(scroll);
    let scroll = scroll.clone();
    container
        .relative()
        .pr(width)
        .on_prepaint(move |_, window, app| {
            if gutter(&scroll) != width {
                let view = window.current_view();
                app.defer(move |app| app.notify(view));
            }
        })
}

fn scroll_container(id: &'static str, scroll: &ScrollHandle, content: Div) -> Div {
    let area = div()
        .id(id)
        .debug_selector(move || id.to_owned())
        .size_full()
        .flex()
        .flex_col()
        .overflow_y_scroll()
        .track_scroll(scroll)
        .lock_scroll_axis()
        .child(content.w_full().min_h_full().flex_none());
    div()
        .size_full()
        .min_h_0()
        .child(ScrollBounce::new(id, scroll, area))
}
