use gpui_kit::assets::IconName;
use gpui_kit::base::{Toast, ToastMotion};
use gpui_kit::component::{ActiveTheme as _, Icon, label::Label};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Animation, AnimationExt as _, Context, InteractiveElement as _, IntoElement,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, div, ease_out_quint,
};

use super::{Entry, Kind, Stack};
use crate::theme::{
    self, ButtonRole, size, space,
    text::{TextRole, TextStyled as _},
};

impl Entry {
    pub(super) fn card(&self, cx: &Context<Stack>) -> impl IntoElement + use<> {
        let id = self.id;
        let theme = cx.theme();
        let (selector, icon, color) = match self.kind {
            Kind::Info => ("toast-info", IconName::Info, theme.info),
            Kind::Success => ("toast-success", IconName::CircleCheck, theme.success),
            Kind::Warning => ("toast-warning", IconName::TriangleAlert, theme.warning),
            Kind::Error => ("toast-error", IconName::CircleX, theme.danger),
        };
        let dismiss = || {
            cx.listener(move |stack, _, _, cx| {
                cx.stop_propagation();
                stack.remove(id, cx);
            })
        };
        Toast::new(("toast", id))
            .debug_selector(move || selector.into())
            .relative()
            .cursor_pointer()
            .w_full()
            .flex()
            .items_center()
            .gap(space::SECTION_GAP)
            .pl(space::CARD_INSET)
            .pr(space::SECTION_GAP)
            .py(space::SECTION_GAP)
            .rounded(theme.radius_lg)
            .border_1()
            .border_color(theme.border)
            .bg(theme.tokens.popover)
            .shadow_md()
            .child(Icon::new(icon).text_color(color))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_role(TextRole::Body)
                    .child(Label::new(self.message.clone())),
            )
            .when_some(self.action.as_ref(), |card, action| {
                card.child(
                    theme::button(("toast-action", id), ButtonRole::Compact)
                        .debug_selector(|| "toast-action".into())
                        .outline()
                        .label(action.label)
                        .on_click(cx.listener(move |stack, _, window, cx| {
                            cx.stop_propagation();
                            if let Some(action) = stack.remove(id, cx) {
                                (action.run)(window, cx);
                            }
                        })),
                )
            })
            .child(
                theme::icon_button(("dismiss-toast", id), IconName::X, ButtonRole::Ordinary, cx)
                    .debug_selector(move || format!("dismiss-{selector}"))
                    .accessibility_label("Dismiss notification")
                    .on_click(dismiss()),
            )
            .on_click(dismiss())
            .with_animation(
                ("toast-entry", id),
                Animation::new(ToastMotion::default().duration).with_easing(ease_out_quint()),
                |card, progress| card.top(size::CONTROL * (1. - progress)).opacity(progress),
            )
    }
}
