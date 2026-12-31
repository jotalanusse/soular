use gpui_kit::assets::IconName;
use gpui_kit::base::actions::Cancel;
use gpui_kit::component::{ActiveTheme as _, button::ButtonVariants as _, dialog::DialogTitle};
use gpui_kit::{
    ClipboardItem, Context, Div, FocusHandle, InteractiveElement as _, KeyBinding,
    ParentElement as _, ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _,
    Window, div,
};

use super::AboutPage;
use crate::theme;

const KEY_CONTEXT: &str = "ReportDialog";
const PREVIEW_HEIGHT_FRACTION: f32 = 0.48;

pub(super) struct ReportDialog {
    text: SharedString,
    scroll: ScrollHandle,
}

impl ReportDialog {
    pub(super) fn new(text: String) -> Self {
        Self {
            text: text.into(),
            scroll: ScrollHandle::new(),
        }
    }

    pub(super) fn render(
        &self,
        close_focus: &FocusHandle,
        window: &Window,
        cx: &Context<AboutPage>,
    ) -> Div {
        let text = self.text.clone();
        let copy = theme::button("copy-report", theme::ButtonRole::Ordinary)
            .debug_selector(|| "copy-report".into())
            .primary()
            .label("Copy to clipboard")
            .on_click(cx.listener(move |view, _, window, cx| {
                tracing::debug!(
                    event = "report.copy_requested",
                    "debug report copy requested"
                );
                cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
                view.dismiss_dialog(window, cx);
                crate::toast::success("Debug report copied to clipboard", window, cx);
            }));
        let close = theme::icon_button(
            "about-dialog-close",
            IconName::Close,
            theme::ButtonRole::Compact,
            cx,
        )
        .debug_selector(|| "about-dialog-close".into())
        .accessibility_label("Close report")
        .track_focus(close_focus)
        .on_click(cx.listener(|view, _, window, cx| view.dismiss_dialog(window, cx)));
        let backdrop = div()
            .id("about-dialog-backdrop")
            .debug_selector(|| "about-dialog-backdrop".into())
            .absolute()
            .inset_0()
            .occlude()
            .bg(cx.theme().overlay)
            .on_click(cx.listener(|view, _, window, cx| view.dismiss_dialog(window, cx)));
        let surface = theme::card(cx)
            .id("about-dialog")
            .debug_selector(|| "about-dialog".into())
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(|view, _: &Cancel, window, cx| view.dismiss_dialog(window, cx)))
            .occlude()
            .w(theme::size::DIALOG_WIDTH)
            .max_w_full()
            .max_h_full()
            .flex()
            .flex_col()
            .gap(theme::space::SECTION_GAP)
            .bg(cx.theme().background)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(DialogTitle::new().child("Debug report"))
                    .child(close),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(theme::space::CARD_INSET)
                    .child(self.preview(window, cx))
                    .child(div().flex().justify_end().child(copy)),
            );
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .p(theme::space::PAGE_INSET)
            .child(backdrop)
            .child(surface)
    }

    fn preview(&self, window: &Window, cx: &Context<AboutPage>) -> Div {
        let text = self.text.clone();
        div()
            .h(window.viewport_size().height * PREVIEW_HEIGHT_FRACTION)
            .border_1()
            .border_color(cx.theme().border)
            .rounded(cx.theme().radius)
            .bg(cx.theme().group_box)
            .child(crate::scroll::page(
                "report-preview",
                &self.scroll,
                cx,
                move |_, _, _, cx| {
                    div()
                        .p(theme::space::CARD_INSET)
                        .font_family(cx.theme().mono_font_family.clone())
                        .child(div().id("document-text").child(text.clone()))
                },
            ))
    }
}

pub(crate) fn key_bindings() -> [KeyBinding; 1] {
    [KeyBinding::new("escape", Cancel, Some(KEY_CONTEXT))]
}
