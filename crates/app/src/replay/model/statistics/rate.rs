use std::iter::Sum;

use crate::format::Percent;
use crate::replay::model::step_history::StepHistory;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(in crate::replay) struct Rate {
    pub(super) successes: u64,
    pub(super) attempts: u64,
}

impl Rate {
    const FULL_SCALE: u64 = 10_000;

    pub(in crate::replay) fn basis_points(self) -> Option<u64> {
        if self.attempts == 0 || self.successes > self.attempts {
            return None;
        }
        Some((self.successes * Self::FULL_SCALE + self.attempts / 2) / self.attempts)
    }

    pub(in crate::replay) fn display(points: u64) -> Percent {
        Percent {
            percent: u32::try_from(points).map_or(f64::NAN, f64::from) / 100.,
            decimals: 2,
        }
    }
}

impl Sum for Rate {
    fn sum<I: Iterator<Item = Self>>(values: I) -> Self {
        values.fold(Self::default(), |sum, value| Self {
            successes: sum.successes + value.successes,
            attempts: sum.attempts + value.attempts,
        })
    }
}

impl StepHistory<Rate> {
    pub(super) fn percentages(&self) -> StepHistory<u64> {
        let mut values = StepHistory::new();
        for sample in &self.samples {
            values.record(sample.tick, sample.value.and_then(Rate::basis_points));
        }
        values
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn team_rates_pool_attempts_and_distinguish_zero_from_no_attempts() {
        let one = Rate {
            successes: 1,
            attempts: 1,
        };
        let nine = Rate {
            successes: 0,
            attempts: 9,
        };
        assert_eq!(Rate::default().basis_points(), None);
        assert_eq!(nine.basis_points(), Some(0));
        assert_eq!(
            [one, nine].into_iter().sum::<Rate>().basis_points(),
            Some(1000)
        );
        assert_eq!(
            Rate {
                successes: 2,
                attempts: 3
            }
            .basis_points(),
            Some(6667)
        );
    }
}
