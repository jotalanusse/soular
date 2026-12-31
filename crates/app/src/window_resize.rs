use std::collections::HashMap;
use std::time::Duration;

use gpui_kit::{AnyWindowHandle, App, Context, Global, Subscription, Task, Window};

pub(crate) const SETTLE: Duration = Duration::from_millis(100);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Phase {
    Active,
    Settled,
}

impl Phase {
    pub(crate) fn read(handle: AnyWindowHandle, cx: &App) -> Self {
        if cx
            .try_global::<Resizing>()
            .is_some_and(|resizing| resizing.windows.contains_key(&handle))
        {
            Self::Active
        } else {
            Self::Settled
        }
    }
}

#[derive(Default)]
struct Resizing {
    windows: HashMap<AnyWindowHandle, Task<()>>,
}

impl Global for Resizing {}

pub(crate) fn observe<T: 'static>(window: &mut Window, cx: &Context<T>) -> Subscription {
    let handle = window.window_handle();
    let mut viewport = window.viewport_size();
    let changes = cx.observe_window_bounds(window, move |_, window, cx| {
        if viewport == window.viewport_size() {
            return;
        }
        viewport = window.viewport_size();
        let timer = cx.background_executor().timer(SETTLE);
        let settle = cx.spawn(async move |_, cx| {
            timer.await;
            cx.update(|app| {
                app.default_global::<Resizing>().windows.remove(&handle);
                let _ = handle.update(app, |_, window, _| window.refresh());
            });
        });
        cx.default_global::<Resizing>()
            .windows
            .insert(handle, settle);
    });
    let release = cx.on_release(move |_, app| {
        if app.has_global::<Resizing>() {
            app.global_mut::<Resizing>().windows.remove(&handle);
        }
    });
    Subscription::join(changes, release)
}
