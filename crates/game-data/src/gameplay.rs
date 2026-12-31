use soular_ids::{GameVersion, HeroId, Sha256};

use crate::{AbilityKind, ItemTier, LowHealthRule, ScaleCoefficients, SingleStatScaling};

include!(concat!(env!("OUT_DIR"), "/gameplay.rs"));

/// The `EStatsType` names of the starting stats that [`Hero`]'s getters read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StartingStat(&'static str);

impl StartingStat {
    pub const MAX_HEALTH: Self = Self("EMaxHealth");
    pub const BASE_HEALTH_REGEN: Self = Self("EBaseHealthRegen");
    pub const STAMINA: Self = Self("EStamina");
    pub const STAMINA_REGEN_PER_SECOND: Self = Self("EStaminaRegenPerSecond");
    pub const TECH_RANGE: Self = Self("ETechRange");
    pub const TECH_DURATION: Self = Self("ETechDuration");
    pub const TECH_ARMOR_DAMAGE_REDUCTION: Self = Self("ETechArmorDamageReduction");
    pub const SPIRIT_LIFESTEAL_EFFECTIVENESS: Self = Self("EHeroSpiritLifestealEffectiveness");

    pub const fn source_name(self) -> &'static str {
        self.0
    }
}

/// Authored definitions for one exact game version.
#[derive(Debug)]
pub struct Gameplay {
    game_version: GameVersion,
    set: &'static Set,
    source: GameplaySource,
}

impl Gameplay {
    pub fn from_game_version(game_version: GameVersion) -> Option<&'static Self> {
        let position = GAME_VERSIONS
            .binary_search_by_key(&game_version, |gameplay| gameplay.game_version)
            .ok()?;
        GAME_VERSIONS.get(position)
    }

    pub fn game_versions() -> impl Iterator<Item = GameVersion> {
        GAME_VERSIONS.iter().map(Self::game_version)
    }

    pub fn game_version(&self) -> GameVersion {
        self.game_version
    }

    pub fn source(&self) -> &GameplaySource {
        &self.source
    }

    pub fn low_health_rule(&self, id: HeroId) -> Option<LowHealthRule> {
        Some(
            self.hero(id)?
                .low_health_override
                .unwrap_or(self.set.low_health),
        )
    }

    pub fn heroes(&self) -> impl Iterator<Item = &'static Hero> {
        self.set.heroes.iter().copied()
    }

    /// Heroes marked released in the game version's authored roster.
    pub fn released_heroes(&self) -> impl Iterator<Item = &'static Hero> {
        self.set
            .released_heroes
            .iter()
            .filter_map(|&id| self.hero(id))
    }

    pub fn definitions(&self) -> impl Iterator<Item = &'static Definition> {
        self.set.definitions.iter().copied()
    }

    pub fn weapons(&self) -> impl Iterator<Item = &'static Weapon> {
        self.set.weapons.iter().copied()
    }

    pub fn hero(&self, id: HeroId) -> Option<&'static Hero> {
        let position = self
            .set
            .heroes
            .binary_search_by_key(&id, |hero| hero.id)
            .ok()?;
        self.set.heroes.get(position).copied()
    }

    pub fn definition(&self, name: DefinitionName<'_>) -> Option<&'static Definition> {
        let position = self
            .set
            .definitions
            .binary_search_by_key(&name, |definition| definition.name)
            .ok()?;
        self.set.definitions.get(position).copied()
    }

    pub fn weapon(&self, name: DefinitionName<'_>) -> Option<&'static Weapon> {
        let position = self
            .set
            .weapons
            .binary_search_by_key(&name, |weapon| weapon.name)
            .ok()?;
        self.set.weapons.get(position).copied()
    }

    pub fn primary_weapon(&self, id: HeroId) -> Option<&'static Weapon> {
        self.weapon(self.hero(id)?.primary_weapon_name()?)
    }
}

#[derive(Debug)]
pub struct GameplaySource {
    pub revision: u32,
    pub content_manifest_id: &'static str,
    pub library_manifest_id: &'static str,
    pub heroes_resource_sha256: Sha256,
    pub abilities_resource_sha256: Sha256,
}

#[derive(Debug)]
pub struct Hero {
    low_health_override: Option<LowHealthRule>,
    id: HeroId,
    name: &'static str,
    name_english: Option<&'static str>,
    primary_weapon: Option<DefinitionName<'static>>,
    starting_stats: &'static [(&'static str, AuthoredValue)],
}

impl Hero {
    pub fn id(&self) -> HeroId {
        self.id
    }

    pub fn name(&self) -> &'static str {
        self.name
    }

    pub fn name_english(&self) -> Option<&'static str> {
        self.name_english
    }

    pub fn primary_weapon_name(&self) -> Option<DefinitionName<'static>> {
        self.primary_weapon
    }

    pub fn starting_stats(&self) -> impl Iterator<Item = (&'static str, AuthoredValue)> {
        self.starting_stats.iter().copied()
    }

    pub fn starting_stat(&self, name: &str) -> Option<AuthoredValue> {
        field(self.starting_stats, name)
    }
}

