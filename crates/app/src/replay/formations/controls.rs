use gpui_kit::component::{
    Sizable as _,
    select::{Select, SelectEvent, SelectItem, SelectState},
};
use gpui_kit::{
    App, Context, Div, Entity, InteractiveElement as _, ParentElement as _, SharedString, Stateful,
    Styled as _, Subscription, Window, div,
};

use super::super::dashboard::Dashboard;
use super::super::layout::note_text;
use super::super::model::proximity::Radius;
use crate::format::Seconds;
use crate::theme::{self, size, space};

pub(super) struct Controls {
    window: Entity<SelectState<Vec<Lookback>>>,
    radius: Entity<SelectState<Vec<Radius>>>,
    _subscriptions: [Subscription; 2],
}

impl Controls {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Dashboard>) -> Self {
        let radius = crate::picker::select_state(&Radius::ALL, Radius::default(), window, cx);
        let lookback = crate::picker::select_state(&Lookback::ALL, Lookback::default(), window, cx);
        let subscriptions = [
            cx.subscribe(&lookback, |_, _, _: &SelectEvent<Vec<Lookback>>, cx| {
                cx.notify();
            }),
            cx.subscribe(&radius, |_, _, _: &SelectEvent<Vec<Radius>>, cx| {
                cx.notify();
            }),
        ];
        Self {
            window: lookback,
            radius,
            _subscriptions: subscriptions,
        }
    }

    pub(super) fn seconds(&self, cx: &App) -> f32 {
        f32::from(
            self.window
                .read(cx)
                .selected_value()
                .copied()
                .unwrap_or_default()
                .0,
        )
    }

    pub(super) fn radius(&self, cx: &App) -> Radius {
        self.radius
            .read(cx)
            .selected_value()
            .copied()
            .unwrap_or_default()
    }

    pub(super) fn render(&self, cx: &App) -> Div {
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(space::SECTION_GAP)
            .child(field("formation-window", "Last", &self.window, cx))
            .child(field("formation-radius", "Within", &self.radius, cx))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Lookback(u16);

impl Lookback {
    const ALL: [Self; 4] = [Self(15), Self(30), Self(45), Self(60)];
}

impl Default for Lookback {
    fn default() -> Self {
        Self(30)
    }
}

impl SelectItem for Lookback {
    type Value = Self;

    fn title(&self) -> SharedString {
        if self.0 == 60 {
            "1 min".into()
        } else {
            Seconds(u64::from(self.0)).to_string().into()
        }
    }

    fn value(&self) -> &Self {
        self
    }
}

impl SelectItem for Radius {
    type Value = Self;

    fn title(&self) -> SharedString {
        format!("{} m", self.meters()).into()
    }

    fn value(&self) -> &Self {
        self
    }
}

fn field<T: SelectItem<Value = T> + PartialEq + 'static>(
    id: &'static str,
    label: &'static str,
    state: &Entity<SelectState<Vec<T>>>,
    cx: &App,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(space::ITEM_GAP)
        .child(
            div()
                .debug_selector(move || format!("{id}-caption"))
                .child(note_text(label, cx)),
        )
        .child(
            div()
                .debug_selector(move || id.to_owned())
                .w(size::FORMATION_PICKER_WIDTH)
                .child(
                    theme::picker_trigger(Select::new(state).with_size(size::PICKER), cx)
                        .id("select")
                        .menu_width(size::FORMATION_PICKER_WIDTH),
                ),
        )
}
