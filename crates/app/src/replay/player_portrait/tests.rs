use std::num::NonZeroU32;

use soular_analysis::{Health, HeroFrame, HeroLife};
use soular_test_support::TestResult;

use super::PlayerPortraits;
use crate::artwork::map_image;

#[test]
fn critical_health_takes_priority_and_each_missing_variant_uses_normal_artwork() -> TestResult {
    let portraits = PlayerPortraits::new(
        soular_ids::HeroId(76),
        Some(soular_game_data::LowHealthRule {
            min_health: 1000.,
            max_health: 2750.,
            fraction_at_min: 0.2,
            fraction_at_max: 0.1,
        }),
    );
    let normal = map_image("heroes/hero_necro/card").ok_or("missing card")?;
    let critical = map_image("heroes/hero_necro/critical-card").ok_or("missing critical-card")?;
    let gloat = map_image("heroes/hero_necro/gloat-card").ok_or("missing gloat-card")?;
    let hero = |health, streak| HeroFrame {
        pawn: None,
        spectator_health: Health {
            current: health,
            maximum: NonZeroU32::new(100),
        },
        life: HeroLife::Alive,
        kill_streak: streak,
    };
    let card = |frame| portraits.card(frame).map(|art| art.path);
    assert_eq!(card(None), Some(normal));
    assert_eq!(card(Some(hero(21, 2))), Some(normal));
    assert_eq!(card(Some(hero(21, 3))), Some(gloat));
    assert_eq!(card(Some(hero(20, 3))), Some(critical));
    assert_eq!(
        card(Some(HeroFrame {
            life: HeroLife::Dead { respawn_time: None },
            ..hero(0, 3)
        })),
        Some(normal)
    );
    let no_critical = PlayerPortraits {
        critical: None,
        ..portraits
    };
    let no_gloat = PlayerPortraits {
        gloat: None,
        ..portraits
    };
    assert_eq!(
        no_critical.card(Some(hero(20, 3))).map(|art| art.path),
        Some(normal)
    );
    assert_eq!(
        no_gloat.card(Some(hero(80, 3))).map(|art| art.path),
        Some(normal)
    );
    Ok(())
}
