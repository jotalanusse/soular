mod data;
pub(crate) mod directories;
mod directory;
#[cfg(test)]
mod tests;

use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, label::Label, switch::Switch, tooltip::Tooltip,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Div, ElementId, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, Render, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div,
};

use crate::configuration::{Change, Configuration};
use crate::replay::layout::panel;
use crate::storage;
use crate::theme::text::{TextRole, TextStyled as _};
use crate::theme::{self, size, space};
use directories::WatchedDirectories;

pub(crate) struct SettingsPage {
    scroll: ScrollHandle,
    directory: Option<SharedString>,
    directories: Option<Entity<WatchedDirectories>>,
    _status: Subscription,
}

impl SettingsPage {
    pub(crate) fn new(cx: &mut Context<Self>) -> Self {
        Self {
            scroll: ScrollHandle::new(),
            directory: storage::directory(cx).map(|path| path.display().to_string().into()),
            directories: None,
            _status: cx.observe_global::<storage::Status>(|_, cx| cx.notify()),
        }
    }

    pub(crate) fn leave(&mut self) {
        self.directories = None;
    }

    fn content(&mut self, width: Pixels, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let config = storage::configuration(cx);
        let status = storage::status(cx);
        let directories = self
            .directories
            .get_or_insert_with(|| cx.new(WatchedDirectories::new))
            .clone();
        let cards = card_grid(width, window)
            .child(history(&config, cx))
            .child(self.local_data(cx))
            .child(directories);
        div()
            .flex()
            .flex_col()
            .p(space::PAGE_INSET)
            .gap(space::SECTION_GAP)
            .children(status.message().map(|message| {
                let color = if matches!(status, storage::Status::Failed(_)) {
                    cx.theme().danger
                } else {
                    cx.theme().muted_foreground
                };
                div().debug_selector(|| "storage-status".into()).child(
                    Label::new(message)
                        .text_role(TextRole::Figure)
                        .text_color(color),
                )
            }))
            .when(storage::has_unsaved_preferences(cx), |content| {
                content.child(retry_preferences(cx))
            })
            .child(cards)
    }
}

impl Render for SettingsPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::scroll::page("settings-page", &self.scroll, cx, Self::content)
    }
}

struct Preference {
    is_checked: bool,
    change: fn(bool) -> Change,
}

impl Preference {
    fn control<T: 'static>(
        &self,
        id: &'static str,
        title: &'static str,
        detail: &'static str,
        cx: &Context<T>,
    ) -> Div {
        let Self { is_checked, change } = *self;
        let switch = Switch::new(id)
            .checked(is_checked)
            .disabled(!storage::is_available(cx))
            .on_change(cx.listener(move |_, value: &bool, window, cx| {
                storage::update(cx, &change(*value));
                cx.notify();
                let owner = cx.weak_entity();
                let state = if *value { "on" } else { "off" };
                crate::toast::with_undo(
                    id,
                    format!("“{title}” is {state}."),
                    window,
                    cx,
                    move |_, cx| {
                        storage::update(cx, &change(is_checked));
                        let _ = owner.update(cx, |_, cx| cx.notify());
                    },
                );
            }));
        row(id, title, detail, switch)
    }
}

fn card_grid(width: Pixels, window: &Window) -> Div {
    let rem_size = window.rem_size();
    let columns = theme::card_columns(
        width - space::PAGE_INSET.to_pixels(rem_size) * 2.,
        size::MIN_SETTINGS_CARD_WIDTH.to_pixels(rem_size),
        2,
        rem_size,
    );
    div()
        .grid()
        .grid_cols(columns)
        .flex_none()
        .gap(space::SECTION_GAP)
}

fn retry_preferences(cx: &App) -> impl IntoElement + use<> {
    let retry = theme::button("retry-preferences", theme::ButtonRole::Ordinary)
        .outline()
        .label("Retry")
        .on_click(|_, _, cx| storage::save_preferences(cx));
    panel("unsaved", "Unsaved preferences", None, cx)
        .child(note(
            "Your choices apply for this session. Retry before closing Soular.",
            cx,
        ))
        .child(theme::page_controls().child(retry))
}

fn history(config: &Configuration, cx: &Context<SettingsPage>) -> impl IntoElement + use<> {
    let saving = Preference {
        is_checked: config.should_save_match_history,
        change: Change::SaveMatchHistory,
    };
    let backfill = Preference {
        is_checked: config.should_backfill_matches,
        change: Change::BackfillMatches,
    };
    panel("history-preferences", "Match history", None, cx)
        .min_w_0()
        .child(note("Keep a local history of matches you open or import from watched directories.", cx))
        .child(saving.control(
            "save-matches",
            "Save matches automatically",
            "Save Steam IDs, names, results and replay locations locally. Turning this off pauses imports and backfill and keeps your existing history.",
            cx,
        ))
        .child(backfill.control(
            "automatic-backfill",
            "Automatic backfill",
            "Update saved matches with new statistics from their replay files. If a file moved, open it again to restore its link.",
            cx,
        ))
}

fn row(id: &'static str, title: &'static str, detail: &'static str, switch: Switch) -> Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(space::WIDE_GAP)
        .child(
            div()
                .id((ElementId::from(id), "help"))
                .min_w_0()
                .child(Label::new(title).text_role(TextRole::Group))
                .tooltip(move |window, cx| {
                    Tooltip::new(detail)
                        .max_w(size::MIN_SETTINGS_CARD_WIDTH)
                        .build(window, cx)
                }),
        )
        .child(
            div()
                .flex_none()
                .debug_selector(move || id.into())
                .child(switch.accessibility_label(title).tooltip(detail)),
        )
}

#[track_caller]
fn note(text: impl Into<SharedString>, cx: &App) -> Label {
    Label::new(text)
        .text_role(TextRole::Figure)
        .text_color(cx.theme().muted_foreground)
}
