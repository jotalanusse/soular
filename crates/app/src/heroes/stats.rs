use gpui_kit::SharedString;
use soular_game_data::{Gameplay, Hero, StartingStat, Weapon};
use soular_ids::HeroId;

use crate::format::{Decimal, MAX_DECIMALS, OrMissing};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Category {
    Gun,
    Spirit,
    Vitality,
}

impl Category {
    pub(super) const ALL: [Self; 3] = [Self::Gun, Self::Spirit, Self::Vitality];

    pub(super) const fn label(self) -> &'static str {
        match self {
            Self::Gun => "Gun",
            Self::Spirit => "Spirit",
            Self::Vitality => "Vitality",
        }
    }

    fn stats(self) -> &'static [Stat] {
        const GUN: &[Stat] = &[
            Stat::weapon("Bullet damage", Weapon::bullet_damage),
            Stat::weapon("Magazine", |weapon| weapon.clip_size().map(f64::from)),
            Stat::weapon("Cycle (s)", Weapon::cycle_time_seconds),
            Stat::weapon("Reload (s)", |weapon| {
                weapon.primary_field("m_reloadDuration")?.as_number()
            }),
        ];
        const SPIRIT: &[Stat] = &[
            Stat::starting("Range (×)", StartingStat::TECH_RANGE),
            Stat::starting("Duration (×)", StartingStat::TECH_DURATION),
            Stat::starting(
                "Lifesteal (×)",
                StartingStat::SPIRIT_LIFESTEAL_EFFECTIVENESS,
            ),
            Stat::starting("Resist (%)", StartingStat::TECH_ARMOR_DAMAGE_REDUCTION),
        ];
        const VITALITY: &[Stat] = &[
            Stat::starting("Starting health", StartingStat::MAX_HEALTH),
            Stat::starting("Health regen (HP/s)", StartingStat::BASE_HEALTH_REGEN),
            Stat::starting("Stamina", StartingStat::STAMINA),
            Stat::starting("Stamina regen (/s)", StartingStat::STAMINA_REGEN_PER_SECOND),
        ];
        match self {
            Self::Gun => GUN,
            Self::Spirit => SPIRIT,
            Self::Vitality => VITALITY,
        }
    }
}

pub(super) struct HeroStats {
    pub(super) id: HeroId,
    pub(super) name: &'static str,
    pub(super) portrait: Option<&'static crate::artwork::PortraitArtwork>,
    pub(super) groups: [Vec<StatValue>; 3],
}

pub(super) struct StatValue {
    pub(super) label: &'static str,
    pub(super) value: SharedString,
}

struct Stat {
    label: &'static str,
    source: StatSource,
}

impl Stat {
    const fn starting(label: &'static str, stat: StartingStat) -> Self {
        Self {
            label,
            source: StatSource::StartingStat(stat),
        }
    }

    const fn weapon(label: &'static str, read: fn(&Weapon) -> Option<f64>) -> Self {
        Self {
            label,
            source: StatSource::PrimaryWeapon(read),
        }
    }

    fn display(&self, hero: &Hero, weapon: Option<&Weapon>) -> SharedString {
        let decimals = match self.source {
            StatSource::StartingStat(StartingStat::MAX_HEALTH | StartingStat::STAMINA) => 0,
            StatSource::StartingStat(_) | StatSource::PrimaryWeapon(_) => MAX_DECIMALS,
        };
        OrMissing(
            self.value(hero, weapon)
                .map(|value| Decimal { value, decimals }),
        )
        .to_string()
        .into()
    }

    fn value(&self, hero: &Hero, weapon: Option<&Weapon>) -> Option<f64> {
        match self.source {
            StatSource::StartingStat(stat) => hero.starting_stat(stat.source_name())?.as_number(),
            StatSource::PrimaryWeapon(read) => read(weapon?),
        }
    }
}

enum StatSource {
    StartingStat(StartingStat),
    PrimaryWeapon(fn(&Weapon) -> Option<f64>),
}

pub(super) fn roster(catalog: &Gameplay) -> Vec<HeroStats> {
    let mut roster = catalog
        .released_heroes()
        .filter_map(|hero| {
            let name = hero.name_english().filter(|name| !name.trim().is_empty())?;
            let weapon = catalog.primary_weapon(hero.id());
            Some(HeroStats {
                id: hero.id(),
                name,
                portrait: crate::artwork::hero_card(hero.id()),
                groups: Category::ALL.map(|category| {
                    category
                        .stats()
                        .iter()
                        .map(|stat| StatValue {
                            label: stat.label,
                            value: stat.display(hero, weapon),
                        })
                        .collect()
                }),
            })
        })
        .collect::<Vec<_>>();
    roster.sort_unstable_by(|left, right| {
        left.name
            .bytes()
            .map(|byte| byte.to_ascii_lowercase())
            .cmp(right.name.bytes().map(|byte| byte.to_ascii_lowercase()))
            .then_with(|| left.id.cmp(&right.id))
    });
    roster
}
