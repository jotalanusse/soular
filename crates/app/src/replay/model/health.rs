use soular_analysis::Health;
use soular_game_data::LowHealthRule;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::replay) enum HealthLevel {
    Healthy,
    Low,
    Critical,
    Unknown,
}

impl HealthLevel {
    pub(in crate::replay) fn new(health: Health, rule: Option<LowHealthRule>) -> Self {
        let Some(maximum) = health.maximum else {
            return Self::Unknown;
        };
        if rule.is_some_and(|rule| rule.is_critical(health.current, maximum)) {
            Self::Critical
        } else if u64::from(health.current) * 2 < u64::from(maximum.get()) {
            Self::Low
        } else {
            Self::Healthy
        }
    }
}
