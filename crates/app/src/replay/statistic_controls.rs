use gpui_kit::component::{
    Sizable as _,
    select::{Select, SelectEvent, SelectItem, SelectState},
};
use gpui_kit::{
    App, AppContext as _, Context, Div, Entity, InteractiveElement as _, ParentElement as _,
    SharedString, Styled as _, Subscription, Window, div,
};

use super::model::statistics::{Attribution, Measurement, Period, Statistic};
use crate::picker::{self, Changed, Choices, Picker};
use crate::theme::{self, size, space};

#[derive(Clone, Copy)]
pub(super) enum Surface {
    Trend,
    Difference,
    LaneComparison,
}

pub(super) struct StatisticControls {
    id: &'static str,
    statistic: Entity<Picker<Statistic>>,
    period: Entity<SelectState<Vec<Period>>>,
    _subscriptions: [Subscription; 2],
}

impl StatisticControls {
    pub(super) fn new<T: 'static>(
        surface: Surface,
        window: &mut Window,
        cx: &mut Context<T>,
        changed: fn(&mut T, Attribution, &mut Context<T>),
    ) -> Self {
        let (id, label, scope) = match surface {
            Surface::Trend => ("trend-picker", "Statistic over time", Attribution::Team),
            Surface::Difference => ("difference-picker", "Team difference", Attribution::Team),
            Surface::LaneComparison => (
                "lane-comparison-metric",
                "Lane comparison",
                Attribution::Player,
            ),
        };
        let statistic = cx.new(|cx| {
            Picker::new(
                label,
                "Search statistics",
                Statistic::available_for(scope),
                Choices::Single(Statistic::NetWorth),
                window,
                cx,
            )
        });
        let period = picker::select_state(&Period::ALL, Period::default(), window, cx);
        let subscriptions = [
            cx.subscribe(&statistic, move |view, _, _: &Changed, cx| {
                tracing::debug!(
                    event = "ui.statistic_changed",
                    panel = id,
                    "statistic changed"
                );
                changed(view, scope, cx);
            }),
            cx.subscribe(&period, move |view, _, _: &SelectEvent<Vec<Period>>, cx| {
                tracing::debug!(
                    event = "ui.period_changed",
                    panel = id,
                    "statistic period changed"
                );
                changed(view, scope, cx);
            }),
        ];
        Self {
            id,
            statistic,
            period,
            _subscriptions: subscriptions,
        }
    }

    pub(super) fn measurement(&self, cx: &App) -> Measurement {
        Measurement::new(
            self.statistic
                .read(cx)
                .selected_value()
                .unwrap_or(Statistic::NetWorth),
            self.period
                .read(cx)
                .selected_value()
                .copied()
                .unwrap_or_default(),
        )
    }

    pub(super) fn render(&self, cx: &App) -> Div {
        let id = self.id;
        div()
            .flex()
            .flex_wrap()
            .max_w_full()
            .items_center()
            .gap(space::SECTION_GAP)
            .child(picker::field(
                id,
                &self.statistic,
                size::METRIC_PICKER_WIDTH,
            ))
            .child(
                div()
                    .id("period")
                    .debug_selector(move || format!("{id}-period"))
                    .w(size::PERIOD_PICKER_WIDTH)
                    .child(
                        theme::picker_trigger(
                            Select::new(&self.period).with_size(size::PICKER),
                            cx,
                        )
                        .id("select")
                        .menu_width(size::PERIOD_PICKER_WIDTH),
                    ),
            )
    }
}

impl SelectItem for Period {
    type Value = Self;

    fn title(&self) -> SharedString {
        self.label().into()
    }

    fn value(&self) -> &Self {
        self
    }
}