/// A weapon bound as the primary weapon of a hero in the catalog.
#[derive(Debug)]
pub struct Weapon {
    name: DefinitionName<'static>,
    primary_profile: Option<&'static [(&'static str, AuthoredValue)]>,
}

impl Weapon {
    pub fn name(&self) -> DefinitionName<'static> {
        self.name
    }

    pub fn primary_profile(&self) -> Option<&'static [(&'static str, AuthoredValue)]> {
        self.primary_profile
    }

    pub fn primary_field(&self, name: &str) -> Option<AuthoredValue> {
        field(self.primary_profile?, name)
    }

    pub fn bullet_damage(&self) -> Option<f64> {
        self.primary_field("m_flBulletDamage")?.as_number()
    }

    pub fn cycle_time_seconds(&self) -> Option<f64> {
        self.primary_field("m_flCycleTime")?.as_number()
    }

    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the authored value is checked for an exact u32 representation"
    )]
    pub fn clip_size(&self) -> Option<u32> {
        let number = self.primary_field("m_iClipSize")?.as_number()?;
        (number.fract() == 0.0 && (0.0..=f64::from(u32::MAX)).contains(&number))
            .then_some(number as u32)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DefinitionName<'source>(&'source str);

impl<'source> DefinitionName<'source> {
    pub const fn new(name: &'source str) -> Self {
        Self(name)
    }

    pub fn source_name(self) -> &'source str {
        self.0
    }
}

#[derive(Debug)]
pub struct Definition {
    name: DefinitionName<'static>,
    kind: Option<AbilityKind<'static>>,
    item_tier: Option<ItemTier<'static>>,
    properties: &'static [Property],
}

impl Definition {
    pub fn name(&self) -> DefinitionName<'static> {
        self.name
    }

    pub fn kind(&self) -> Option<AbilityKind<'static>> {
        self.kind
    }

    pub fn item_tier(&self) -> Option<ItemTier<'static>> {
        self.item_tier
    }

    pub fn properties(&self) -> impl Iterator<Item = &'static Property> {
        self.properties.iter()
    }

    pub fn property(&self, name: PropertyName<'_>) -> Option<&'static Property> {
        let position = self
            .properties
            .binary_search_by_key(&name, |property| property.name)
            .ok()?;
        self.properties.get(position)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PropertyName<'source>(&'source str);

impl<'source> PropertyName<'source> {
    pub const fn new(name: &'source str) -> Self {
        Self(name)
    }

    pub fn source_name(self) -> &'source str {
        self.0
    }
}

#[derive(Debug)]
pub struct Property {
    name: PropertyName<'static>,
    base: Option<AuthoredValue>,
    street_brawl: Option<AuthoredValue>,
    disabled: Option<AuthoredValue>,
    scaling: Option<AuthoredScaling>,
}

impl Property {
    pub fn name(&self) -> PropertyName<'static> {
        self.name
    }

    pub fn base(&self) -> Option<AuthoredValue> {
        self.base
    }

    pub fn street_brawl(&self) -> Option<AuthoredValue> {
        self.street_brawl
    }

    pub fn disabled(&self) -> Option<AuthoredValue> {
        self.disabled
    }

    pub fn scaling(&self) -> Option<AuthoredScaling> {
        self.scaling
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum AuthoredValue {
    Boolean(bool),
    Number(f64),
    Meters(f64),
    Text(&'static str),
    /// A value of another form, kept only in the stored gameplay data.
    Other,
}

impl AuthoredValue {
    pub fn as_number(self) -> Option<f64> {
        if let Self::Number(number) = self {
            Some(number)
        } else {
            None
        }
    }
}

/// Authored scaling fields for a property.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum AuthoredScaling {
    SingleStat(SingleStatScaling<'static>),
    HealingBoon(ScaleCoefficients),
    HealingSpirit(ScaleCoefficients),
    /// Scaling of another class, whose fields are kept only in the stored gameplay data.
    Other {
        class: Option<&'static str>,
    },
}

#[derive(Debug)]
struct Set {
    low_health: LowHealthRule,
    heroes: &'static [&'static Hero],
    weapons: &'static [&'static Weapon],
    definitions: &'static [&'static Definition],
    released_heroes: &'static [HeroId],
}

fn field(fields: &[(&str, AuthoredValue)], name: &str) -> Option<AuthoredValue> {
    let position = fields.binary_search_by_key(&name, |&(name, _)| name).ok()?;
    fields.get(position).map(|&(_, value)| value)
}

#[cfg(test)]
mod tests {
    use soular_definitions::{GameData, TypeSet, workspace_stores};
    use soular_test_support::TestResult;

