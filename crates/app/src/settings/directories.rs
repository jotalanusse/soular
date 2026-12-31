mod list;
#[cfg(test)]
mod tests;

use gpui_kit::component::{ActiveTheme as _, Disableable as _, switch::Switch};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Context, InteractiveElement as _, IntoElement, ParentElement as _, PathPromptOptions, Render,
    Styled as _, Subscription, Task, Window, div,
};

use self::list::DirectoryList;
use super::{Preference, note, row};
use crate::configuration::Change;
use crate::replay::layout::panel;
use crate::storage::{
    self,
    watched::{self, Discovery, State},
};
use crate::theme::{self, ButtonRole};

pub(crate) struct WatchedDirectories {
    list: DirectoryList,
    directory_picker: Option<Task<()>>,
    has_picker_error: bool,
    _directories: Subscription,
    _status: Subscription,
}

impl WatchedDirectories {
    pub(crate) fn new(cx: &mut Context<Self>) -> Self {
        Self {
            list: DirectoryList::default(),
            directory_picker: None,
            has_picker_error: false,
            _directories: cx.observe_global::<State>(|_, cx| cx.notify()),
            _status: cx.observe_global::<storage::Status>(|_, cx| cx.notify()),
        }
    }

    fn is_locked(&self, state: &State, cx: &gpui_kit::App) -> bool {
        !storage::is_available(cx) || state.is_busy || self.directory_picker.is_some()
    }

    fn actions(&self, state: &State, cx: &Context<Self>) -> impl IntoElement + use<> {
        let is_locked = self.is_locked(state, cx);
        theme::page_controls()
            .debug_selector(|| "directory-actions".into())
            .mt_auto()
            .child(
                theme::button("add-directory", ButtonRole::Ordinary)
                    .debug_selector(|| "add-directory".into())
                    .outline()
                    .label("Add directory")
                    .when(is_locked, theme::disabled_button)
                    .on_click(cx.listener(|view, _, _, cx| view.choose_directory(cx))),
            )
            .child(
                theme::button("scan-now", ButtonRole::Ordinary)
                    .debug_selector(|| "scan-now".into())
                    .outline()
                    .label("Scan now")
                    .tooltip(
                        "Check for new replays and available backfills. Paused work stays paused.",
                    )
                    .when(is_locked, theme::disabled_button)
                    .on_click(cx.listener(|_, _, _, cx| watched::scan_now(cx))),
            )
    }

    fn choose_directory(&mut self, cx: &mut Context<Self>) {
        if self.directory_picker.is_some() {
            return;
        }
        let selection = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Add directory".into()),
        });
        self.has_picker_error = false;
        self.directory_picker = Some(cx.spawn(async move |view, cx| {
            let selection = selection.await;
            let _ = view.update(cx, move |view, cx| {
                view.directory_picker = None;
                if let Ok(Ok(paths)) = selection {
                    if let Some(path) = paths.and_then(|paths| paths.into_iter().next()) {
                        watched::add(cx, path);
                    }
                } else {
                    tracing::warn!(event = "picker.failed", "could not open directory chooser");
                    view.has_picker_error = true;
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
}

impl Render for WatchedDirectories {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let config = storage::configuration(cx);
        let defaults = State::default();
        let state = cx.try_global::<State>().unwrap_or(&defaults);
        let processing = Preference {
            is_checked: config.should_process_directories,
            change: Change::ProcessDirectories,
        };
        let discovery = Switch::new("find-replays")
            .checked(state.discovery.is_enabled())
            .disabled(self.is_locked(state, cx) || state.discovery == Discovery::Checking)
            .on_change(cx.listener(|_, _: &bool, _, cx| {
                watched::toggle_discovery(cx);
            }));
        panel("watched-directories", "Watched directories", None, cx)
            .min_w_0()
            .child(note("Soular checks each listed directory for replays. Add subdirectories separately.", cx))
            .child(row(
                "find-replays",
                "Find Deadlock replays automatically",
                "Find Deadlock’s replay directories through Steam. Turning this off removes automatic entries and keeps directories you added.",
                discovery,
            ))
            .child(processing.control(
                "process-directories",
                "Process directories",
                "Import new replays into match history. Pausing imports keeps the directory list and saved matches.",
                cx,
            ))
            .children(self.directory_list(state, window, cx))
            .children(state.edit_error.map(|message| {
                div().debug_selector(|| "directory-edit-error".into())
                    .child(note(message, cx).text_color(cx.theme().danger))
            }))
            .children(self.has_picker_error.then(|| {
                note("Could not open the directory chooser. Try adding the directory again.", cx)
                    .text_color(cx.theme().danger)
            }))
            .child(self.actions(state, cx))
    }
}
