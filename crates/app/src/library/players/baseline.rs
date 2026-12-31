mod comparison;
mod controls;

use gpui_kit::component::{ActiveTheme as _, label::Label};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, Context, Div, FontWeight, InteractiveElement as _, ParentElement as _, Pixels,
    Styled as _, Window, div, relative,
};
use soular_analysis::MatchId;

use super::{Library, column, hero_head, hero_name, line, note, number, panel};
use crate::format::{Count, Decimal, Distance, MISSING, OrMissing, Percent, rounded};
use crate::library::records::{Appearance, PlayerDetail};
use crate::replay::Statistic;
use crate::table::{self, RowAction, row};
use crate::theme::{self, border, size};

use comparison::{Comparison, METRICS, Pace, Reference, earlier_games};
pub(in crate::library) use controls::BaselineControls;

impl Library {
    pub(super) fn baseline(
        &self,
        detail: &PlayerDetail,
        width: Pixels,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let games = &detail.appearances;
        let index = self
            .profile
            .baseline_match
            .and_then(|id| games.iter().position(|game| game.game.match_id == id))
            .unwrap_or_default();
        let Some((game, earlier)) = games[index..].split_first() else {
            return panel(cx).child(note("No matches available.", cx));
        };
        let action = RowAction::Select {
            selected: Some(game.game.match_id),
            on_select: Self::select_baseline,
        };
        let history = self.match_history(detail, width, &action, window, cx);
        let reference = self.baseline.reference(cx);
        let pace = self.baseline.pace(cx);
        let earlier = earlier_games(game, earlier, reference, pace, self.baseline.limit(cx));
        let hero = hero_name(game.score.hero_id);
        let description = line()
            .debug_selector(|| "baseline-selection".into())
            .child(hero_head(game.score.hero_id, hero))
            .child(
                Label::new(hero)
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD),
            )
            .child(self.baseline.render(cx).flex_none());
        let readings = if earlier.is_empty() {
            let message = match reference {
                _ if game.game.started_at.is_none() => {
                    "Match date unavailable. Choose a dated match to compare.".to_owned()
                }
                Reference::SameHero if game.score.hero_id.is_none() => {
                    "Hero unavailable. Choose All heroes to compare this match.".to_owned()
                }
                Reference::SameHero => {
                    format!("No earlier {hero} matches. Choose All heroes or a later match.")
                }
                Reference::AllHeroes => "No earlier matches. Choose a later match.".to_owned(),
            };
            note(message, cx).debug_selector(|| "baseline-empty".into())
        } else {
            comparison(game, &earlier, pace, cx)
        };
        column()
            .child(history)
            .child(panel(cx).child(description).child(readings))
    }

    fn select_baseline(&mut self, id: MatchId, cx: &mut Context<Self>) {
        self.profile.baseline_match = Some(id);
        cx.notify();
    }
}

fn comparison(game: &Appearance, earlier: &[&Appearance], pace: Pace, cx: &App) -> Div {
    let header = table::header()
        .child(table::heading("Statistic").flex_1())
        .children(["Match", "Average", "Change"].map(|label| {
            table::heading(label)
                .flex_none()
                .w(size::PROFILE_VALUE_WIDTH)
        }));
    let rows = METRICS.iter().map(|&metric| {
        let data = Comparison::new(metric, game, earlier, pace);
        metric_row(metric, &data, cx)
    });
    column()
        .debug_selector(|| "baseline-comparison".into())
        .gap_0()
        .child(header)
        .children(rows)
}

fn metric_row(metric: Statistic, data: &Comparison, cx: &App) -> Div {
    const CHANGE_DECIMALS: u8 = 1;
    let label = if metric == Statistic::DistanceTraveled {
        "Distance traveled"
    } else {
        metric.label()
    };
    let key = metric.key();
    let selected = data.selected.map(|value| data.fraction(value));
    let meter = div()
        .relative()
        .flex()
        .items_center()
        .min_w_0()
        .flex_1()
        .h(size::PROFILE_MARKER_HEIGHT)
        .child(
            bar(
                selected.unwrap_or_default(),
                format!("baseline-bar-{key}"),
                cx,
            )
            .w_full(),
        )
        .when_some(data.mean, |meter, mean| {
            meter.child(marker(cx).absolute().left(relative(data.fraction(mean))))
        });
    let change = data.change().map(|value| rounded(value, CHANGE_DECIMALS));
    let color = match change {
        None | Some(0.) => cx.theme().muted_foreground,
        Some(value) if metric.improved(value) => theme::color::healthy(),
        Some(_) => theme::color::critical(),
    };
    let delta = change.map(|percent| {
        let prefix = if percent > 0. { "+" } else { "" };
        let value = Percent {
            percent,
            decimals: CHANGE_DECIMALS,
        };
        format!("{prefix}{value}")
    });
    row(cx)
        .debug_selector(move || format!("baseline-readings-{key}"))
        .child(div().w(size::PROFILE_METRIC_WIDTH).truncate().child(label))
        .child(meter)
        .child(
            number(size::PROFILE_VALUE_WIDTH, value(metric, data.selected))
                .font_weight(FontWeight::SEMIBOLD),
        )
        .child(
            number(size::PROFILE_VALUE_WIDTH, value(metric, data.mean))
                .text_color(cx.theme().muted_foreground),
        )
        .child(number(size::PROFILE_VALUE_WIDTH, OrMissing(delta).to_string()).text_color(color))
}

fn bar(fraction: f32, selector: String, cx: &App) -> Div {
    theme::meter(cx).h(size::PROFILE_BAR_HEIGHT).child(
        div()
            .debug_selector(move || selector.clone())
            .h_full()
            .w(relative(fraction))
            .rounded_full()
            .bg(cx.theme().foreground),
    )
}

fn marker(cx: &App) -> Div {
    div()
        .h(size::PROFILE_MARKER_HEIGHT)
        .w(border::PROFILE_REFERENCE + border::HAIRLINE * 2.)
        .border_x_1()
        .border_color(cx.theme().group_box)
        .bg(cx.theme().foreground)
}

fn value(metric: Statistic, reading: Option<f64>) -> String {
    let Some(value) = reading else {
        return MISSING.to_owned();
    };
    if metric == Statistic::DistanceTraveled {
        return Distance(value).to_string();
    }
    if value < 100. {
        Decimal { value, decimals: 2 }.to_string()
    } else {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "Displayed player totals are nonnegative and rounded to whole units"
        )]
        let whole = value.round() as u64;
        Count(whole).to_string()
    }
}
