mod prompt;
#[cfg(test)]
mod tests;

use gpui_kit::component::{ActiveTheme as _, button::ButtonVariants as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, Styled as _, Task, Window, div,
};

use crate::configuration::{Change, UpdatePreferences};
use crate::storage;
use crate::theme::text::{TextRole, TextStyled as _};
use crate::theme::{self, ButtonRole, space};
use crate::toast;
use crate::updates::{self, Update};

pub(super) struct UpdatePanel {
    status: Status,
    task: Option<Task<()>>,
    check: fn() -> Result<Option<Update>, String>,
    install: fn(&Update) -> Result<(), String>,
}

impl UpdatePanel {
    pub(super) fn start(window: &mut Window, cx: &mut App) -> Option<Entity<Self>> {
        updates::is_packaged()
            .then(|| cx.new(|cx| Self::new(updates::check, updates::install, window, cx)))
    }

    fn new(
        check: fn() -> Result<Option<Update>, String>,
        install: fn(&Update) -> Result<(), String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut view = Self {
            status: Status::Checking,
            task: None,
            check,
            install,
        };
        view.check_for_updates(Request::Startup, window, cx);
        view
    }

    fn check_for_updates(&mut self, request: Request, window: &mut Window, cx: &mut Context<Self>) {
        if self.task.is_some() {
            return;
        }
        self.status = Status::Checking;
        let check = self.check;
        let worker = cx.background_spawn(async move { check() });
        self.task = Some(cx.spawn_in(window, async move |view, cx| {
            let result = worker.await;
            let _ = view.update_in(cx, |view, window, cx| {
                view.task = None;
                view.status = match result {
                    Ok(Some(update)) => Status::Available(update),
                    Ok(None) => Status::Current,
                    Err(_) => {
                        tracing::debug!(
                            event = "update.check_failed",
                            "could not check for updates"
                        );
                        Status::Unavailable
                    }
                };
                if matches!(request, Request::Startup) {
                    view.announce(window, cx);
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn announce(&self, window: &mut Window, cx: &mut Context<Self>) {
        let Status::Available(update) = &self.status else {
            return;
        };
        let preferences = storage::configuration(cx).updates;
        if preferences.skipped_version.as_ref() == Some(&update.version) {
            return;
        }
        if preferences.is_dialog_muted {
            let owner = cx.weak_entity();
            toast::with_action(
                "update-available",
                format!("Soular {} is available", update.version),
                "Review",
                window,
                cx,
                move |window, cx| {
                    let _ = owner.update(cx, |view, cx| view.open_prompt(window, cx));
                },
            );
        } else {
            self.open_prompt(window, cx);
        }
    }

    fn install_update(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(update) = self.status.release() else {
            return;
        };
        if self.task.is_some() {
            return;
        }
        let install = self.install;
        let update = update.clone();
        self.status = Status::Installing;
        let worker = cx.background_spawn(async move { install(&update).map_err(|_| update) });
        self.task = Some(cx.spawn_in(window, async move |view, cx| {
            let result = worker.await;
            let _ = view.update_in(cx, |view, window, cx| match result {
                Ok(()) => cx.quit(),
                Err(update) => {
                    tracing::warn!(event = "update.install_failed", version = %update.version, "could not install the update");
                    view.status = Status::Failed(update);
                    view.task = None;
                    window.refresh();
                    cx.notify();
                }
            });
        }));
        window.refresh();
        cx.notify();
    }
}

impl Render for UpdatePanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let status = match &self.status {
            Status::Checking => "Checking for updates…".to_owned(),
            Status::Current => "Soular is up to date".to_owned(),
            Status::Unavailable => "Couldn’t check for updates".to_owned(),
            Status::Available(release) | Status::Failed(release) => {
                format!("Soular {} is available", release.version)
            }
            Status::Installing => "Installing update…".to_owned(),
        };
        let preferences = storage::configuration(cx).updates;
        let can_restore = preferences.is_dialog_muted || preferences.skipped_version.is_some();
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(space::SECTION_GAP)
            .text_role(TextRole::Body)
            .child(div().text_color(cx.theme().muted_foreground).child(status))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_end()
                    .gap(space::SECTION_GAP)
                    .when(can_restore, |row| {
                        row.child(
                            theme::button("restore-prompts", ButtonRole::Ordinary)
                                .debug_selector(|| "restore-prompts".into())
                                .outline()
                                .label("Restore update prompts")
                                .on_click(cx.listener(|_, _, _, cx| {
                                    storage::update(
                                        cx,
                                        &Change::UpdatePrompts(UpdatePreferences::default()),
                                    );
                                    cx.notify();
                                })),
                        )
                    })
                    .child(
                        theme::button("check-updates", ButtonRole::Ordinary)
                            .debug_selector(|| "check-updates".into())
                            .outline()
                            .when(self.task.is_some(), theme::disabled_button)
                            .label("Check for updates")
                            .on_click(cx.listener(|view, _, window, cx| {
                                view.check_for_updates(Request::Manual, window, cx);
                            })),
                    )
                    .when(self.status.release().is_some(), |row| {
                        row.child(
                            theme::button("review-update", ButtonRole::Ordinary)
                                .debug_selector(|| "review-update".into())
                                .primary()
                                .label("Update…")
                                .on_click(
                                    cx.listener(|view, _, window, cx| view.open_prompt(window, cx)),
                                ),
                        )
                    }),
            )
    }
}

enum Request {
    Startup,
    Manual,
}

enum Status {
    Checking,
    Current,
    Unavailable,
    Available(Update),
    Failed(Update),
    Installing,
}

impl Status {
    fn release(&self) -> Option<&Update> {
        match self {
            Self::Available(release) | Self::Failed(release) => Some(release),
            Self::Checking | Self::Unavailable | Self::Current | Self::Installing => None,
        }
    }
}
