use gpui_kit::base::Selectable as _;
use gpui_kit::component::{
    ActiveTheme as _,
    button::{Button, ButtonVariants as _},
    label::Label,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Context, Div, InteractiveElement as _, ParentElement as _, Stateful, Styled, div, relative,
};

use soular_analysis::{GameTick, MatchTeam};

use crate::format::MISSING;
use crate::theme::text::{TextRole, TextStyled as _};

use super::dashboard::Dashboard;
use super::lane_heading::LaneHeading;
use super::lanes::{Lane, roster_by_lane};
use super::layout::{name_label, panel, player_row_insets};
use super::model::statistics::{Measurement, Scope};
use super::model::{NamedPlayer, PreparedReplay};
use super::selection::Selection;
use super::statistic_controls::StatisticControls;
use super::team_label::TeamToggle;

pub(super) struct LaneComparison {
    lanes: Vec<LaneMatchup>,
    controls: StatisticControls,
}

impl LaneComparison {
    pub(super) fn new(prepared: &PreparedReplay, controls: StatisticControls) -> Self {
        let [amber, sapphire] = MatchTeam::ALL.map(|team| roster_by_lane(prepared, team));
        let lanes = Lane::ALL
            .into_iter()
            .zip(amber.into_iter().zip(sapphire))
            .filter_map(|(lane, (amber, sapphire))| {
                (!amber.is_empty() || !sapphire.is_empty()).then_some(LaneMatchup {
                    heading: LaneHeading::new(lane, prepared.artwork),
                    teams: [amber, sapphire],
                })
            })
            .collect();
        Self { lanes, controls }
    }

    #[cfg(test)]
    pub(super) fn value(
        &self,
        prepared: &PreparedReplay,
        slot: soular_analysis::LobbyPlayerSlot,
        tick: GameTick,
        app: &gpui_kit::App,
    ) -> Option<i64> {
        let measurement = self.controls.measurement(app);
        measurement.value_at(prepared, Scope::Player(slot), tick)
    }

    pub(super) fn render(
        &self,
        prepared: &PreparedReplay,
        tick: GameTick,
        selection: &Selection,
        cx: &Context<Dashboard>,
    ) -> Stateful<Div> {
        let measurement = self.controls.measurement(cx);
        let values = ComparisonValues::new(
            measurement,
            prepared.roster.iter().map(|row| {
                measurement.value_at(prepared, Scope::Player(row.player.lobby_player_slot), tick)
            }),
        );
        panel(
            "lane-comparison",
            "Lane comparison",
            Some(self.controls.render(cx)),
            cx,
        )
        .child(team_controls(selection, cx))
        .children(
            self.lanes
                .iter()
                .map(|lane| lane.render(prepared, &values, selection, cx)),
        )
    }
}

struct LaneMatchup {
    heading: LaneHeading,
    teams: [Vec<usize>; 2],
}

impl LaneMatchup {
    fn render(
        &self,
        prepared: &PreparedReplay,
        values: &ComparisonValues,
        selection: &Selection,
        cx: &Context<Dashboard>,
    ) -> Div {
        let name = self.heading.name;
        let rows = self.teams[0].len().max(self.teams[1].len());
        div()
            .flex()
            .flex_col()
            .gap(crate::theme::space::ITEM_GAP)
            .child(self.heading.render(cx))
            .children((0..rows).map(|index| {
                let pair = self
                    .teams
                    .each_ref()
                    .map(|slots| slots.get(index).and_then(|&i| values.at(i).value));
                let is_tied = matches!(pair, [Some(a), Some(b)] if a == b);
                let player = |team: MatchTeam| {
                    let slot = self.teams[team.index()].get(index).copied();
                    div().flex_1().min_w_0().children(slot.map(|index| {
                        let player = &prepared.roster[index];
                        ComparisonPlayer {
                            player,
                            team,
                            value: values.at(index),
                        }
                        .render(selection, cx)
                    }))
                };
                div()
                    .flex()
                    .items_center()
                    .child(player(MatchTeam::Amber))
                    .child(
                        div()
                            .w(crate::theme::size::TIE_COLUMN)
                            .flex_none()
                            .text_center()
                            .text_role(TextRole::Note)
                            .text_color(cx.theme().muted_foreground)
                            .children(is_tied.then(|| Label::new("Tie").id((name, index)))),
                    )
                    .child(player(MatchTeam::Sapphire))
            }))
    }
}

struct ComparisonValues {
    measurement: Measurement,
    values: Vec<Option<i64>>,
    maximum: u64,
}

impl ComparisonValues {
    fn new(measurement: Measurement, values: impl IntoIterator<Item = Option<i64>>) -> Self {
        let values = values.into_iter().collect::<Vec<_>>();
        let maximum = values
            .iter()
            .flatten()
            .map(|v| v.unsigned_abs())
            .max()
            .unwrap_or(0);
        Self {
            measurement,
            values,
            maximum,
        }
    }

    #[expect(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        reason = "a bar is painted as a fraction of the panel in logical pixels"
    )]
    fn at(&self, index: usize) -> ComparisonValue {
        let value = self.values.get(index).copied().flatten();
        let fraction = value.filter(|_| self.maximum > 0).map_or(0.0, |value| {
            (value.unsigned_abs() as f64 / self.maximum as f64) as f32
        });
        ComparisonValue {
            measurement: self.measurement,
            value,
            fraction,
        }
    }
}

struct ComparisonValue {
    measurement: Measurement,
    value: Option<i64>,
    fraction: f32,
}

