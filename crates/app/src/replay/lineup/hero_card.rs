use std::cell::Cell;

use gpui_kit::base::Toggle;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{
    App, Context, Div, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Pixels,
    Render, Styled, WeakEntity, Window, div,
};

use soular_analysis::{GameVersion, LobbyPlayerSlot, SIGNATURE_SLOT_COUNT};

use super::ability_tile::AbilityTile;
use super::inventory_grid::InventoryGrid;
use super::layout::{INVENTORY_ROWS, span};
use super::player_header::PlayerHeader;
use super::tile;
use crate::artwork::signature_ability_artwork;
use crate::replay::dashboard::Dashboard;
use crate::replay::model::NamedPlayer;
use crate::theme::border::HAIRLINE;
use crate::theme::space::ITEM_GAP;

pub(super) struct HeroCard {
    pub(super) index: usize,
    pub(super) tile_size: Cell<Pixels>,
    #[cfg(any(test, feature = "frame-bench"))]
    pub(super) draws: usize,
    owner: WeakEntity<Dashboard>,
    accent: Hsla,
    slot: LobbyPlayerSlot,
    header: PlayerHeader,
    abilities: [Option<AbilityTile>; SIGNATURE_SLOT_COUNT],
    items: InventoryGrid,
}

impl HeroCard {
    pub(super) fn new(
        index: usize,
        player: &NamedPlayer,
        game_version: GameVersion,
        owner: WeakEntity<Dashboard>,
    ) -> Self {
        let hero = player.hero;
        Self {
            index,
            owner,
            tile_size: Cell::default(),
            #[cfg(any(test, feature = "frame-bench"))]
            draws: 0,
            accent: crate::theme::color::team(player.player.team).accent,
            slot: player.player.lobby_player_slot,
            header: PlayerHeader::new(player),
            abilities: hero
                .and_then(|hero| signature_ability_artwork(game_version, hero.id()))
                .map_or([None; SIGNATURE_SLOT_COUNT], |abilities| {
                    abilities
                        .each_ref()
                        .map(|ability| ability.as_ref().map(AbilityTile::new))
                }),
            items: InventoryGrid::new(game_version),
        }
    }

    pub(super) fn height(side: Pixels, cx: &App) -> Pixels {
        let gap = ITEM_GAP.to_pixels(cx.theme().font_size);
        let content = crate::theme::size::LINEUP_PORTRAIT_HEIGHT
            + side
            + HAIRLINE
            + span(INVENTORY_ROWS, side, gap);
        let padding = (gap + HAIRLINE) * 2.;
        content + padding + gap * 3.
    }

    fn ability_row(
        &self,
        cooldowns: [Option<f32>; SIGNATURE_SLOT_COUNT],
        style: tile::TileStyle,
        cx: &App,
    ) -> Div {
        tile::grid(style.side, 1, cx).children(
            self.abilities
                .iter()
                .copied()
                .zip(cooldowns)
                .enumerate()
                .map(|(index, (tile, cooldown))| {
                    div().children(
                        tile.map(|tile| tile.render(self.slot, index + 1, cooldown, style, cx)),
                    )
                }),
        )
    }
}

impl Render for HeroCard {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(owner) = self.owner.upgrade() else {
            return div();
        };
        #[cfg(any(test, feature = "frame-bench"))]
        {
            self.draws += 1;
        }
        let state = owner.read(cx).lineup_state();
        let tile_size = self.tile_size.get();
        let accent = self.accent;
        let theme = cx.theme();
        let slot = self.slot;
        let card = state.snapshot.players[self.index].card;
        let selection = state.selection;
        let emphasis = selection.emphasis(slot);
        let style = tile::TileStyle {
            side: tile_size,
            tone: emphasis.tone(),
        };
        let dashboard = self.owner.clone();
        let toggle = Toggle::new(("lineup-player", slot.0))
            .debug_selector(move || format!("lineup-player-{}", slot.0))
            .pressed(selection.picked(slot))
            .styles(|styles| styles.pressed(|style| style.border_color(accent)))
            .on_change(move |_, _, _, app| {
                let _ = dashboard.update(app, |view, cx| view.toggle_hero(slot, cx));
            })
            .flex()
            .flex_col()
            .items_center()
            .justify_start()
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .p(ITEM_GAP)
            .gap(ITEM_GAP)
            .border(HAIRLINE)
            .border_color(theme.border)
            .rounded(theme.radius_lg)
            .bg(theme.secondary)
            .text_color(theme.foreground)
            .cursor_pointer()
            .tab_stop(false)
            .opacity(emphasis.opacity())
            .child(self.header.render(slot, card, emphasis, cx))
            .child(self.ability_row(card.cooldowns, style, cx))
            .child(
                div()
                    .debug_selector(move || format!("lineup-equipment-divider-{}", slot.0))
                    .w(tile::grid_width(tile_size, cx))
                    .h(HAIRLINE)
                    .bg(theme.border),
            )
            .child(self.items.render(slot, card.items, style, cx));
        div()
            .size_full()
            .flex()
            .flex_col()
            .min_w_0()
            .rounded(theme.radius_lg)
            .child(toggle)
    }
}
