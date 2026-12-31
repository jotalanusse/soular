use crate::reader::low_u32;
use crate::{BitError, BitReader};

const UBITVAR_HEAD_BITS: usize = 6;
const UBITVAR_LOW_BITS: usize = 4;
const UBITVAR_SELECTOR_MASK: u64 = 0x30;
const FIELD_PATH_VALUE_BITS: [usize; 4] = [2, 4, 10, 17];
const FIELD_PATH_LAST_VALUE_BITS: usize = 31;
const MAX_FRACTIONAL_BITS: usize = 31;
const MAX_ANGLE_BITS: usize = 32;

impl BitReader<'_> {
    /// The low four bits and a two-bit selector precede 0, 4, 8 or 28 more bits.
    pub fn read_ubitvar(&mut self) -> Result<u32, BitError> {
        let head = self.read_bits(UBITVAR_HEAD_BITS)?;
        let extra_bits = match head & UBITVAR_SELECTOR_MASK {
            0x10 => 4,
            0x20 => 8,
            0x30 => 28,
            _ => return Ok(low_u32(head)),
        };
        let low_value = head & ((1 << UBITVAR_LOW_BITS) - 1);
        let high_value = self.read_bits(extra_bits)?;
        Ok(low_u32(low_value | (high_value << UBITVAR_LOW_BITS)))
    }

    /// A unary prefix selects a width of 2, 4, 10, 17 or 31 bits.
    pub fn read_ubitvar_field_path(&mut self) -> Result<u32, BitError> {
        for value_bits in FIELD_PATH_VALUE_BITS {
            if self.read_bit()? {
                return self.read_bits_u32(value_bits);
            }
        }
        self.read_bits_u32(FIELD_PATH_LAST_VALUE_BITS)
    }

    /// Reads a coordinate with up to 32 integer bits and 31 fractional bits; 32 set integer bits read as 2^32.
    pub fn read_bit_coordinate(
        &mut self,
        integer_bits: usize,
        fractional_bits: usize,
    ) -> Result<f32, BitError> {
        check_width(fractional_bits, 0, MAX_FRACTIONAL_BITS)?;
        let has_integer = self.read_bit()?;
        let has_fraction = self.read_bit()?;
        if !has_integer && !has_fraction {
            return Ok(0.0);
        }
        let is_negative = self.read_bit()?;
        let integer = if has_integer {
            narrow(f64::from(self.read_bits_u32(integer_bits)?) + 1.0)
        } else {
            0.0
        };
        let fraction = if has_fraction {
            self.read_bits_u32(fractional_bits)?
        } else {
            0
        };
        let magnitude = integer + as_float(fraction) / as_float(1 << fractional_bits);
        Ok(if is_negative { -magnitude } else { magnitude })
    }

    /// Reads a sign and 1..=31 fractional bits.
    pub fn read_bit_normal(&mut self, fractional_bits: usize) -> Result<f32, BitError> {
        check_width(fractional_bits, 1, MAX_FRACTIONAL_BITS)?;
        let is_negative = self.read_bit()?;
        let fraction = self.read_bits_u32(fractional_bits)?;
        let resolution = 1.0 / as_float((1 << fractional_bits) - 1);
        let magnitude = as_float(fraction) * resolution;
        Ok(if is_negative { -magnitude } else { magnitude })
    }

    /// Reads optional x/y normals and reconstructs z from their length and its sign.
    pub fn read_bit_vector_normal(&mut self, fractional_bits: usize) -> Result<[f32; 3], BitError> {
        check_width(fractional_bits, 1, MAX_FRACTIONAL_BITS)?;
        let has_x = self.read_bit()?;
        let has_y = self.read_bit()?;
        let x = if has_x {
            self.read_bit_normal(fractional_bits)?
        } else {
            0.0
        };
        let y = if has_y {
            self.read_bit_normal(fractional_bits)?
        } else {
            0.0
        };
        let is_z_negative = self.read_bit()?;
        let xy_length_squared = x * x + y * y;
        let z = if xy_length_squared < 1.0 {
            (1.0 - xy_length_squared).sqrt()
        } else {
            0.0
        };
        Ok([x, y, if is_z_negative { -z } else { z }])
    }

    /// Degrees in [0, 360); the width must be 1..=32 bits.
    pub fn read_bit_angle(&mut self, width_bits: usize) -> Result<f32, BitError> {
        check_width(width_bits, 1, MAX_ANGLE_BITS)?;
        let quantized_angle = self.read_bits_u32(width_bits)?;
        let step_count = f64::from(u32::MAX >> (MAX_ANGLE_BITS - width_bits)) + 1.0;
        Ok(narrow(f64::from(quantized_angle) * 360.0 / step_count))
    }

    pub fn read_float32(&mut self) -> Result<f32, BitError> {
        Ok(f32::from_bits(self.read_bits_u32(32)?))
    }

    /// The width must be 0..=32 bits.
    #[inline]
    pub fn read_bits_u32(&mut self, width_bits: usize) -> Result<u32, BitError> {
        check_width(width_bits, 0, 32)?;
        Ok(low_u32(self.read_bits(width_bits)?))
    }
}

fn check_width(width_bits: usize, min_bits: usize, max_bits: usize) -> Result<(), BitError> {
    if (min_bits..=max_bits).contains(&width_bits) {
        Ok(())
    } else {
        Err(BitError::WidthOutOfRange {
            width_bits,
            min_bits,
            max_bits,
        })
    }
}

fn as_float(value: u32) -> f32 {
    narrow(f64::from(value))
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "Valve stores these values as 32-bit floats"
)]
fn narrow(value: f64) -> f32 {
    value as f32
}
