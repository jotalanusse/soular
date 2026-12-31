use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Context, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _, div,
};

use super::{SettingsPage, directory::directory_row, note};
use crate::replay::layout::panel;
use crate::{storage, table, theme};

impl SettingsPage {
    pub(super) fn local_data(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let export = theme::button("backup", theme::ButtonRole::Ordinary)
            .debug_selector(|| "export-backup".into())
            .outline()
            .label("Export backup")
            .tooltip("The database and backups are unencrypted. Backups include paths and player data. Replay files stay on disk.")
            .when(!storage::is_available(cx), theme::disabled_button)
            .on_click(|_, _, cx| storage::export_backup(cx));
        panel("local-data", "Local data", None, cx)
            .min_w_0()
            .child(note("View your database location and export a backup of your saved matches and settings.", cx))
            .children(self.directory.as_ref().map(|path| {
                div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .child(table::header().child(table::heading("Directory")))
                    .child(
                        directory_row("local-directory", path.clone(), cx)
                            .debug_selector(|| "storage-location".into()),
                    )
            }))
            .child(theme::page_controls().mt_auto().child(export))
    }
}
