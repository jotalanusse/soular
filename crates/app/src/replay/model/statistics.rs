mod cohesion;
mod description;
mod history;
mod measurement;
mod rate;
mod team_series;
#[cfg(test)]
pub(in crate::replay) mod tests;
mod window;

use gpui_kit::{SharedString, component::select::SelectItem};
use soular_analysis::{LobbyPlayerSlot, MatchTeam, PlayerMetric};

pub(in crate::replay) use history::Statistics;
pub(crate) use measurement::{Measurement, Period};
pub(in crate::replay) use rate::Rate;
pub(super) use window::WindowClock;

pub(in crate::replay) const COHESION_SCALE: u32 = 1_000_000;

const MILLIMETERS_PER_METER: u32 = 1_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::replay) enum Scope {
    Team(MatchTeam),
    Player(LobbyPlayerSlot),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Statistic {
    NetWorth,
    HeroDamage,
    HeroHealing,
    ObjectiveDamage,
    LastHits,
    DistanceTraveled,
    TeamCohesion,
    Kills,
    Deaths,
    Assists,
    LightMeleeHits,
    HeavyMeleeHits,
    MeleeParries,
    TimesParried,
    ParryRate,
    BagSouls,
    CurrentHealth,
    MaximumHealth,
    GoldenStatueBuffs,
    BridgeBuffs,
    Rejuvenators,
    RiftsWon,
}

impl Statistic {
    pub(crate) const ALL: &[Self] = &[
        Self::NetWorth,
        Self::HeroDamage,
        Self::HeroHealing,
        Self::ObjectiveDamage,
        Self::LastHits,
        Self::DistanceTraveled,
        Self::TeamCohesion,
        Self::Kills,
        Self::Deaths,
        Self::Assists,
        Self::LightMeleeHits,
        Self::HeavyMeleeHits,
        Self::MeleeParries,
        Self::TimesParried,
        Self::ParryRate,
        Self::BagSouls,
        Self::CurrentHealth,
        Self::MaximumHealth,
        Self::GoldenStatueBuffs,
        Self::BridgeBuffs,
        Self::Rejuvenators,
        Self::RiftsWon,
    ];

    pub(crate) const fn key(self) -> &'static str {
        match self {
            Self::NetWorth => "net_worth",
            Self::HeroDamage => "hero_damage",
            Self::HeroHealing => "hero_healing",
            Self::ObjectiveDamage => "objective_damage",
            Self::LastHits => "last_hits",
            Self::DistanceTraveled => "distance_traveled",
            Self::TeamCohesion => "team_cohesion",
            Self::Kills => "kills",
            Self::Deaths => "deaths",
            Self::Assists => "assists",
            Self::LightMeleeHits => "light_melee_hits",
            Self::HeavyMeleeHits => "heavy_melee_hits",
            Self::MeleeParries => "melee_parries",
            Self::TimesParried => "times_parried",
            Self::ParryRate => "parry_rate",
            Self::BagSouls => "bag_souls",
            Self::CurrentHealth => "current_health",
            Self::MaximumHealth => "maximum_health",
            Self::GoldenStatueBuffs => "golden_statue_buffs",
            Self::BridgeBuffs => "bridge_buffs",
            Self::Rejuvenators => "rejuvenators",
            Self::RiftsWon => "rifts_won",
        }
    }

    pub(in crate::replay) fn available_for(scope: Attribution) -> Vec<Self> {
        Self::ALL
            .iter()
            .copied()
            .filter(|statistic| match scope {
                Attribution::Team => true,
                Attribution::Player => statistic.attribution() == Attribution::Player,
            })
            .collect()
    }

    pub(crate) const fn label(self) -> &'static str {
        self.definition().label
    }

    pub(in crate::replay) const fn attribution(self) -> Attribution {
        match self.definition().source {
            Source::TeamEvent | Source::Cohesion => Attribution::Team,
            Source::Economy
            | Source::Movement
            | Source::PublishedTotal
            | Source::PlayerMetric(_)
            | Source::Rate
            | Source::Gauge
            | Source::Pickup => Attribution::Player,
        }
    }

    pub(in crate::replay) const fn shape(self) -> LineShape {
        self.definition().shape
    }

    pub(in crate::replay) const fn unit(self) -> Unit {
        self.definition().unit
    }

    const fn definition(self) -> Definition {
        use LineShape::{Continuous, Step};
        use Source::{Cohesion, PublishedTotal};
        use Unit::Count;
        let (label, unit, source, shape) = match self {
            Self::NetWorth => ("Soul net worth", Unit::Souls, Source::Economy, Continuous),
            Self::HeroDamage => ("Hero damage", Unit::Damage, PublishedTotal, Continuous),
            Self::HeroHealing => ("Hero healing", Unit::Healing, PublishedTotal, Continuous),
            Self::ObjectiveDamage => ("Objective damage", Unit::Damage, PublishedTotal, Continuous),
            Self::LastHits => (
                "Last hits",
                Count("last hit", "last hits"),
                PublishedTotal,
                Continuous,
            ),
            Self::DistanceTraveled => (
                "Distance traveled (m)",
                Unit::Meters,
                Source::Movement,
                Continuous,
            ),
            Self::TeamCohesion => ("Team cohesion", Unit::Cohesion, Cohesion, Continuous),
            Self::Kills => (
                "Hero kills",
                Count("kill", "kills"),
                Source::PlayerMetric(PlayerMetric::Kills),
                Step,
            ),
            Self::Deaths => (
                "Deaths",
                Count("death", "deaths"),
                Source::PlayerMetric(PlayerMetric::Deaths),
                Step,
            ),
            Self::Assists => (
                "Assists",
                Count("assist", "assists"),
                Source::PlayerMetric(PlayerMetric::Assists),
                Step,
            ),
            Self::LightMeleeHits => (
                "Light melee hits",
                Count("light melee hit", "light melee hits"),
                Source::PlayerMetric(PlayerMetric::LightMeleeHits),
                Step,
            ),
            Self::HeavyMeleeHits => (
                "Heavy melee hits",
                Count("heavy melee hit", "heavy melee hits"),
                Source::PlayerMetric(PlayerMetric::HeavyMeleeHits),
                Step,
            ),
            Self::MeleeParries => (
                "Melee parries",
                Count("parry", "parries"),
                Source::PlayerMetric(PlayerMetric::MeleeParries),
                Step,
            ),
            Self::TimesParried => (
                "Times parried",
                Count("time parried", "times parried"),
                Source::PlayerMetric(PlayerMetric::TimesParried),
                Step,
            ),
            Self::ParryRate => ("Melee parry %", Unit::Percent, Source::Rate, Step),
            Self::BagSouls => (
                "Souls picked up from bags",
                Unit::Souls,
                Source::Pickup,
                Step,
            ),
            Self::CurrentHealth => ("Current health", Unit::Health, Source::Gauge, Continuous),
            Self::MaximumHealth => ("Maximum health", Unit::Health, Source::Gauge, Continuous),
            Self::GoldenStatueBuffs => (
                "Golden statue buffs collected",
                Count("buff", "buffs"),
                Source::PlayerMetric(PlayerMetric::GoldenStatueBuffs),
                Step,
            ),
            Self::BridgeBuffs => (
                "Bridge buffs collected",
                Count("buff", "buffs"),
                Source::Pickup,
                Step,
            ),
            Self::Rejuvenators => (
                "Rejuvenators claimed",
                Count("Rejuvenator", "Rejuvenators"),
                Source::Pickup,
                Step,
            ),
            Self::RiftsWon => ("Rifts won", Count("Rift", "Rifts"), Source::TeamEvent, Step),
        };
        Definition {
            label,
            unit,
            source,
            shape,
        }
    }
}

impl SelectItem for Statistic {
    type Value = Self;

    fn title(&self) -> SharedString {
        self.label().into()
    }

    fn value(&self) -> &Self::Value {
        self
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::replay) enum Attribution {
    Player,
    Team,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::replay) enum LineShape {
    Step,
    Continuous,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::replay) enum Unit {
    Souls,
    Damage,
    Healing,
    Health,
    Meters,
    Cohesion,
    Percent,
    Count(&'static str, &'static str),
}

impl Unit {
    pub(in crate::replay) fn display_amount(self, value: u64) -> u64 {
        if matches!(self, Self::Meters) {
            let scale = u64::from(MILLIMETERS_PER_METER);
            value.saturating_add(scale / 2) / scale
        } else {
            value
        }
    }
}

struct Definition {
    label: &'static str,
    unit: Unit,
    source: Source,
    shape: LineShape,
}

enum Source {
    Economy,
    Movement,
    Cohesion,
    PublishedTotal,
    PlayerMetric(PlayerMetric),
    Rate,
    Gauge,
    Pickup,
    TeamEvent,
}
