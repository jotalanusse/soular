#[cfg(test)]
mod tests;

use std::collections::BTreeMap;

use soular_protobuf::{MAX_NESTING_DEPTH, WireError, WireFields, WireLimitKind, WireValue};

use crate::layout::{FieldCardinality, FieldLayout, MessageLayout, ProtobufFieldKind};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum InitializationProblem {
    #[error("required field {message_name}.{field_name} is missing")]
    MissingRequiredField {
        message_name: &'static str,
        field_name: &'static str,
        /// Field numbers from the root message to the missing field.
        field_numbers: Vec<u32>,
    },
    #[error(transparent)]
    Wire(#[from] WireError),
    #[error("field {message_name}.{field_name} has the wrong wire type")]
    WireTypeMismatch {
        message_name: &'static str,
        field_name: &'static str,
    },
    #[error("map entry {message_name} has an unsupported declaration")]
    InvalidMapEntry { message_name: &'static str },
    #[error("{kind} is {value}, over the limit of {limit}")]
    LimitExceeded {
        kind: WireLimitKind,
        value: usize,
        limit: usize,
    },
}

#[derive(Default)]
struct MessageState<'bytes> {
    fields: BTreeMap<u32, FieldState<'bytes>>,
    oneofs: BTreeMap<usize, u32>,
}

impl<'bytes> MessageState<'bytes> {
    fn merge(
        &mut self,
        layout: &'static MessageLayout,
        body: &'bytes [u8],
        depth: usize,
    ) -> Result<(), InitializationProblem> {
        if depth > MAX_NESTING_DEPTH {
            return Err(InitializationProblem::LimitExceeded {
                kind: WireLimitKind::NestingDepth,
                value: depth,
                limit: MAX_NESTING_DEPTH,
            });
        }
        for wire in WireFields::new(body) {
            let wire = wire?;
            let Some(field) = layout.field(wire.number) else {
                continue;
            };
            if !wire_matches(field, &wire.value) {
                return Err(wire_type_mismatch(layout, field));
            }
            if is_unknown_closed_enum(field.kind, &wire.value) {
                continue;
            }
            if let Some(group) = field.oneof_index
                && let Some(previous) = self.oneofs.insert(group, field.number)
                && previous != field.number
            {
                self.fields.remove(&previous);
            }
            let Some(child) = field
                .kind
                .message()
                .filter(|child| child.has_required_fields)
            else {
                if field.cardinality == FieldCardinality::Required {
                    self.fields.insert(field.number, FieldState::Present);
                }
                continue;
            };
            let range = match wire.value {
                WireValue::LengthDelimited(range) | WireValue::Group(range) => range,
                WireValue::Varint(_) | WireValue::Fixed64(_) | WireValue::Fixed32(_) => {
                    return Err(wire_type_mismatch(layout, field));
                }
            };
            let body = &body[range];
            if field.cardinality == FieldCardinality::Repeated {
                self.merge_repeated(field, child, body, depth + 1)?;
            } else {
                let state = self
                    .fields
                    .entry(field.number)
                    .or_insert_with(|| FieldState::Message(Box::default()));
                if let FieldState::Message(state) = state {
                    state.merge(child, body, depth + 1)?;
                }
            }
        }
        Ok(())
    }

    fn merge_repeated(
        &mut self,
        field: &FieldLayout,
        child: &'static MessageLayout,
        body: &'bytes [u8],
        depth: usize,
    ) -> Result<(), InitializationProblem> {
        let mut entry = Self::default();
        entry.merge(child, body, depth)?;
        if child.is_map_entry {
            let key = map_key(child, body)?;
            let state = self
                .fields
                .entry(field.number)
                .or_insert_with(|| FieldState::Map(BTreeMap::new()));
            if let FieldState::Map(values) = state {
                values.insert(key, entry);
            }
        } else {
            let state = self
                .fields
                .entry(field.number)
                .or_insert_with(|| FieldState::Repeated(Vec::new()));
            if let FieldState::Repeated(values) = state {
                values.push(entry);
            }
        }
        Ok(())
    }

    fn validate(
        &self,
        layout: &'static MessageLayout,
        field_numbers: &mut Vec<u32>,
    ) -> Result<(), InitializationProblem> {
        for field in layout.fields {
            field_numbers.push(field.number);
            let state = self.fields.get(&field.number);
            if field.cardinality == FieldCardinality::Required && state.is_none() {
                return Err(InitializationProblem::MissingRequiredField {
                    message_name: layout.name,
                    field_name: field.name,
                    field_numbers: field_numbers.clone(),
                });
            }
            if let Some(child) = field
                .kind
                .message()
                .filter(|child| child.has_required_fields)
            {
                validate_child(state, layout, field, child, field_numbers)?;
            }
            field_numbers.pop();
        }
        Ok(())
    }
}

enum FieldState<'bytes> {
    Present,
    Message(Box<MessageState<'bytes>>),
    Repeated(Vec<MessageState<'bytes>>),
    Map(BTreeMap<MapKey<'bytes>, MessageState<'bytes>>),
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum MapKey<'bytes> {
    Bool(bool),
    Int32(i32),
    Int64(i64),
    Uint32(u32),
    Uint64(u64),
    String(&'bytes [u8]),
}

pub(crate) fn validate_initialization(
    layout: &'static MessageLayout,
    body: &[u8],
) -> Result<(), InitializationProblem> {
    if !layout.has_required_fields {
        return Ok(());
    }
    let mut state = MessageState::default();
    state.merge(layout, body, 0)?;
    state.validate(layout, &mut Vec::new())
}

fn validate_child(
    state: Option<&FieldState<'_>>,
    layout: &'static MessageLayout,
    field: &FieldLayout,
    child: &'static MessageLayout,
    field_numbers: &mut Vec<u32>,
) -> Result<(), InitializationProblem> {
    match state {
        Some(FieldState::Message(state)) => state.validate(child, field_numbers),
        Some(FieldState::Repeated(values)) => {
            for value in values {
                value.validate(child, field_numbers)?;
            }
            Ok(())
        }
        Some(FieldState::Map(values)) => {
            for value in values.values() {
                value.validate(child, field_numbers)?;
            }
            Ok(())
        }
        None if layout.is_map_entry && field.number == 2 => {
            MessageState::default().validate(child, field_numbers)
        }
        None | Some(FieldState::Present) => Ok(()),
    }
}

fn wire_matches(field: &FieldLayout, wire: &WireValue) -> bool {
    match field.kind {
        ProtobufFieldKind::Double | ProtobufFieldKind::Fixed64 | ProtobufFieldKind::Sfixed64 => {
            matches!(wire, WireValue::Fixed64(_)) || is_packed(field, wire)
        }
        ProtobufFieldKind::Float | ProtobufFieldKind::Fixed32 | ProtobufFieldKind::Sfixed32 => {
            matches!(wire, WireValue::Fixed32(_)) || is_packed(field, wire)
        }
        ProtobufFieldKind::String | ProtobufFieldKind::Message(_) | ProtobufFieldKind::Bytes => {
            matches!(wire, WireValue::LengthDelimited(_))
        }
        ProtobufFieldKind::Group(_) => matches!(wire, WireValue::Group(_)),
        ProtobufFieldKind::Int64
        | ProtobufFieldKind::Uint64
        | ProtobufFieldKind::Int32
        | ProtobufFieldKind::Bool
        | ProtobufFieldKind::Uint32
        | ProtobufFieldKind::Enum(_)
        | ProtobufFieldKind::Sint32
        | ProtobufFieldKind::Sint64 => {
            matches!(wire, WireValue::Varint(_)) || is_packed(field, wire)
        }
    }
}

fn is_packed(field: &FieldLayout, wire: &WireValue) -> bool {
    field.cardinality == FieldCardinality::Repeated && matches!(wire, WireValue::LengthDelimited(_))
}

fn is_unknown_closed_enum(kind: ProtobufFieldKind, wire: &WireValue) -> bool {
    match (kind, wire) {
        (ProtobufFieldKind::Enum(enumeration), WireValue::Varint(value)) => {
            enumeration.is_closed && !enumeration.values.contains(&low_u32(*value).cast_signed())
        }
        _ => false,
    }
}

fn wire_type_mismatch(layout: &MessageLayout, field: &FieldLayout) -> InitializationProblem {
    InitializationProblem::WireTypeMismatch {
        message_name: layout.name,
        field_name: field.name,
    }
}

fn map_key<'bytes>(
    layout: &'static MessageLayout,
    body: &'bytes [u8],
) -> Result<MapKey<'bytes>, InitializationProblem> {
    let field = layout
        .field(1)
        .ok_or(InitializationProblem::InvalidMapEntry {
            message_name: layout.name,
        })?;
    let mut key = match field.kind {
        ProtobufFieldKind::Bool => MapKey::Bool(false),
        ProtobufFieldKind::Int32 | ProtobufFieldKind::Sint32 | ProtobufFieldKind::Sfixed32 => {
            MapKey::Int32(0)
        }
        ProtobufFieldKind::Int64 | ProtobufFieldKind::Sint64 | ProtobufFieldKind::Sfixed64 => {
            MapKey::Int64(0)
        }
        ProtobufFieldKind::Uint32 | ProtobufFieldKind::Fixed32 => MapKey::Uint32(0),
        ProtobufFieldKind::Uint64 | ProtobufFieldKind::Fixed64 => MapKey::Uint64(0),
        ProtobufFieldKind::String => MapKey::String(&[]),
        ProtobufFieldKind::Double
        | ProtobufFieldKind::Float
        | ProtobufFieldKind::Group(_)
        | ProtobufFieldKind::Message(_)
        | ProtobufFieldKind::Bytes
        | ProtobufFieldKind::Enum(_) => {
            return Err(InitializationProblem::InvalidMapEntry {
                message_name: layout.name,
            });
        }
    };
    for wire in WireFields::new(body) {
        let wire = wire?;
        if wire.number == 1 {
            key = map_key_value(layout, field, &wire.value, body)?;
        }
    }
    Ok(key)
}

fn map_key_value<'bytes>(
    layout: &MessageLayout,
    field: &FieldLayout,
    wire: &WireValue,
    body: &'bytes [u8],
) -> Result<MapKey<'bytes>, InitializationProblem> {
    let key = match (field.kind, wire) {
        (ProtobufFieldKind::Bool, WireValue::Varint(value)) => MapKey::Bool(*value != 0),
        (ProtobufFieldKind::Int32, WireValue::Varint(value)) => {
            MapKey::Int32(low_u32(*value).cast_signed())
        }
        (ProtobufFieldKind::Int64, WireValue::Varint(value))
        | (ProtobufFieldKind::Sfixed64, WireValue::Fixed64(value)) => {
            MapKey::Int64(value.cast_signed())
        }
        (ProtobufFieldKind::Uint32, WireValue::Varint(value)) => MapKey::Uint32(low_u32(*value)),
        (ProtobufFieldKind::Uint64, WireValue::Varint(value))
        | (ProtobufFieldKind::Fixed64, WireValue::Fixed64(value)) => MapKey::Uint64(*value),
        (ProtobufFieldKind::Sint32, WireValue::Varint(value)) => {
            let value = low_u32(*value);
            MapKey::Int32(((value >> 1) ^ 0_u32.wrapping_sub(value & 1)).cast_signed())
        }
        (ProtobufFieldKind::Sint64, WireValue::Varint(value)) => {
            MapKey::Int64(((value >> 1) ^ 0_u64.wrapping_sub(value & 1)).cast_signed())
        }
        (ProtobufFieldKind::Fixed32, WireValue::Fixed32(value)) => MapKey::Uint32(*value),
        (ProtobufFieldKind::Sfixed32, WireValue::Fixed32(value)) => {
            MapKey::Int32(value.cast_signed())
        }
        (ProtobufFieldKind::String, WireValue::LengthDelimited(range)) => {
            MapKey::String(&body[range.clone()])
        }
        _ => return Err(wire_type_mismatch(layout, field)),
    };
    Ok(key)
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "protobuf reads a 32-bit varint field as the low 32 bits of the varint"
)]
fn low_u32(value: u64) -> u32 {
    value as u32
}