    use super::*;

    #[test]
    fn every_enum_value_the_readers_name_is_in_every_stored_type_set() -> TestResult {
        let mut names = Vec::new();
        names.extend(
            [
                StartingStat::MAX_HEALTH,
                StartingStat::BASE_HEALTH_REGEN,
                StartingStat::STAMINA,
                StartingStat::STAMINA_REGEN_PER_SECOND,
                StartingStat::TECH_RANGE,
                StartingStat::TECH_DURATION,
                StartingStat::TECH_ARMOR_DAMAGE_REDUCTION,
                StartingStat::SPIRIT_LIFESTEAL_EFFECTIVENESS,
            ]
            .map(|stat| ("EStatsType", stat.source_name())),
        );
        #[cfg(feature = "extract")]
        names.push(("EHeroDevelopmentState", crate::RELEASED_HERO_STATE));
        let game_data = GameData::from_directory(workspace_stores().root())?;
        for module in &game_data.type_sets {
            let type_set = TypeSet::from_store(&game_data.store, &module.sha256)?;
            for &(enum_name, value_name) in &names {
                let has_value = type_set
                    .enums
                    .iter()
                    .find(|valve_enum| valve_enum.name == enum_name)
                    .is_some_and(|valve_enum| {
                        valve_enum
                            .values
                            .iter()
                            .any(|value| value.name == value_name)
                    });
                assert!(
                    has_value,
                    "{}: {enum_name} has no {value_name}",
                    module.module_name
                );
            }
        }
        Ok(())
    }

    #[test]
    fn the_generated_catalog_keeps_authored_stats_and_exact_weapon_bindings() -> TestResult {
        let previous = Gameplay::from_game_version(GameVersion(6796)).ok_or("missing 6796")?;
        let next = Gameplay::from_game_version(GameVersion(6801)).ok_or("missing 6801")?;
        let name_in = |catalog: &Gameplay| catalog.primary_weapon(HeroId(87)).map(Weapon::name);
        assert_eq!(
            name_in(previous),
            Some(DefinitionName::CITADEL_WEAPON_INFERNO_SET)
        );
        assert_eq!(
            name_in(next),
            Some(DefinitionName::CITADEL_WEAPON_NURSE_SET)
        );

        let latest = Gameplay::from_game_version(GameVersion(6861)).ok_or("missing 6861")?;
        let hero = latest.hero(HeroId(1)).ok_or("missing Infernus")?;
        let weapon = latest
            .primary_weapon(hero.id())
            .ok_or("missing Infernus weapon")?;
        assert_eq!(hero.name_english(), Some("Infernus"));
        assert_eq!(
            hero.starting_stat(StartingStat::MAX_HEALTH.source_name())
                .and_then(AuthoredValue::as_number)
                .map(f64::to_bits),
            Some(830.0_f64.to_bits())
        );
        assert_eq!(
            hero.starting_stat(StartingStat::BASE_HEALTH_REGEN.source_name())
                .and_then(AuthoredValue::as_number)
                .map(f64::to_bits),
            Some(2.0_f64.to_bits())
        );
        assert_eq!(weapon.clip_size(), Some(27));
        assert_eq!(
            weapon.bullet_damage().map(f64::to_bits),
            Some(5.5_f64.to_bits())
        );
        assert_eq!(
            weapon.cycle_time_seconds().map(f64::to_bits),
            Some(0.105_f64.to_bits())
        );

        let test_hero = latest.hero(HeroId(83)).ok_or("missing test hero")?;
        assert_eq!(
            test_hero
                .primary_weapon_name()
                .map(DefinitionName::source_name),
            Some("citadel_weapon_testhero_set"),
        );
        assert!(latest.primary_weapon(test_hero.id()).is_none());
        assert!(Gameplay::from_game_version(GameVersion(0)).is_none());
        Ok(())
    }

    #[test]
    fn the_generated_scaling_variant_follows_the_selected_build() -> TestResult {
        let scaling_in = |version| {
            Gameplay::from_game_version(GameVersion(version))?
                .definition(DefinitionName::UPGRADE_HEALBANE)?
                .property(PropertyName::new("HealOnKill"))?
                .scaling()
        };
        let Some(AuthoredScaling::SingleStat(earlier)) = scaling_in(6821) else {
            return Err("6821 uses single-stat scaling".into());
        };
        let Some(AuthoredScaling::HealingBoon(later)) = scaling_in(6826) else {
            return Err("6826 uses healing-boon scaling".into());
        };
        assert_eq!(earlier.stat, Some("EHealingOutput"));
        assert_eq!(earlier.coefficients.normal, None);
        assert_eq!(earlier.coefficients.street_brawl, None);
        assert_eq!(later.normal.map(f64::to_bits), Some(3.0_f64.to_bits()));
        assert_eq!(later.street_brawl, None);
        Ok(())
    }
}
