use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, button::Button, menu::DropdownMenu as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Anchor, Context, Div, InteractiveElement as _, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div,
};

use crate::database::replays::Recording;
use crate::library::{Library, records::SavedMatch};
use crate::storage::replays::ReplayAction;
use crate::theme::{self, ButtonRole, space};

impl Library {
    pub(in crate::library) fn recording<'a>(
        &self,
        files: &'a [Recording],
        game: &SavedMatch,
    ) -> Option<&'a Recording> {
        files
            .iter()
            .find(|file| file.match_id == game.id && self.files.present.contains(&file.id))
    }

    pub(in crate::library) fn watch_match(&self, files: &[Recording], cx: &Context<Self>) -> Div {
        let Some(file) = files
            .iter()
            .find(|file| self.files.present.contains(&file.id))
        else {
            return div()
                .text_color(cx.theme().muted_foreground)
                .child("File not present");
        };
        self.file_actions(0, file, cx)
    }

    pub(in crate::library) fn file_actions(
        &self,
        index: usize,
        file: &Recording,
        cx: &Context<Self>,
    ) -> Div {
        let library = cx.weak_entity();
        let entry = file.clone();
        let more = theme::icon_button(
            SharedString::from(format!("replay-options-{}", file.id)),
            IconName::Ellipsis,
            ButtonRole::Ordinary,
            cx,
        )
        .debug_selector(move || format!("replay-options-{index}"))
        .accessibility_label("Replay options")
        .tooltip("Replay options")
        .when(self.files.verification.is_some(), theme::disabled_button)
        .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, window, _| {
            let library = library.clone();
            let file = entry.clone();
            menu.min_w(theme::size::PICKER_MENU_WIDTH.to_pixels(window.rem_size()))
                .item(
                    theme::dropdown_action(IconName::FolderOpen, "Open replay location").on_click(
                        move |_, _, cx| {
                            let _ = library.update(cx, |view, cx| {
                                view.request_recording(file.clone(), ReplayAction::Reveal, cx);
                            });
                        },
                    ),
                )
        });
        div().child(
            div()
                .id(SharedString::from(format!("replay-actions-{}", file.id)))
                .flex()
                .items_center()
                .gap(space::ITEM_GAP)
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(self.play_button(index, file, cx))
                .child(more),
        )
    }

    fn play_button(&self, index: usize, file: &Recording, cx: &Context<Self>) -> Button {
        let target = file.clone();
        theme::icon_button(
            SharedString::from(format!("play-replay-{}", file.id)),
            IconName::Play,
            ButtonRole::Ordinary,
            cx,
        )
        .debug_selector(move || format!("play-replay-{index}"))
        .accessibility_label("Play replay")
        .tooltip("Play replay")
        .when(self.files.verification.is_some(), theme::disabled_button)
        .on_click(cx.listener(move |view, _, _, cx| {
            view.request_recording(target.clone(), ReplayAction::Play, cx);
        }))
    }
}
