#[cfg(test)]
mod tests;

use gpui_kit::component::{
    input::{InputEvent, InputState},
    label::Label,
};
use gpui_kit::{
    App, AppContext as _, Context, Div, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, Point, Render, ScrollHandle, Styled as _, Subscription, Window,
    div,
};

use super::model::statistics::{Measurement, Period, Statistic};
use crate::scroll;
use crate::theme::{
    self, size, space,
    text::{TextRole, TextStyled as _},
};

pub(crate) struct MetricDictionary {
    search: Entity<InputState>,
    results: Vec<Statistic>,
    scroll: ScrollHandle,
    _subscription: Subscription,
}

impl MetricDictionary {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Find a metric"));
        let subscription = cx.subscribe(&search, |view, input, event, cx| {
            if matches!(event, InputEvent::Change) {
                view.filter(&input.read(cx).value());
                cx.notify();
            }
        });
        Self {
            search,
            results: Statistic::ALL.to_vec(),
            scroll: ScrollHandle::new(),
            _subscription: subscription,
        }
    }

    fn filter(&mut self, query: &str) {
        let query = query.trim().to_ascii_lowercase();
        self.results.clear();
        self.results
            .extend(Statistic::ALL.iter().copied().filter(|statistic| {
                let period = Measurement::new(*statistic, Period::OneMinute);
                [statistic.label(), period.title()]
                    .into_iter()
                    .any(|label| label.to_ascii_lowercase().contains(&query))
            }));
        self.scroll.set_offset(Point::default());
    }

    fn search(&self, cx: &App) -> Div {
        theme::search_field(&self.search, "Find a metric", cx)
            .debug_selector(|| "metric-search".into())
    }

    fn content(&mut self, width: Pixels, window: &mut Window, cx: &mut Context<Self>) -> Div {
        if self.results.is_empty() {
            theme::empty_search("No metrics found", cx).debug_selector(|| "metric-empty".into())
        } else {
            let rem_size = window.rem_size();
            let columns = theme::card_columns(
                width,
                size::MIN_METRIC_CARD_WIDTH.to_pixels(rem_size),
                Statistic::ALL.len(),
                rem_size,
            );
            div().flex().flex_col().child(
                div()
                    .debug_selector(|| "metric-grid".into())
                    .grid()
                    .grid_cols(columns)
                    .flex_none()
                    .gap(space::SECTION_GAP)
                    .children(
                        self.results
                            .iter()
                            .map(|&statistic| metric_card(statistic, cx)),
                    ),
            )
        }
    }
}

impl Render for MetricDictionary {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap(space::SECTION_GAP)
            .child(theme::page_controls().child(self.search(cx)))
            .child(div().flex_1().min_h_0().child(scroll::page(
                "metric-list",
                &self.scroll,
                cx,
                Self::content,
            )))
    }
}

fn metric_card(statistic: Statistic, cx: &App) -> Div {
    theme::card(cx)
        .debug_selector(move || format!("metric-{}", statistic.key()))
        .flex()
        .flex_col()
        .min_w_0()
        .gap(space::SECTION_GAP)
        .child(Label::new(statistic.label()).text_role(TextRole::Panel))
        .child(
            Label::new(statistic.description())
                .text_role(TextRole::Body)
                .line_height(TextRole::Body.line_height()),
        )
}
