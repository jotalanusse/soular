use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, WindowExt as _,
    button::ButtonVariants as _,
    checkbox::Checkbox,
    dialog::{Dialog, DialogEntrance},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, Context, Entity, InteractiveElement as _, ParentElement as _, Styled as _, Window, div,
};

use super::{Status, UpdatePanel};
use crate::configuration::Change;
use crate::storage;
use crate::theme::text::{TextRole, TextStyled as _};
use crate::theme::{self, ButtonRole, space};

impl UpdatePanel {
    pub(super) fn open_prompt(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.status.release().is_none() || window.has_active_dialog(cx) {
            return;
        }
        let owner = cx.entity();
        window.open_dialog(cx, move |dialog, _, cx| {
            owner.read(cx).prompt(dialog, &owner, cx)
        });
    }

    fn prompt(&self, dialog: Dialog, owner: &Entity<Self>, cx: &App) -> Dialog {
        let dialog = dialog
            .centered()
            .entrance(DialogEntrance::None)
            .close_button(false)
            .overlay_closable(false);
        let Some(update) = self.status.release() else {
            return dialog
                .keyboard(false)
                .title("Installing update")
                .child("Soular will restart when the update is ready.");
        };
        let can_save = storage::is_available(cx);
        let muted = storage::configuration(cx).updates.is_dialog_muted;
        let prompts = owner.clone();
        let skip = owner.clone();
        let install = owner.clone();
        let version = update.version.clone();
        let body = div()
            .flex()
            .flex_col()
            .gap(space::CARD_INSET)
            .text_role(TextRole::Body)
            .child(format!("You’re using Soular {}. Installing this update will restart the app.", env!("SOULAR_VERSION")))
            .when(matches!(self.status, Status::Failed(_)), |body| {
                body.child(div()
                    .debug_selector(|| "update-failed".into())
                    .text_color(cx.theme().danger)
                    .child("Couldn’t install the update. Check your connection and app permissions, then try again."))
            })
            .child(
                Checkbox::new("mute-update-dialog")
                    .debug_selector(|| "mute-update-dialog".into())
                    .tab_stop(false)
                    .disabled(!can_save)
                    .checked(muted)
                    .label("Don’t show again. Use a notification instead.")
                    .on_change(move |checked, _, cx| {
                        let mut preferences = storage::configuration(cx).updates;
                        preferences.is_dialog_muted = *checked;
                        storage::update(cx, &Change::UpdatePrompts(preferences));
                        prompts.update(cx, |_, cx| cx.notify());
                    }),
            );
        let footer = div()
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_end()
            .gap(space::SECTION_GAP)
            .child(
                theme::button("skip-update", ButtonRole::Ordinary)
                    .debug_selector(|| "skip-update".into())
                    .when(!can_save, theme::disabled_button)
                    .label("Skip this version")
                    .on_click(move |_, window, cx| {
                        let mut preferences = storage::configuration(cx).updates;
                        preferences.skipped_version = Some(version.clone());
                        storage::update(cx, &Change::UpdatePrompts(preferences));
                        skip.update(cx, |_, cx| cx.notify());
                        window.close_dialog(cx);
                    }),
            )
            .child(
                theme::button("update-later", ButtonRole::Ordinary)
                    .debug_selector(|| "update-later".into())
                    .outline()
                    .label("Later")
                    .on_click(|_, window, cx| window.close_dialog(cx)),
            )
            .child(
                theme::button("install-update", ButtonRole::Ordinary)
                    .debug_selector(|| "install-update".into())
                    .primary()
                    .label("Install and restart")
                    .on_click(move |_, window, cx| {
                        install.update(cx, |view, cx| view.install_update(window, cx));
                    }),
            );
        dialog
            .title(format!("Soular {} is available", update.version))
            .child(body)
            .footer(footer)
    }
}
