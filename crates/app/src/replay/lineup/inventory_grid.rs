use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon};
use gpui_kit::{App, Div, InteractiveElement as _, ParentElement as _, Stateful, Styled as _};
use soular_analysis::{GameVersion, ITEM_SLOT_COUNT, InventorySlot, LobbyPlayerSlot};

use super::layout::INVENTORY_ROWS;
use super::tile;
use crate::artwork::{ShopItemImage, shop_item_images};
use crate::theme::size::INLINE_ICON;

pub(super) struct InventoryGrid {
    images: &'static [ShopItemImage],
}

impl InventoryGrid {
    pub(super) fn new(build: GameVersion) -> Self {
        Self {
            images: shop_item_images(build),
        }
    }

    pub(super) fn render(
        &self,
        player: LobbyPlayerSlot,
        slots: [InventorySlot; ITEM_SLOT_COUNT],
        style: tile::TileStyle,
        cx: &App,
    ) -> Div {
        tile::grid(style.side, INVENTORY_ROWS, cx).children(
            slots
                .into_iter()
                .enumerate()
                .map(|(index, slot)| self.tile(player, index, slot, style, cx)),
        )
    }

    fn tile(
        &self,
        player: LobbyPlayerSlot,
        index: usize,
        slot: InventorySlot,
        style: tile::TileStyle,
        cx: &App,
    ) -> Stateful<Div> {
        let frame = |key: &'static str, name| {
            tile::frame((key, index), name, cx)
                .debug_selector(move || format!("lineup-item-{}-{index}", player.0))
                .text_color(cx.theme().muted_foreground)
        };
        if let InventorySlot::Item(id) = slot
            && let Ok(image_index) = self.images.binary_search_by_key(&id, |item| item.id)
        {
            let image = &self.images[image_index];
            return frame(&image.definition, image.name_english.as_deref()).child(
                tile::artwork(image.path, style.side, style.tone, cx)
                    .debug_selector(move || format!("lineup-item-image-{}-{}", player.0, image.id)),
            );
        }
        let tile = frame("lineup-item", None);
        match slot {
            InventorySlot::Locked => tile.child(Icon::new(IconName::Lock).size(INLINE_ICON)),
            InventorySlot::Empty => tile,
            InventorySlot::Unavailable => tile.child("·"),
            InventorySlot::Item(_) => tile.child("?"),
        }
    }
}
