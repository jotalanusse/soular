use std::collections::HashMap;
use std::fmt;
use std::hash::{BuildHasher, Hash};

use crate::decode::MessageFields;
use crate::layout::FieldLayout;

pub trait FieldObserver {
    fn observe(&mut self, field: &'static FieldLayout, value: FieldObservation<'_>);
}

pub enum FieldObservation<'value> {
    Absent,
    Present(ValueRef<'value>),
    Repeated(&'value dyn RepeatedValues),
    Map(&'value dyn MapValues),
}

impl<'value> FieldObservation<'value> {
    /// The observation of an optional field: `Present` when it is set.
    pub fn optional<Value: AsValue>(value: Option<&'value Value>) -> Self {
        value.map_or(Self::Absent, |value| Self::Present(value.as_value()))
    }
}

impl fmt::Debug for FieldObservation<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Absent => formatter.write_str("Absent"),
            Self::Present(value) => formatter.debug_tuple("Present").field(value).finish(),
            Self::Repeated(values) => formatter
                .debug_struct("Repeated")
                .field("count", &values.len())
                .finish(),
            Self::Map(values) => formatter
                .debug_struct("Map")
                .field("count", &values.len())
                .finish(),
        }
    }
}

/// Borrowed values whose debug output omits field contents.
#[derive(Clone, Copy)]
pub enum ValueRef<'value> {
    Bool(bool),
    Int32(i32),
    Int64(i64),
    Uint32(u32),
    Uint64(u64),
    Float32Bits(u32),
    Float64Bits(u64),
    String(&'value str),
    Bytes(&'value [u8]),
    Message(&'value dyn MessageFields),
}

impl fmt::Debug for ValueRef<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let kind = match self {
            Self::Bool(_) => "Bool",
            Self::Int32(_) => "Int32",
            Self::Int64(_) => "Int64",
            Self::Uint32(_) => "Uint32",
            Self::Uint64(_) => "Uint64",
            Self::Float32Bits(_) => "Float32Bits",
            Self::Float64Bits(_) => "Float64Bits",
            Self::String(_) => "String",
            Self::Bytes(_) => "Bytes",
            Self::Message(_) => "Message",
        };
        formatter.write_str(kind)
    }
}

pub trait RepeatedValues: Send + Sync {
    fn len(&self) -> usize;

    fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn value(&self, index: usize) -> Option<ValueRef<'_>>;
}

impl<Value: AsValue> RepeatedValues for Vec<Value> {
    fn len(&self) -> usize {
        self.len()
    }

    fn value(&self, index: usize) -> Option<ValueRef<'_>> {
        self.get(index).map(AsValue::as_value)
    }
}

pub trait MapValues: Send + Sync {
    fn len(&self) -> usize;

    fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Visits entries in the map's iteration order; that order is not a wire-order witness.
    fn observe_entries(&self, observer: &mut dyn FnMut(ValueRef<'_>, ValueRef<'_>));
}

impl<Key, Value, Hasher> MapValues for HashMap<Key, Value, Hasher>
where
    Key: AsValue + Eq + Hash,
    Value: AsValue,
    Hasher: BuildHasher + Send + Sync,
{
    fn len(&self) -> usize {
        self.len()
    }

    fn observe_entries(&self, observer: &mut dyn FnMut(ValueRef<'_>, ValueRef<'_>)) {
        for (key, value) in self {
            observer(key.as_value(), value.as_value());
        }
    }
}

#[doc(hidden)]
pub trait AsValue: Send + Sync {
    fn as_value(&self) -> ValueRef<'_>;
}

impl AsValue for bool {
    fn as_value(&self) -> ValueRef<'_> {
        ValueRef::Bool(*self)
    }
}

impl AsValue for i32 {
    fn as_value(&self) -> ValueRef<'_> {
        ValueRef::Int32(*self)
    }
}

impl AsValue for i64 {
    fn as_value(&self) -> ValueRef<'_> {
        ValueRef::Int64(*self)
    }
}

impl AsValue for u32 {
    fn as_value(&self) -> ValueRef<'_> {
        ValueRef::Uint32(*self)
    }
}

impl AsValue for u64 {
    fn as_value(&self) -> ValueRef<'_> {
        ValueRef::Uint64(*self)
    }
}

impl AsValue for f32 {
    fn as_value(&self) -> ValueRef<'_> {
        ValueRef::Float32Bits(self.to_bits())
    }
}

impl AsValue for f64 {
    fn as_value(&self) -> ValueRef<'_> {
        ValueRef::Float64Bits(self.to_bits())
    }
}

impl AsValue for String {
    fn as_value(&self) -> ValueRef<'_> {
        ValueRef::String(self)
    }
}

impl AsValue for Vec<u8> {
    fn as_value(&self) -> ValueRef<'_> {
        ValueRef::Bytes(self)
    }
}

impl<Value: AsValue> AsValue for Box<Value> {
    fn as_value(&self) -> ValueRef<'_> {
        self.as_ref().as_value()
    }
}
