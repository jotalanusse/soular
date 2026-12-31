use gpui_kit::component::{ActiveTheme as _, StyledExt as _};
use gpui_kit::{
    App, Div, InteractiveElement as _, ParentElement as _, SharedString, Styled, div, relative,
};
use soular_analysis::{Health, LobbyPlayerSlot};
use soular_game_data::LowHealthRule;

use super::reading::{CardLife, CardReading};
use crate::artwork::Tone;
use crate::format::Count;
use crate::hero_portrait::hero_portrait;
use crate::replay::layout::{HealthColors, name_label};
use crate::replay::model::NamedPlayer;
use crate::replay::model::health::HealthLevel;
use crate::replay::selection::Emphasis;
use crate::theme::color;
use crate::theme::size::{LINEUP_PORTRAIT_HEIGHT, LINEUP_PORTRAIT_RATIO};
use crate::theme::space::{ITEM_GAP, LINE_GAP};
use crate::theme::text::{TextRole, TextStyled as _};

pub(super) struct PlayerHeader {
    name: SharedString,
    hero: &'static str,
    low_health: Option<LowHealthRule>,
}

impl PlayerHeader {
    pub(super) fn new(player: &NamedPlayer) -> Self {
        Self {
            name: player.name.clone().into(),
            hero: player.hero.map_or("Unknown hero", |hero| {
                hero.name_english().unwrap_or_else(|| hero.name())
            }),
            low_health: player.portraits.low_health,
        }
    }

    pub(super) fn render(
        &self,
        slot: LobbyPlayerSlot,
        card: CardReading,
        emphasis: Emphasis,
        cx: &App,
    ) -> Div {
        let name = name_label(self.name.clone())
            .debug_selector(move || format!("lineup-name-{}", slot.0))
            .text_right()
            .font_semibold();
        div()
            .debug_selector(move || format!("lineup-header-{}", slot.0))
            .flex()
            .items_center()
            .flex_none()
            .w_full()
            .h(LINEUP_PORTRAIT_HEIGHT)
            .gap(ITEM_GAP)
            .pr(ITEM_GAP)
            .rounded(cx.theme().radius)
            .overflow_hidden()
            .bg(cx.theme().group_box)
            .child(self.portrait(slot, card, emphasis, cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .flex_1()
                    .gap(LINE_GAP)
                    .line_height(relative(1.))
                    .text_right()
                    .child(name)
                    .children(health_reading(
                        slot,
                        card.life,
                        self.low_health,
                        emphasis,
                        cx,
                    )),
            )
    }

    fn portrait(
        &self,
        slot: LobbyPlayerSlot,
        card: CardReading,
        emphasis: Emphasis,
        cx: &App,
    ) -> Div {
        let tone = if matches!(card.life, CardLife::Dead(_)) {
            Tone::Grayscale
        } else {
            emphasis.tone()
        };
        hero_portrait(card.portrait, self.hero, cx.theme().radius, tone, cx)
            .debug_selector(move || format!("lineup-portrait-{}", slot.0))
            .w(LINEUP_PORTRAIT_HEIGHT * LINEUP_PORTRAIT_RATIO)
            .h_full()
            .children(match card.life {
                CardLife::Dead(Some(seconds)) => Some(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            div()
                                .debug_selector(move || {
                                    format!("lineup-respawn-{}-{seconds}", slot.0)
                                })
                                .text_color(color::on_artwork())
                                .text_role(TextRole::Panel)
                                .child(seconds.to_string()),
                        ),
                ),
                CardLife::Dead(None) | CardLife::Alive(_) | CardLife::Unavailable => None,
            })
    }
}

fn health_reading(
    slot: LobbyPlayerSlot,
    life: CardLife,
    rule: Option<LowHealthRule>,
    emphasis: Emphasis,
    cx: &App,
) -> Option<Div> {
    let (current, fill) = match life {
        CardLife::Alive(health) => (health.current, health_fill(slot, health, rule, emphasis)),
        CardLife::Dead(_) => (0, None),
        CardLife::Unavailable => return None,
    };
    let bar = crate::theme::meter(cx)
        .debug_selector(move || format!("lineup-health-bar-{}", slot.0))
        .w_full()
        .children(fill);
    Some(
        div()
            .flex()
            .flex_col()
            .gap(LINE_GAP)
            .child(
                div()
                    .debug_selector(move || format!("lineup-health-value-{}-{}", slot.0, current))
                    .text_role(TextRole::Note)
                    .text_color(cx.theme().muted_foreground)
                    .child(format!("{} HP", Count(u64::from(current)))),
            )
            .child(bar),
    )
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "GPUI layout ratios are float32"
)]
fn health_fill(
    slot: LobbyPlayerSlot,
    health: Health,
    rule: Option<LowHealthRule>,
    emphasis: Emphasis,
) -> Option<Div> {
    let maximum = health.maximum?.get();
    let fraction = f64::from(health.current.min(maximum)) / f64::from(maximum);
    Some(
        div()
            .debug_selector(move || format!("lineup-health-fill-{}", slot.0))
            .w(relative(fraction as f32))
            .h_full()
            .bg(emphasis.color(HealthColors::new().tint(HealthLevel::new(health, rule)))),
    )
}
