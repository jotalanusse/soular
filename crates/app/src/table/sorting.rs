use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, button::ButtonVariants as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Context, Div, InteractiveElement as _, ParentElement as _, SharedString, Styled as _, div,
};

use super::{Column, Sort};
use crate::theme::{self, ButtonRole, size, text::TextRole};

impl<C: Copy + Eq + 'static> Column<C> {
    pub(super) fn sort_button<V: 'static>(
        &self,
        id: &'static str,
        sort: Sort<C>,
        change: impl Fn(&mut V, Sort<C>, &mut Context<V>) + 'static,
        cx: &Context<V>,
    ) -> Div {
        let key = self.key;
        let active = sort.column == self.initial.column;
        let next = sort.next(self.initial);
        let arrow = if sort.is_descending {
            IconName::ArrowDown
        } else {
            IconName::ArrowUp
        };
        let contents = div()
            .flex()
            .size_full()
            .items_center()
            .pl(self.heading_inset)
            .hover(gpui_kit::Styled::underline)
            .child(super::heading(self.title).id(key))
            .when(active, |contents| {
                contents.child(
                    div()
                        .debug_selector(move || format!("{id}-sort-arrow-{key}"))
                        .flex_none()
                        .size(TextRole::Note.size())
                        .child(Icon::new(arrow).size(TextRole::Note.size())),
                )
            });
        self.cell().child(
            theme::button(
                SharedString::from(format!("{id}-sort-{key}")),
                ButtonRole::Compact,
            )
            .debug_selector(move || format!("{id}-sort-{key}"))
            .text()
            .accessibility_label(format!("Sort by {}", self.label))
            .when(self.title != self.label, |button| {
                button.tooltip(self.label)
            })
            .w_full()
            .h(size::COMPACT_CONTROL)
            .child(contents)
            .on_click(cx.listener(move |view, _, _, cx| change(view, next, cx))),
        )
    }
}
