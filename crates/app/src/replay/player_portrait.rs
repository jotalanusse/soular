#[cfg(test)]
mod tests;

use gpui_kit::Div;

use soular_analysis::{HeroFrame, HeroLife};
use soular_game_data::{HeroArt, LowHealthRule};
use soular_ids::HeroId;

use super::model::health::HealthLevel;
use super::selection::Emphasis;
use crate::artwork::{PortraitArtwork, hero_card, portrait};

const GLOAT_KILL_STREAK: i32 = 3;

#[derive(Default, Clone, Copy)]
pub(super) struct PlayerPortraits {
    pub(super) low_health: Option<LowHealthRule>,
    icon: Option<&'static PortraitArtwork>,
    normal: Option<&'static PortraitArtwork>,
    critical: Option<&'static PortraitArtwork>,
    gloat: Option<&'static PortraitArtwork>,
}

impl PlayerPortraits {
    pub(super) fn new(hero: HeroId, low_health: Option<LowHealthRule>) -> Self {
        Self {
            low_health,
            icon: portrait(hero, HeroArt::SmallPortrait),
            normal: hero_card(hero),
            critical: portrait(hero, HeroArt::CriticalCard),
            gloat: portrait(hero, HeroArt::GloatCard),
        }
    }

    fn variant(self, frame: Option<HeroFrame>) -> Option<&'static PortraitArtwork> {
        let frame = frame?;
        if frame.life != HeroLife::Alive {
            None
        } else if HealthLevel::new(frame.spectator_health, self.low_health) == HealthLevel::Critical
        {
            self.critical
        } else if frame.kill_streak >= GLOAT_KILL_STREAK {
            self.gloat
        } else {
            None
        }
    }

    pub(super) fn card(self, frame: Option<HeroFrame>) -> Option<&'static PortraitArtwork> {
        self.variant(frame).or(self.normal)
    }

    pub(super) fn icon(self, scope: &'static str, name: &str, emphasis: Emphasis) -> Div {
        crate::hero_portrait::hero_icon(
            self.icon,
            scope,
            name,
            crate::theme::size::PORTRAIT,
            emphasis.tone(),
        )
    }
}
