use gpui_kit::component::{
    Sizable as _,
    select::{Select, SelectEvent, SelectItem, SelectState},
};
use gpui_kit::{
    App, Context, Div, Entity, InteractiveElement as _, ParentElement as _, SharedString,
    Styled as _, Subscription, Window, div,
};

use super::comparison::{Pace, Reference};
use crate::library::Library;
use crate::picker::select_state;
use crate::theme::{self, size, space};

pub(in crate::library) struct BaselineControls {
    reference: Entity<SelectState<Vec<Reference>>>,
    pace: Entity<SelectState<Vec<Pace>>>,
    limit: Entity<SelectState<Vec<HistoryLimit>>>,
    _subscriptions: [Subscription; 3],
}

impl BaselineControls {
    pub(in crate::library) fn new(window: &mut Window, cx: &mut Context<Library>) -> Self {
        let reference = select_state(
            &[Reference::SameHero, Reference::AllHeroes],
            Reference::default(),
            window,
            cx,
        );
        let pace = select_state(
            &[Pace::TenMinutes, Pace::Match],
            Pace::default(),
            window,
            cx,
        );
        let limit = select_state(&HistoryLimit::OPTIONS, HistoryLimit::default(), window, cx);
        let subscriptions = [
            cx.subscribe(&reference, |_, _, _: &SelectEvent<Vec<Reference>>, cx| {
                cx.notify();
            }),
            cx.subscribe(&pace, |_, _, _: &SelectEvent<Vec<Pace>>, cx| cx.notify()),
            cx.subscribe(&limit, |_, _, _: &SelectEvent<Vec<HistoryLimit>>, cx| {
                cx.notify();
            }),
        ];
        Self {
            reference,
            pace,
            limit,
            _subscriptions: subscriptions,
        }
    }

    pub(super) fn reference(&self, cx: &App) -> Reference {
        self.reference
            .read(cx)
            .selected_value()
            .copied()
            .unwrap_or_default()
    }

    pub(super) fn pace(&self, cx: &App) -> Pace {
        self.pace
            .read(cx)
            .selected_value()
            .copied()
            .unwrap_or_default()
    }

    pub(super) fn limit(&self, cx: &App) -> HistoryLimit {
        self.limit
            .read(cx)
            .selected_value()
            .copied()
            .unwrap_or_default()
    }

    pub(super) fn render(&self, cx: &App) -> Div {
        div()
            .flex()
            .gap(space::SECTION_GAP)
            .child(field("baseline-reference", &self.reference, cx))
            .child(field("baseline-pace", &self.pace, cx))
            .child(field("baseline-limit", &self.limit, cx))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum HistoryLimit {
    Five,
    #[default]
    Ten,
    Fifteen,
    All,
}

impl HistoryLimit {
    const OPTIONS: [Self; 4] = [Self::Five, Self::Ten, Self::Fifteen, Self::All];

    pub(super) const fn count(self) -> usize {
        match self {
            Self::Five => 5,
            Self::Ten => 10,
            Self::Fifteen => 15,
            Self::All => usize::MAX,
        }
    }
}

impl SelectItem for HistoryLimit {
    type Value = Self;

    fn title(&self) -> SharedString {
        match self {
            Self::All => "All matches".into(),
            Self::Five | Self::Ten | Self::Fifteen => format!("{} matches", self.count()).into(),
        }
    }

    fn value(&self) -> &Self {
        self
    }
}

impl SelectItem for Reference {
    type Value = Self;

    fn title(&self) -> SharedString {
        match self {
            Self::SameHero => "Same hero",
            Self::AllHeroes => "All heroes",
        }
        .into()
    }

    fn value(&self) -> &Self {
        self
    }
}

impl SelectItem for Pace {
    type Value = Self;

    fn title(&self) -> SharedString {
        match self {
            Self::TenMinutes => "Per 10 min",
            Self::Match => "Per match",
        }
        .into()
    }

    fn value(&self) -> &Self {
        self
    }
}

fn field<T: SelectItem<Value = T> + PartialEq + 'static>(
    id: &'static str,
    state: &Entity<SelectState<Vec<T>>>,
    cx: &App,
) -> Div {
    div()
        .debug_selector(move || id.to_owned())
        .w(size::PERIOD_PICKER_WIDTH)
        .child(
            theme::picker_trigger(Select::new(state).with_size(size::PICKER), cx)
                .id(id)
                .menu_width(size::PERIOD_PICKER_WIDTH),
        )
}

#[cfg(test)]
mod tests {
    use gpui::AppContext as _;
    use soular_test_support::TestResult;

    use super::*;
    use crate::test_support::{open_window, test_context};

    #[test]
    fn a_new_library_selects_the_same_hero_ten_minute_pace_and_ten_matches() -> TestResult {
        let mut cx = test_context();
        let (_, library) = open_window(&mut cx, |window, app| {
            app.new(|cx| Library::new(window, cx))
        })?;
        library.read_with(&cx, |library, cx| {
            let controls = &library.baseline;
            let reference = controls.reference.read(cx).selected_value();
            let pace = controls.pace.read(cx).selected_value();
            let limit = controls.limit.read(cx).selected_value();
            assert_eq!(
                reference.map(SelectItem::title).as_deref(),
                Some("Same hero")
            );
            assert_eq!(pace.map(SelectItem::title).as_deref(), Some("Per 10 min"));
            assert_eq!(limit.map(SelectItem::title).as_deref(), Some("10 matches"));
        });
        cx.quit();
        Ok(())
    }
}
