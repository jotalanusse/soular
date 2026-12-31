use serde::{Deserialize, Serialize};

/// A positive, finite health range with each end's fraction from 0 to 1. Reading
/// a stored rule checks this as [`Self::from_values`] does.
#[derive(Debug, Copy, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "StoredLowHealthRule")]
pub struct GameplayLowHealthRule {
    min_health: f32,
    max_health: f32,
    fraction_at_min: f32,
    fraction_at_max: f32,
}

impl GameplayLowHealthRule {
    pub const FIELDS: [&'static str; 4] = [
        "m_flMinHealthForThreshold",
        "m_flMaxHealthForThreshold",
        "m_flMaxLowHealthPercentage",
        "m_flMinLowHealthPercentage",
    ];

    pub fn from_values(
        [min_health, max_health, fraction_at_min, fraction_at_max]: [f32; 4],
    ) -> Option<Self> {
        (min_health.is_finite()
            && max_health.is_finite()
            && min_health > 0.0
            && min_health < max_health
            && (0.0..=1.0).contains(&fraction_at_min)
            && (0.0..=1.0).contains(&fraction_at_max))
        .then_some(Self {
            min_health,
            max_health,
            fraction_at_min,
            fraction_at_max,
        })
    }

    pub fn values(self) -> [f32; 4] {
        [
            self.min_health,
            self.max_health,
            self.fraction_at_min,
            self.fraction_at_max,
        ]
    }
}

impl TryFrom<StoredLowHealthRule> for GameplayLowHealthRule {
    type Error = InvalidLowHealthRule;

    fn try_from(stored: StoredLowHealthRule) -> Result<Self, Self::Error> {
        let values = [
            stored.min_health,
            stored.max_health,
            stored.fraction_at_min,
            stored.fraction_at_max,
        ];
        Self::from_values(values).ok_or(InvalidLowHealthRule { values })
    }
}

#[derive(Debug, thiserror::Error)]
#[error("the low-health rule {values:?} is not a positive range with fractions from 0 to 1")]
pub struct InvalidLowHealthRule {
    values: [f32; 4],
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredLowHealthRule {
    min_health: f32,
    max_health: f32,
    fraction_at_min: f32,
    fraction_at_max: f32,
}
