use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::{
    App, AppContext as _, Context, Div, Entity, InteractiveElement as _, SharedString,
    Subscription, Window,
};

use crate::theme;

pub(crate) struct Search {
    input: Entity<InputState>,
    _subscription: Subscription,
}

impl Search {
    pub(crate) fn new<V: 'static>(
        placeholder: &'static str,
        window: &mut Window,
        cx: &mut Context<V>,
        mut changed: impl FnMut(&mut V, &mut Context<V>) + 'static,
    ) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        let subscription = cx.subscribe(&input, move |view, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                changed(view, cx);
            }
        });
        Self {
            input,
            _subscription: subscription,
        }
    }

    pub(crate) fn value(&self, cx: &App) -> SharedString {
        self.input.read(cx).value()
    }

    pub(crate) fn restore(&self, value: SharedString, window: &mut Window, cx: &mut App) {
        if self.value(cx) != value {
            self.input
                .update(cx, |input, cx| input.set_value(value, window, cx));
        }
    }

    pub(crate) fn field(&self, id: &'static str, label: &'static str, cx: &App) -> Div {
        theme::search_field(&self.input, label, cx).debug_selector(move || format!("{id}-search"))
    }
}
