use std::num::NonZeroU32;

use soular_ids::{GameVersion, HeroId};

use crate::Gameplay;

#[test]
fn native_cutoff_clamps_interpolates_and_includes_equality() -> Result<(), &'static str> {
    let game = Gameplay::from_game_version(GameVersion(6860))
        .ok_or("missing installed reference build")?;
    assert!(game.low_health_rule(HeroId(u32::MAX)).is_none());
    let rule = game.low_health_rule(HeroId(1)).ok_or("missing hero")?;
    for (maximum, last_critical) in [
        (800, 160),
        (1000, 200),
        (1700, 272),
        (1875, 281),
        (2750, 275),
        (4000, 400),
    ] {
        let maximum = NonZeroU32::new(maximum).ok_or("zero fixture maximum")?;
        assert!(
            rule.is_critical(last_critical, maximum),
            "{last_critical}/{maximum}"
        );
        assert!(
            !rule.is_critical(last_critical + 1, maximum),
            "{}/{maximum}",
            last_critical + 1
        );
    }
    Ok(())
}
