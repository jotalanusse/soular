use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum Value {
    Null,
    Boolean(bool),
    Int16(i16),
    UInt16(u16),
    Int32(i32),
    UInt32(u32),
    Int64(i64),
    UInt64(u64),
    Float32(u32),
    Float64(u64),
    String(String),
    BinaryBlob(Vec<u8>),
    Array(Vec<Self>),
    Object(BTreeMap<String, Self>),
    Tagged { flag: u8, value: Box<Self> },
}

impl Value {
    pub fn as_object(&self) -> Option<&BTreeMap<String, Self>> {
        if let Self::Object(object) = self.untagged() {
            Some(object)
        } else {
            None
        }
    }

    pub fn get(&self, name: &str) -> Option<&Self> {
        self.as_object()?.get(name)
    }

    pub fn as_array(&self) -> Option<&[Self]> {
        if let Self::Array(values) = self.untagged() {
            Some(values)
        } else {
            None
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        if let Self::String(value) = self.untagged() {
            Some(value)
        } else {
            None
        }
    }

    pub fn as_u32(&self) -> Option<u32> {
        match *self.untagged() {
            Self::UInt16(value) => Some(u32::from(value)),
            Self::UInt32(value) => Some(value),
            Self::UInt64(value) => u32::try_from(value).ok(),
            Self::Int16(value) => u32::try_from(value).ok(),
            Self::Int32(value) => u32::try_from(value).ok(),
            Self::Int64(value) => u32::try_from(value).ok(),
            Self::Null
            | Self::Boolean(_)
            | Self::Float32(_)
            | Self::Float64(_)
            | Self::String(_)
            | Self::BinaryBlob(_)
            | Self::Array(_)
            | Self::Object(_)
            | Self::Tagged { .. } => None,
        }
    }

    /// `None` when the value is nonnumeric or an integer cannot be represented exactly.
    pub fn as_f64(&self) -> Option<f64> {
        match *self.untagged() {
            Self::Float32(bits) => Some(f64::from(f32::from_bits(bits))),
            Self::Float64(bits) => Some(f64::from_bits(bits)),
            Self::Int16(value) => Some(f64::from(value)),
            Self::UInt16(value) => Some(f64::from(value)),
            Self::Int32(value) => Some(f64::from(value)),
            Self::UInt32(value) => Some(f64::from(value)),
            Self::Int64(value) => exact_float(value.unsigned_abs()).map(|absolute| {
                if value.is_negative() {
                    -absolute
                } else {
                    absolute
                }
            }),
            Self::UInt64(value) => exact_float(value),
            Self::Null
            | Self::Boolean(_)
            | Self::String(_)
            | Self::BinaryBlob(_)
            | Self::Array(_)
            | Self::Object(_)
            | Self::Tagged { .. } => None,
        }
    }

    fn untagged(&self) -> &Self {
        let mut value = self;
        while let Self::Tagged { value: inner, .. } = value {
            value = inner;
        }
        value
    }
}

#[expect(
    clippy::cast_precision_loss,
    reason = "the significant bits are checked before conversion"
)]
fn exact_float(value: u64) -> Option<f64> {
    let significant_bits = u64::BITS.saturating_sub(value.leading_zeros() + value.trailing_zeros());
    (significant_bits <= f64::MANTISSA_DIGITS).then_some(value as f64)
}
