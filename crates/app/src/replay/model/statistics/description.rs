use super::Statistic;

impl Statistic {
    pub(in crate::replay) const fn description(self) -> &'static str {
        match self {
            Self::NetWorth => {
                "The value of the souls a hero holds and has already spent. Buying an item moves souls from one balance to the other, so the purchase alone leaves net worth unchanged."
            }
            Self::HeroDamage => {
                "Damage the game credits to a player against enemy heroes. The total changes when the game reports an updated score, which can arrive after the hit."
            }
            Self::HeroHealing => {
                "Health the game credits a player for restoring to heroes. Soular reads the healing score directly. A rise in a hero’s health alone cannot identify the healer."
            }
            Self::ObjectiveDamage => {
                "Damage the game credits a player for dealing to objectives. The total can rise even if someone else lands the final blow."
            }
            Self::LastHits => {
                "Finishing blows credited to the hero in the game’s last-hit counter. Each new reading replaces the previous total, regardless of the souls earned."
            }
            Self::DistanceTraveled => {
                "The length of a hero’s path through the map in meters, including vertical movement. Soular adds the distances between consecutive positions and skips gaps such as teleports and respawns."
            }
            Self::TeamCohesion => {
                "How closely the selected living heroes group together, from 0 to 100. An average distance of 50 meters from their shared center, including height, scores 50. Gaps indicate missing observations or fewer than two living heroes."
            }
            Self::Kills => {
                "Enemy hero kills credited to the player. A kill counts when the game updates that player’s kill score, which can follow the death event."
            }
            Self::Deaths => {
                "Each recorded death of this hero counts once, even when the game credits no player with the kill."
            }
            Self::Assists => {
                "Hero kills the game credits the player with helping to secure. Soular counts each increase in the player’s assist score."
            }
            Self::LightMeleeHits => {
                "Enemy heroes struck directly by a light melee attack. Each hero hit counts once per contact, even when the hit deals no damage. Parries and extra damage from items are excluded."
            }
            Self::HeavyMeleeHits => {
                "Enemy heroes struck directly by a heavy melee attack, including airborne strikes. A single swing that hits two heroes counts twice. Parries and extra damage from items are excluded."
            }
            Self::MeleeParries => {
                "Enemy light and heavy melee attacks this hero stopped with a parry. Each attacker stopped counts separately. Ability counters and missed attacks are excluded."
            }
            Self::TimesParried => {
                "This hero’s light and heavy melee attacks that an enemy hero parried. The attacking hero receives this count and the defender earns a melee parry."
            }
            Self::ParryRate => {
                "The share of incoming light and heavy melee contacts this hero parried. The total includes attacks that landed or were parried. Misses and ability counters are excluded. Without a qualifying contact the percentage is unavailable."
            }
            Self::BagSouls => {
                "Souls recovered from soul bags. Each pickup adds the number of souls in the bag when the replay identifies both the player and the amount."
            }
            Self::CurrentHealth => {
                "The hero’s remaining HP at the selected moment, using the health reading the game sends to spectators."
            }
            Self::MaximumHealth => {
                "The hero’s full health capacity at the selected moment. It follows changes to the reported maximum, including increases from items."
            }
            Self::GoldenStatueBuffs => {
                "Every new golden statue buff awarded to the hero counts once, including the same rewards from objectives. Refreshing or removing a buff does not add another."
            }
            Self::BridgeBuffs => {
                "Bridge buffs the hero picked up. Each pickup counts once, regardless of the type of buff or how long it lasted."
            }
            Self::Rejuvenators => {
                "Rejuvenator crystals this hero claimed. A Mid Boss kill or a descending crystal alone awards no credit."
            }
            Self::RiftsWon => {
                "Rifts the team secured. The count rises once when the game reports the winning team. An opening or an unfinished contest earns no credit."
            }
        }
    }
}
