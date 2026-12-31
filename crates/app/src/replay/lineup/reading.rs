use soular_analysis::{
    AbilityCooldown, Health, HeroFrame, HeroLife, ITEM_SLOT_COUNT, InventorySlot,
    SIGNATURE_SLOT_COUNT,
};

use crate::artwork::PortraitArtwork;
use crate::replay::model::countdown_seconds;
use crate::replay::player_portrait::PlayerPortraits;

#[derive(Clone, Copy, PartialEq)]
pub(in crate::replay) struct CardReading {
    pub(super) portrait: Option<&'static PortraitArtwork>,
    pub(super) life: CardLife,
    pub(super) items: [InventorySlot; ITEM_SLOT_COUNT],
    pub(super) cooldowns: [Option<f32>; SIGNATURE_SLOT_COUNT],
}

impl CardReading {
    pub(in crate::replay) fn new(
        portraits: PlayerPortraits,
        frame: Option<HeroFrame>,
        cooldowns: [Option<AbilityCooldown>; SIGNATURE_SLOT_COUNT],
        items: [InventorySlot; ITEM_SLOT_COUNT],
        game_time: f32,
    ) -> Self {
        Self {
            portrait: portraits.card(frame),
            items,
            life: match frame {
                Some(hero) if hero.life == HeroLife::Alive => {
                    CardLife::Alive(hero.spectator_health)
                }
                Some(hero) => {
                    CardLife::Dead(hero.life.respawn_seconds(game_time).map(countdown_seconds))
                }
                None => CardLife::Unavailable,
            },
            cooldowns: cooldowns.map(|timer| {
                timer.map(|value| countdown_seconds(value.remaining_seconds(game_time)))
            }),
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum CardLife {
    Alive(Health),
    Dead(Option<f32>),
    Unavailable,
}
