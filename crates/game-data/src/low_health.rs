#[cfg(all(test, feature = "generated"))]
mod tests;

use std::num::NonZeroU32;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LowHealthRule {
    pub min_health: f32,
    pub max_health: f32,
    pub fraction_at_min: f32,
    pub fraction_at_max: f32,
}

impl LowHealthRule {
    #[expect(
        clippy::cast_precision_loss,
        reason = "the spectator HUD converts both health integers to float32"
    )]
    pub fn is_critical(self, current: u32, maximum: NonZeroU32) -> bool {
        let maximum = maximum.get() as f32;
        let progress =
            ((maximum - self.min_health) / (self.max_health - self.min_health)).clamp(0., 1.);
        let threshold =
            self.fraction_at_min + progress * (self.fraction_at_max - self.fraction_at_min);
        current as f32 / maximum <= threshold
    }
}
