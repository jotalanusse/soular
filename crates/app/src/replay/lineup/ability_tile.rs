#[cfg(test)]
mod tests;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{App, Div, InteractiveElement as _, ParentElement as _, Stateful, Styled, div};

use soular_analysis::LobbyPlayerSlot;
use soular_game_data::SignatureAbilityArtwork;

use super::tile;
use crate::artwork::map_image;
use crate::format::Decimal;
use crate::theme::size::ABILITY_ART_INSET;

#[derive(Clone, Copy)]
pub(super) struct AbilityTile {
    name: Option<&'static str>,
    image: Option<&'static str>,
    has_cooldown: bool,
}

impl AbilityTile {
    pub(super) fn new(artwork: &'static SignatureAbilityArtwork) -> Self {
        Self {
            name: artwork.name_english.as_deref(),
            image: artwork.icon.as_deref().and_then(map_image),
            has_cooldown: artwork.has_cooldown,
        }
    }

    pub(super) fn render(
        self,
        player: LobbyPlayerSlot,
        slot: usize,
        remaining: Option<f32>,
        style: tile::TileStyle,
        cx: &App,
    ) -> Stateful<Div> {
        let countdown = remaining.filter(|seconds| *seconds > 0.0).map(|seconds| {
            Decimal {
                value: f64::from(seconds),
                decimals: 0,
            }
            .to_string()
        });
        let is_cooldown_unavailable = self.has_cooldown && remaining.is_none();
        let on_cooldown = countdown.is_some();
        let opacity = if on_cooldown || is_cooldown_unavailable {
            crate::theme::opacity::DIMMED_ARTWORK
        } else {
            1.
        };
        let icon = self.image.map(|path| {
            let tone = if on_cooldown {
                crate::artwork::Tone::Grayscale
            } else {
                style.tone
            };
            tile::artwork(path, style.side - ABILITY_ART_INSET * 2., tone, cx)
                .debug_selector(move || format!("lineup-ability-art-{}-{slot}", player.0))
                .opacity(opacity)
        });
        let text = countdown
            .or_else(|| is_cooldown_unavailable.then(|| "?".to_owned()))
            .or_else(|| self.image.is_none().then(|| slot.to_string()));
        tile::frame(("lineup-ability", slot), self.name, cx)
            .p(ABILITY_ART_INSET)
            .debug_selector(move || format!("lineup-ability-{}-{slot}", player.0))
            .children(icon)
            .children(text.map(|text| {
                div()
                    .when(on_cooldown, |overlay| {
                        overlay
                            .debug_selector(move || format!("lineup-cooldown-{}-{slot}", player.0))
                    })
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(text)
            }))
    }
}
