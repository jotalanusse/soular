use crate::TestResult;

pub const LOOKBACK_TICKS: u32 = 16;
pub const MAX_PREDICTED_DEATHS: usize = 2;
const MAX_RECORDED_ERROR_UNITS: f32 = 4.0;
const MAX_PREDICTED_ERROR_UNITS: f32 = 0.25;

#[derive(Debug, Clone, Copy)]
pub struct PositionSample {
    pub tick: u32,
    pub position: [f32; 3],
    pub is_alive: bool,
    pub interpolation_frame: u8,
}

#[derive(Debug)]
pub struct DeathPositionCheck {
    pub lookback_ticks: u32,
    pub coordinate_error_units: f32,
    pub prediction_error_units: Option<f32>,
}

impl DeathPositionCheck {
    pub fn compare(tick: u32, expected: [f32; 3], samples: &[PositionSample]) -> TestResult<Self> {
        let mut closest = None;
        for sample in samples {
            let Some(age) = tick
                .checked_sub(sample.tick)
                .filter(|age| *age <= LOOKBACK_TICKS)
            else {
                continue;
            };
            let error = coordinate_error(sample.position, expected)?;
            if closest.is_none_or(|(best, _)| error < best) {
                closest = Some((error, age));
            }
        }
        let (coordinate_error_units, lookback_ticks) =
            closest.ok_or("no position in death window")?;
        let prediction_error_units = if coordinate_error_units > MAX_RECORDED_ERROR_UNITS {
            predict_at_death(tick, samples)
                .map(|point| coordinate_error(point, expected))
                .transpose()?
        } else {
            None
        };
        Ok(Self {
            lookback_ticks,
            coordinate_error_units,
            prediction_error_units,
        })
    }

    pub fn matches(&self) -> bool {
        self.coordinate_error_units <= MAX_RECORDED_ERROR_UNITS
            || self
                .prediction_error_units
                .is_some_and(|error| error <= MAX_PREDICTED_ERROR_UNITS)
    }
}

fn predict_at_death(tick: u32, samples: &[PositionSample]) -> Option<[f32; 3]> {
    let at = |tick| samples.iter().rev().find(|sample| sample.tick == tick);
    let first = at(tick.checked_sub(2)?)?;
    let last = at(tick.checked_sub(1)?)?;
    let death = at(tick)?;
    if !first.is_alive
        || !last.is_alive
        || death.is_alive
        || first.interpolation_frame != last.interpolation_frame
        || last.interpolation_frame != death.interpolation_frame
    {
        return None;
    }
    Some(std::array::from_fn(|i| {
        2.0 * last.position[i] - first.position[i]
    }))
}

fn coordinate_error(ours: [f32; 3], expected: [f32; 3]) -> TestResult<f32> {
    if !ours
        .iter()
        .chain(&expected)
        .all(|coordinate| coordinate.is_finite())
    {
        return Err("death position has a nonfinite coordinate".into());
    }
    Ok(ours
        .into_iter()
        .zip(expected)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0, f32::max))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_consecutive_live_samples_before_death_can_predict_one_missing_position() -> TestResult {
        let sample = |tick, x, is_alive| PositionSample {
            tick,
            position: [x, 0.0, 0.0],
            is_alive,
            interpolation_frame: 0,
        };
        let a = sample(20, 0.0, true);
        let b = sample(21, 10.0, true);
        let death = sample(22, -50.0, false);
        let check =
            |samples: &[PositionSample]| DeathPositionCheck::compare(22, [20.0, 0.0, 0.0], samples);
        assert!(check(&[a, b, death])?.matches());
        assert!(!check(&[b, death])?.matches());
        assert!(
            !check(&[
                a,
                b,
                PositionSample {
                    interpolation_frame: 1,
                    ..death
                }
            ])?
            .matches()
        );
        assert!(!check(&[a, b, sample(22, -50.0, true)])?.matches());
        assert!(!check(&[death, sample(23, 20.0, false)])?.matches());
        assert!(!check(&[a, sample(21, 10.5, true), death])?.matches());
        Ok(())
    }

    #[test]
    fn death_coordinate_error_rejects_nonfinite_values() -> TestResult {
        assert_eq!(
            coordinate_error([1.0, -2.0, 3.0], [0.0; 3])?.to_bits(),
            3.0_f32.to_bits()
        );
        for invalid in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert!(coordinate_error([invalid, 0.0, 0.0], [0.0; 3]).is_err());
            assert!(coordinate_error([0.0; 3], [0.0, invalid, 0.0]).is_err());
        }
        Ok(())
    }
}
