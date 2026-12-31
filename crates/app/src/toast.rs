mod card;
#[cfg(test)]
mod tests;

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use gpui_kit::base::{Root, RootPlugin};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{
    App, Context, InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Task, Window, div,
};

use crate::theme::space;

pub(crate) use gpui_kit::component::notification::NotificationType as Kind;

const MAX_TOASTS: usize = 3;
const LIFETIME: Duration = Duration::from_secs(5);

type Callback = Box<dyn FnOnce(&mut Window, &mut App)>;

struct Action {
    key: &'static str,
    label: &'static str,
    run: Callback,
}

struct Entry {
    id: u64,
    kind: Kind,
    message: SharedString,
    action: Option<Action>,
    expires_at: Instant,
}

#[derive(Default)]
struct Stack {
    entries: VecDeque<Entry>,
    next_id: u64,
    paused_at: Option<Instant>,
    expiry: Option<Task<()>>,
}

impl Stack {
    fn remove(&mut self, id: u64, cx: &mut Context<Self>) -> Option<Action> {
        let index = self.entries.iter().position(|entry| entry.id == id)?;
        let entry = self.entries.remove(index)?;
        if self.entries.is_empty() {
            self.paused_at = None;
        }
        self.schedule_expiry(cx);
        cx.notify();
        entry.action
    }

    fn schedule_expiry(&mut self, cx: &Context<Self>) {
        self.expiry = None;
        if self.paused_at.is_some() {
            return;
        }
        let Some(first) = self.entries.front() else {
            return;
        };
        let executor = cx.background_executor();
        let timer = executor.timer(first.expires_at.saturating_duration_since(executor.now()));
        self.expiry = Some(cx.spawn(async move |stack, cx| {
            timer.await;
            let _ = stack.update(cx, |stack, cx| {
                let now = cx.background_executor().now();
                stack.entries.retain(|entry| entry.expires_at > now);
                stack.schedule_expiry(cx);
                cx.notify();
            });
        }));
    }

    fn set_paused(&mut self, paused: Option<Instant>, cx: &Context<Self>) {
        if let Some(start) = paused {
            self.paused_at.get_or_insert(start);
        } else if let Some(start) = self.paused_at.take() {
            let elapsed = cx.background_executor().now().duration_since(start);
            for entry in &mut self.entries {
                entry.expires_at += elapsed;
            }
        }
        self.schedule_expiry(cx);
    }
}

impl Render for Stack {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let settings = &cx.theme().notification;
        div()
            .id("toast-stack")
            .debug_selector(|| "toast-stack".into())
            .occlude()
            .absolute()
            .bottom(settings.margins.bottom)
            .right(settings.margins.right)
            .w(settings.width)
            .flex()
            .flex_col()
            .gap(space::SECTION_GAP)
            .on_hover(cx.listener(|stack, hovered: &bool, _, cx| {
                stack.set_paused(hovered.then(|| cx.background_executor().now()), cx);
            }))
            .children(self.entries.iter().map(|entry| entry.card(cx)))
    }
}

impl RootPlugin for Stack {}

pub(crate) fn install(app: &mut App) {
    Root::register_plugin(app, |_, _| Stack::default());
}

pub(crate) fn success(message: impl Into<SharedString>, window: &mut Window, cx: &mut App) {
    show(Kind::Success, message, window, cx);
}

pub(crate) fn show(
    kind: Kind,
    message: impl Into<SharedString>,
    window: &mut Window,
    cx: &mut App,
) {
    push(kind, message.into(), None, window, cx);
}

pub(crate) fn with_undo(
    key: &'static str,
    message: impl Into<SharedString>,
    window: &mut Window,
    cx: &mut App,
    undo: impl FnOnce(&mut Window, &mut App) + 'static,
) {
    with_action(key, message, "Undo", window, cx, undo);
}

pub(crate) fn with_action(
    key: &'static str,
    message: impl Into<SharedString>,
    label: &'static str,
    window: &mut Window,
    cx: &mut App,
    run: impl FnOnce(&mut Window, &mut App) + 'static,
) {
    let action = Action {
        key,
        label,
        run: Box::new(run),
    };
    push(Kind::Info, message.into(), Some(action), window, cx);
}

fn push(kind: Kind, message: SharedString, action: Option<Action>, window: &Window, cx: &mut App) {
    let Some(stack) = Root::read(window, cx).plugin::<Stack>() else {
        tracing::error!(event = "app.toast_unavailable", "window has no toast stack");
        return;
    };
    stack.update(cx, |stack, cx| {
        if let Some(change) = &action {
            stack.entries.retain(|entry| {
                entry
                    .action
                    .as_ref()
                    .is_none_or(|previous| previous.key != change.key)
            });
        }
        if stack.entries.len() == MAX_TOASTS {
            stack.entries.pop_front();
        }
        let now = stack
            .paused_at
            .unwrap_or_else(|| cx.background_executor().now());
        stack.next_id += 1;
        stack.entries.push_back(Entry {
            id: stack.next_id,
            kind,
            message,
            action,
            expires_at: now + LIFETIME,
        });
        stack.schedule_expiry(cx);
        cx.notify();
    });
}
