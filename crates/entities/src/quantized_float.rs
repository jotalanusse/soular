#[cfg(test)]
mod tests;

use soular_bitstream::{BitError, BitReader};

use crate::error::QuantizedFloatProblem;

const ZERO_RANGE_EPSILON: f32 = 0.001;

pub(crate) const NO_SCALE_WIDTH_BITS: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct QuantizedFloat {
    width_bits: usize,
    encode_flags: EncodeFlags,
    low: f32,
    high: f32,
    decode_multiplier: f64,
}

impl QuantizedFloat {
    #[expect(
        clippy::cast_precision_loss,
        reason = "native endpoint adjustments convert integer step counts to f32"
    )]
    pub(crate) fn new(
        width_bits: usize,
        encode_flags: i32,
        low: f32,
        high: f32,
    ) -> Result<Self, QuantizedFloatProblem> {
        if width_bits == 0 || width_bits >= NO_SCALE_WIDTH_BITS {
            return Err(QuantizedFloatProblem::WidthOutOfRange { width_bits });
        }
        if !low.is_finite() || !high.is_finite() || low >= high || !(high - low).is_finite() {
            return Err(QuantizedFloatProblem::InvalidRange);
        }
        let flags = normalized_flags(EncodeFlags::from_wire(encode_flags), low, high)?;
        if width_bits == 31
            && (flags.contains(EncodeFlags::ROUND_DOWN)
                || flags.contains(EncodeFlags::ROUND_UP)
                || flags.contains(EncodeFlags::ENCODE_INTEGERS_EXACTLY))
        {
            return Err(QuantizedFloatProblem::UnsupportedParameters {
                width_bits,
                encode_flags,
            });
        }
        let mut quantized = Self {
            width_bits,
            encode_flags: flags,
            low,
            high,
            decode_multiplier: 0.0,
        };
        let mut step_count = 1_u32 << width_bits;
        let step_size = (quantized.high - quantized.low) / step_count as f32;
        if flags.contains(EncodeFlags::ROUND_DOWN) {
            quantized.high -= step_size;
        } else if flags.contains(EncodeFlags::ROUND_UP) {
            quantized.low += step_size;
        }
        if flags.contains(EncodeFlags::ENCODE_INTEGERS_EXACTLY) {
            let integer_range = integer_range(quantized.low, quantized.high).ok_or(
                QuantizedFloatProblem::UnsupportedParameters {
                    width_bits,
                    encode_flags,
                },
            )?;
            while (1_u32 << quantized.width_bits) < integer_range {
                quantized.width_bits += 1;
            }
            step_count = 1_u32 << quantized.width_bits;
            quantized.high =
                quantized.low + integer_range as f32 - integer_range as f32 / step_count as f32;
        }
        let high_low_multiplier =
            range_multiplier(quantized.width_bits, quantized.high - quantized.low)?;
        quantized.decode_multiplier = 1.0 / f64::from(step_count - 1);
        quantized.drop_unneeded_flags(high_low_multiplier);
        Ok(quantized)
    }

    pub(crate) fn read(&self, reader: &mut BitReader<'_>) -> Result<f32, BitError> {
        if self.encode_flags.contains(EncodeFlags::ROUND_DOWN) && reader.read_bit()? {
            return Ok(self.low);
        }
        if self.encode_flags.contains(EncodeFlags::ROUND_UP) && reader.read_bit()? {
            return Ok(self.high);
        }
        if self.encode_flags.contains(EncodeFlags::ENCODE_ZERO_EXACTLY) && reader.read_bit()? {
            return Ok(0.0);
        }
        let step = reader.read_bits_u32(self.width_bits)?;
        Ok(self.decode_step(step))
    }

    #[expect(
        clippy::float_cmp,
        reason = "Valve drops a flag when quantizing gives the value back exactly"
    )]
    fn drop_unneeded_flags(&mut self, high_low_multiplier: f64) {
        if self.encode_flags.contains(EncodeFlags::ROUND_DOWN)
            && self.quantize(self.low, high_low_multiplier) == self.low
        {
            self.encode_flags.remove(EncodeFlags::ROUND_DOWN);
        }
        if self.encode_flags.contains(EncodeFlags::ROUND_UP)
            && self.quantize(self.high, high_low_multiplier) == self.high
        {
            self.encode_flags.remove(EncodeFlags::ROUND_UP);
        }
        if self.encode_flags.contains(EncodeFlags::ENCODE_ZERO_EXACTLY)
            && self.quantize(0.0, high_low_multiplier) == 0.0
        {
            self.encode_flags.remove(EncodeFlags::ENCODE_ZERO_EXACTLY);
        }
    }

    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "an in-range value quantizes to a nonnegative step of at most 31 bits"
    )]
    fn quantize(&self, value: f32, high_low_multiplier: f64) -> f32 {
        if value < self.low {
            return self.low;
        }
        if value > self.high {
            return self.high;
        }
        let step = (f64::from(value - self.low) * high_low_multiplier + 0.5) as u32;
        self.decode_step(step)
    }

    #[expect(
        clippy::cast_possible_truncation,
        reason = "the native reader narrows once after its double-precision arithmetic"
    )]
    fn decode_step(&self, step: u32) -> f32 {
        let value = ((f64::from(step) * self.decode_multiplier) * f64::from(self.high - self.low)
            + f64::from(self.low)) as f32;
        if value < self.high { value } else { self.high }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct EncodeFlags(u32);

impl EncodeFlags {
    const NONE: Self = Self(0);
    const ROUND_DOWN: Self = Self(1);
    const ROUND_UP: Self = Self(1 << 1);
    const ENCODE_ZERO_EXACTLY: Self = Self(1 << 2);
    const ENCODE_INTEGERS_EXACTLY: Self = Self(1 << 3);
    const KNOWN_BITS: u32 = 0b1111;

    fn from_wire(flags: i32) -> Self {
        Self(flags.cast_unsigned() & Self::KNOWN_BITS)
    }

    #[inline]
    const fn contains(self, flag: Self) -> bool {
        self.0 & flag.0 != 0
    }

    fn insert(&mut self, flag: Self) {
        self.0 |= flag.0;
    }

    fn remove(&mut self, flag: Self) {
        self.0 &= !flag.0;
    }
}

fn normalized_flags(
    mut flags: EncodeFlags,
    low: f32,
    high: f32,
) -> Result<EncodeFlags, QuantizedFloatProblem> {
    if flags == EncodeFlags::NONE {
        return Ok(flags);
    }
    if (low == 0.0 && flags.contains(EncodeFlags::ROUND_DOWN))
        || (high == 0.0 && flags.contains(EncodeFlags::ROUND_UP))
    {
        flags.remove(EncodeFlags::ENCODE_ZERO_EXACTLY);
    }
    if low == 0.0 && flags.contains(EncodeFlags::ENCODE_ZERO_EXACTLY) {
        flags.insert(EncodeFlags::ROUND_DOWN);
        flags.remove(EncodeFlags::ENCODE_ZERO_EXACTLY);
    }
    if high == 0.0 && flags.contains(EncodeFlags::ENCODE_ZERO_EXACTLY) {
        flags.insert(EncodeFlags::ROUND_UP);
        flags.remove(EncodeFlags::ENCODE_ZERO_EXACTLY);
    }
    if !(low < 0.0 && high > 0.0) {
        flags.remove(EncodeFlags::ENCODE_ZERO_EXACTLY);
    }
    if flags.contains(EncodeFlags::ENCODE_INTEGERS_EXACTLY) {
        flags.remove(EncodeFlags::ROUND_UP);
        flags.remove(EncodeFlags::ROUND_DOWN);
        flags.remove(EncodeFlags::ENCODE_ZERO_EXACTLY);
    }
    if flags.contains(EncodeFlags::ROUND_DOWN) && flags.contains(EncodeFlags::ROUND_UP) {
        return Err(QuantizedFloatProblem::InvalidRoundingFlags);
    }
    Ok(flags)
}

fn range_multiplier(width_bits: usize, value_range: f32) -> Result<f64, QuantizedFloatProblem> {
    if !value_range.is_finite() || value_range < 0.0 {
        return Err(QuantizedFloatProblem::InvalidRange);
    }
    let highest_step = f64::from((1_u32 << width_bits) - 1);
    let wide_value_range = f64::from(value_range);
    let multiplier = if value_range <= ZERO_RANGE_EPSILON {
        highest_step
    } else {
        highest_step / wide_value_range
    };
    let mut factor = 1.0_f32;
    while (f64::from(factor) * multiplier) * wide_value_range > highest_step {
        factor = factor.next_down();
    }
    Ok(multiplier * f64::from(factor))
}

fn integer_range(low: f32, high: f32) -> Option<u32> {
    let span = truncate(high)?.checked_sub(truncate(low)?)?.max(1);
    let width_bits = span.cast_unsigned().bit_width();
    let range = 1_u32.checked_shl(width_bits)?;
    (range <= i32::MAX.cast_unsigned()).then_some(range)
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "the native initializer truncates finite, checked values to signed 32-bit integers"
)]
fn truncate(value: f32) -> Option<i32> {
    (f64::from(value) >= f64::from(i32::MIN) && f64::from(value) <= f64::from(i32::MAX))
        .then_some(value as i32)
}
