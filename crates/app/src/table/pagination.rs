#[cfg(test)]
mod tests;

use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    label::Label,
};
use gpui_kit::{
    Context, Div, InteractiveElement as _, ParentElement as _, SharedString, Styled as _,
};

use super::Page;
use crate::theme::{
    self, ButtonRole, size, space,
    text::{TextRole, TextStyled as _},
};

const MIN_PAGE_DIGITS: usize = 3;

pub(crate) fn pagination<V: 'static, T>(
    id: &'static str,
    page: usize,
    entries: &Page<T>,
    update: impl Fn(&mut V, usize, &mut Context<V>) + 'static,
    cx: &Context<V>,
) -> Div {
    let page_count = entries.page_count;
    let last = page_count.saturating_sub(1);
    let update = Rc::new(update);
    let control = |button: Button, label: &'static str, target: Option<usize>| {
        let button = button.accessibility_label(label);
        let Some(target) = target else {
            return theme::disabled_button(button);
        };
        let update = update.clone();
        button
            .tooltip(label)
            .on_click(cx.listener(move |view, _, _, cx| {
                update(view, target, cx);
                cx.notify();
            }))
    };
    let arrow = |key: &'static str, icon| {
        theme::icon_button(
            SharedString::from(format!("{id}-{key}")),
            icon,
            ButtonRole::Compact,
            cx,
        )
        .debug_selector(move || format!("{id}-{key}"))
    };
    let previous = (page > 0 && page_count > 0).then(|| (page - 1).min(last));
    let next = (page < last).then(|| page + 1);
    let (label, jump) = match (page_count, page) {
        (0 | 1, _) => ("Page count", None),
        (_, 0) => ("Last page", Some(last)),
        _ => ("First page", Some(0)),
    };
    let current = page.saturating_add(1).min(page_count);
    theme::page_controls()
        .debug_selector(move || format!("{id}-pagination"))
        .gap(space::ITEM_GAP)
        .child(control(
            arrow("prev", IconName::ChevronLeft),
            "Previous page",
            previous,
        ))
        .child(control(page_counter(id, current, page_count), label, jump))
        .child(control(
            arrow("next", IconName::ChevronRight),
            "Next page",
            next,
        ))
}

fn page_counter(id: &'static str, current: usize, page_count: usize) -> Button {
    let total = page_count.to_string();
    let digits = total.len().max(MIN_PAGE_DIGITS);
    let number = size::PAGE_DIGIT_WIDTH * theme::layout_count(digits);
    let separator = TextRole::Figure.size();
    theme::button(
        SharedString::from(format!("{id}-page-count")),
        ButtonRole::Compact,
    )
    .debug_selector(move || format!("{id}-page-count"))
    .ghost()
    .p_0()
    .flex_none()
    .w(number * 2. + separator + space::ITEM_GAP * 2.)
    .h(size::COMPACT_CONTROL)
    .child(Label::new(format!("{current} / {total}")).text_role(TextRole::Figure))
}