impl ComparisonValue {
    fn label(&self) -> String {
        let Some(value) = self.value else {
            return MISSING.into();
        };
        self.measurement.value_label(value)
    }
}

struct ComparisonPlayer<'a> {
    player: &'a NamedPlayer,
    team: MatchTeam,
    value: ComparisonValue,
}

impl ComparisonPlayer<'_> {
    fn render(self, selection: &Selection, cx: &Context<Dashboard>) -> Button {
        let slot = self.player.player.lobby_player_slot;
        let emphasis = selection.emphasis(slot);
        let value = self.value.label();
        let reverse = self.team == MatchTeam::Sapphire;
        let accent = emphasis.color(crate::theme::color::team(self.team).accent);
        let name = name_label(self.player.name.clone())
            .debug_selector(move || format!("lane-comparison-name-{}", slot.0))
            .flex_1()
            .when(reverse, Styled::text_right);
        let number = div()
            .debug_selector(move || format!("lane-comparison-number-{}", slot.0))
            .flex_none()
            .child(
                Label::new(value)
                    .id(("lane-value", slot.0))
                    .text_role(TextRole::Figure),
            );
        let label = if reverse {
            div().child(number).child(name)
        } else {
            div().child(name).child(number)
        };
        let bar = crate::theme::meter(cx)
            .debug_selector(move || format!("lane-comparison-bar-{}", slot.0))
            .when(reverse, Styled::justify_end)
            .children((self.value.fraction > 0.0).then(|| {
                div()
                    .debug_selector(move || format!("lane-comparison-fill-{}", slot.0))
                    .h_full()
                    .w(relative(self.value.fraction))
                    .bg(accent)
            }));
        let detail = div()
            .flex()
            .flex_col()
            .min_w_0()
            .flex_1()
            .gap(crate::theme::space::ITEM_GAP)
            .child(label.flex().gap(crate::theme::space::SECTION_GAP))
            .child(bar);
        let portrait = self
            .player
            .portraits
            .icon("lane-comparison", &self.player.name, emphasis)
            .debug_selector(move || format!("lane-comparison-portrait-{}", slot.0));
        let row = if reverse {
            div().child(detail).child(portrait)
        } else {
            div().child(portrait).child(detail)
        };
        Button::new(("lane-comparison-player", slot.0))
            .cursor_pointer()
            .debug_selector(move || format!("lane-comparison-player-{}", slot.0))
            .ghost()
            .rounded(cx.theme().radius)
            .map(player_row_insets)
            .selected(selection.picked(slot))
            .opacity(emphasis.opacity())
            .w_full()
            .h(crate::theme::size::COMPARISON_ROW_HEIGHT)
            .child(
                row.flex()
                    .w_full()
                    .items_center()
                    .gap(crate::theme::space::SECTION_GAP)
                    .text_color(cx.theme().foreground),
            )
            .on_click(cx.listener(move |view, _, _, cx| view.toggle_hero(slot, cx)))
    }
}

fn team_controls(selection: &Selection, cx: &Context<Dashboard>) -> Div {
    div().flex().justify_between().children(
        MatchTeam::ALL
            .map(|team| TeamToggle::new("lane-comparison", team, selection, cx.weak_entity())),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::replay::model::statistics::{Period, Statistic};

    #[test]
    fn rolling_labels_round_for_display_without_changing_bar_lengths() {
        for period in [
            Period::ThirtySeconds,
            Period::OneMinute,
            Period::FiveMinutes,
        ] {
            for (statistic, value, expected) in [
                (Statistic::CurrentHealth, 2_400_499, "2,400"),
                (Statistic::MaximumHealth, 3_999_500, "4,000"),
                (Statistic::DistanceTraveled, 232_195, "232.2"),
                (Statistic::ParryRate, 1_235, "12.35%"),
                (Statistic::Kills, 7, "7"),
                (Statistic::NetWorth, -1_251, "-1,251"),
            ] {
                let measurement = Measurement::new(statistic, period);
                let values =
                    ComparisonValues::new(measurement, [Some(value), Some(value * 2), None]);
                let row = values.at(0);
                assert_eq!(row.label(), expected);
                assert_eq!(row.value, Some(value));
                assert_eq!(row.fraction.to_bits(), 0.5_f32.to_bits());
                assert_eq!(values.at(2).label(), MISSING);
            }
        }
    }

    #[test]
    fn lane_comparison_uses_one_scale_and_distinguishes_zero_and_missing() {
        let values = ComparisonValues::new(
            Statistic::NetWorth.into(),
            [Some(80), Some(20), None, Some(0), Some(40)],
        );
        assert_eq!(values.at(0).fraction.to_bits(), 1.0_f32.to_bits());
        assert_eq!(values.at(1).fraction.to_bits(), 0.25_f32.to_bits());
        assert_eq!(values.at(4).fraction.to_bits(), 0.5_f32.to_bits());
        assert_eq!(values.at(1).label(), "20");
        assert_eq!(
            ComparisonValues::new(Statistic::ParryRate.into(), [Some(1240)])
                .at(0)
                .label(),
            "12.40%"
        );
        assert_eq!(
            ComparisonValues::new(Statistic::NetWorth.into(), [Some(39_456)])
                .at(0)
                .label(),
            "39,456"
        );
        assert_eq!(values.at(2).label(), "—");
        assert_eq!(values.at(3).label(), "0");
        assert_eq!(
            ComparisonValues::new(Statistic::NetWorth.into(), [Some(0)])
                .at(0)
                .fraction
                .to_bits(),
            0.0_f32.to_bits()
        );
    }
}
