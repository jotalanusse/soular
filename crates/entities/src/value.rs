use std::fmt;

pub(crate) const MAX_FLOATS: usize = 6;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Floats {
    values: [f32; MAX_FLOATS],
    float_count: usize,
}

impl Floats {
    pub(crate) fn from_words(words: &[u64]) -> Self {
        let mut values = [0.0; MAX_FLOATS];
        for (value, word) in values.iter_mut().zip(words) {
            *value = float_from_word(*word);
        }
        Self {
            values,
            float_count: words.len().min(MAX_FLOATS),
        }
    }

    pub fn as_slice(&self) -> &[f32] {
        &self.values[..self.float_count]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ValueKind {
    Bool,
    Signed,
    Unsigned,
    Float,
    Floats { float_count: usize },
    String,
    Bytes,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FieldValue<'entities> {
    Bool(bool),
    Signed(i64),
    Unsigned(u64),
    Float(f32),
    Floats(Floats),
    /// Not necessarily valid UTF-8.
    String(&'entities [u8]),
    Bytes(&'entities [u8]),
    Presence(bool),
    ElementCount(usize),
}

impl FieldValue<'_> {
    pub(crate) fn from_words(kind: ValueKind, words: &[u64]) -> Option<FieldValue<'static>> {
        let first = words.first().copied().unwrap_or_default();
        match kind {
            ValueKind::Bool => Some(FieldValue::Bool(first != 0)),
            ValueKind::Signed => Some(FieldValue::Signed(first.cast_signed())),
            ValueKind::Unsigned => Some(FieldValue::Unsigned(first)),
            ValueKind::Float => Some(FieldValue::Float(float_from_word(first))),
            ValueKind::Floats { .. } => Some(FieldValue::Floats(Floats::from_words(words))),
            ValueKind::String | ValueKind::Bytes => None,
        }
    }

    pub(crate) fn from_blob(kind: ValueKind, bytes: &[u8]) -> Option<FieldValue<'_>> {
        match kind {
            ValueKind::String => Some(FieldValue::String(bytes)),
            ValueKind::Bytes => Some(FieldValue::Bytes(bytes)),
            ValueKind::Bool
            | ValueKind::Signed
            | ValueKind::Unsigned
            | ValueKind::Float
            | ValueKind::Floats { .. } => None,
        }
    }

    /// Accepts either integer variant if it fits in `i64`.
    pub fn as_signed(&self) -> Option<i64> {
        match self {
            Self::Signed(value) => Some(*value),
            Self::Unsigned(value) => i64::try_from(*value).ok(),
            Self::Bool(_)
            | Self::Float(_)
            | Self::Floats(_)
            | Self::String(_)
            | Self::Bytes(_)
            | Self::Presence(_)
            | Self::ElementCount(_) => None,
        }
    }

    /// Accepts integer and element-count variants when they fit in `u64`.
    pub fn as_unsigned(&self) -> Option<u64> {
        match self {
            Self::Unsigned(value) => Some(*value),
            Self::Signed(value) => u64::try_from(*value).ok(),
            Self::ElementCount(value) => u64::try_from(*value).ok(),
            Self::Bool(_)
            | Self::Float(_)
            | Self::Floats(_)
            | Self::String(_)
            | Self::Bytes(_)
            | Self::Presence(_) => None,
        }
    }

    pub fn as_float(&self) -> Option<f32> {
        match self {
            Self::Float(value) => Some(*value),
            Self::Bool(_)
            | Self::Signed(_)
            | Self::Unsigned(_)
            | Self::Floats(_)
            | Self::String(_)
            | Self::Bytes(_)
            | Self::Presence(_)
            | Self::ElementCount(_) => None,
        }
    }

    pub fn to_owned_value(self) -> OwnedFieldValue {
        match self {
            Self::Bool(value) => OwnedFieldValue::Bool(value),
            Self::Signed(value) => OwnedFieldValue::Signed(value),
            Self::Unsigned(value) => OwnedFieldValue::Unsigned(value),
            Self::Float(value) => OwnedFieldValue::Float(value),
            Self::Floats(value) => OwnedFieldValue::Floats(value),
            Self::String(bytes) => OwnedFieldValue::String(Box::from(bytes)),
            Self::Bytes(bytes) => OwnedFieldValue::Bytes(Box::from(bytes)),
            Self::Presence(value) => OwnedFieldValue::Presence(value),
            Self::ElementCount(value) => OwnedFieldValue::ElementCount(value),
        }
    }
}

impl fmt::Display for FieldValue<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Bool(value) | Self::Presence(value) => write!(formatter, "{value}"),
            Self::Signed(value) => write!(formatter, "{value}"),
            Self::Unsigned(value) => write!(formatter, "{value}"),
            Self::Float(value) => write!(formatter, "{value}"),
            Self::Floats(floats) => write!(formatter, "{:?}", floats.as_slice()),
            Self::String(bytes) => write!(formatter, "{:?}", String::from_utf8_lossy(bytes)),
            Self::Bytes(bytes) => write!(formatter, "{} bytes", bytes.len()),
            Self::ElementCount(element_count) => write!(formatter, "{element_count} elements"),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum OwnedFieldValue {
    Bool(bool),
    Signed(i64),
    Unsigned(u64),
    Float(f32),
    Floats(Floats),
    /// Not necessarily valid UTF-8.
    String(Box<[u8]>),
    Bytes(Box<[u8]>),
    Presence(bool),
    ElementCount(usize),
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "a float is stored in the low 32 bits of its word"
)]
pub(crate) fn float_from_word(word: u64) -> f32 {
    f32::from_bits(word as u32)
}
