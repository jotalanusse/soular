use std::collections::BTreeMap;

use prost_types::field_descriptor_proto::{Label, Type};
use soular_protobuf::MAX_NESTING_DEPTH;

use super::{Check, Field, Schema};

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Atom<'bytes> {
    Bool(bool),
    Int32(i32),
    Int64(i64),
    Uint32(u32),
    Uint64(u64),
    Float32(u32),
    Float64(u64),
    String(&'bytes str),
    Bytes(&'bytes [u8]),
}

#[derive(Default)]
pub(super) struct State<'bytes> {
    pub fields: BTreeMap<u32, Slot<'bytes>>,
}

pub(super) enum Slot<'bytes> {
    Scalar(Atom<'bytes>),
    Message(Box<State<'bytes>>),
    Repeated(Vec<Slot<'bytes>>),
}

#[derive(Default)]
pub(super) struct Counts {
    pub occurrences: u64,
    pub unknown: u64,
    pub packed_elements: u64,
    pub negative_zero: u64,
    pub nonfinite: u64,
    pub opaque_bytes: u64,
    pub compared_leaves: u64,
    pub fields: Option<BTreeMap<(usize, u32), super::evidence::FieldEvidence>>,
}

impl std::fmt::Debug for Counts {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Counts")
            .field("occurrences", &self.occurrences)
            .field("unknown", &self.unknown)
            .field("packed_elements", &self.packed_elements)
            .field("negative_zero", &self.negative_zero)
            .field("nonfinite", &self.nonfinite)
            .field("opaque_bytes", &self.opaque_bytes)
            .field("compared_leaves", &self.compared_leaves)
            .field("fields", &self.fields.as_ref().map(BTreeMap::len))
            .finish()
    }
}

struct Reader<'bytes> {
    bytes: &'bytes [u8],
    position: usize,
}

impl<'bytes> Reader<'bytes> {
    fn new(bytes: &'bytes [u8]) -> Self {
        Self { bytes, position: 0 }
    }

    fn varint(&mut self) -> Check<u64> {
        let mut result = 0;
        for index in 0..10 {
            let byte = *self.bytes.get(self.position).ok_or("truncated varint")?;
            self.position += 1;
            if index == 9 && byte > 1 {
                return Err("overflowing varint".to_owned());
            }
            result |= u64::from(byte & 127) << (index * 7);
            if byte & 128 == 0 {
                return Ok(result);
            }
        }
        Err("overflowing varint".to_owned())
    }

    fn take(&mut self, size_bytes: usize) -> Check<&'bytes [u8]> {
        let end = self
            .position
            .checked_add(size_bytes)
            .ok_or("length overflow")?;
        let bytes = self
            .bytes
            .get(self.position..end)
            .ok_or("truncated field")?;
        self.position = end;
        Ok(bytes)
    }

    fn delimited(&mut self) -> Check<&'bytes [u8]> {
        let size_bytes = usize::try_from(self.varint()?).map_err(|_| "length overflow")?;
        self.take(size_bytes)
    }

    fn group(&mut self, number: u32, depth: usize) -> Check<&'bytes [u8]> {
        let start = self.position;
        loop {
            let before_tag = self.position;
            let (child_number, wire) = self.tag()?;
            if wire == 4 {
                return if number == child_number {
                    Ok(&self.bytes[start..before_tag])
                } else {
                    Err("mismatched group end".to_owned())
                };
            }
            self.skip(child_number, wire, depth + 1)?;
        }
    }

    fn tag(&mut self) -> Check<(u32, u8)> {
        let tag = u32::try_from(self.varint()?).map_err(|_| "overflowing tag")?;
        if tag >> 3 == 0 {
            return Err("zero field number".to_owned());
        }
        Ok((tag >> 3, u8::try_from(tag & 7).map_err(|_| "wire type")?))
    }

    fn skip(&mut self, number: u32, wire: u8, depth: usize) -> Check<()> {
        if depth >= MAX_NESTING_DEPTH {
            return Err("group depth limit".to_owned());
        }
        match wire {
            0 => {
                self.varint()?;
            }
            1 => {
                self.take(8)?;
            }
            2 => {
                self.delimited()?;
            }
            3 => {
                self.group(number, depth)?;
            }
            5 => {
                self.take(4)?;
            }
            _ => return Err("invalid wire type".to_owned()),
        }
        Ok(())
    }

    fn scalar(&mut self, kind: Type, counts: &mut Counts) -> Check<Atom<'bytes>> {
        Ok(match kind {
            Type::Double => {
                let bits = u64::from_le_bytes(self.take(8)?.try_into().map_err(|_| "fixed64")?);
                counts.negative_zero += u64::from(bits == 1 << 63);
                counts.nonfinite += u64::from(!f64::from_bits(bits).is_finite());
                Atom::Float64(bits)
            }
            Type::Float => {
                let bits = u32::from_le_bytes(self.take(4)?.try_into().map_err(|_| "fixed32")?);
                counts.negative_zero += u64::from(bits == 1 << 31);
                counts.nonfinite += u64::from(!f32::from_bits(bits).is_finite());
                Atom::Float32(bits)
            }
            Type::Int64 => Atom::Int64(self.varint()?.cast_signed()),
            Type::Uint64 => Atom::Uint64(self.varint()?),
            Type::Int32 | Type::Enum => Atom::Int32(low32(self.varint()?).cast_signed()),
            Type::Fixed64 => Atom::Uint64(u64::from_le_bytes(
                self.take(8)?.try_into().map_err(|_| "fixed64")?,
            )),
            Type::Fixed32 => Atom::Uint32(u32::from_le_bytes(
                self.take(4)?.try_into().map_err(|_| "fixed32")?,
            )),
            Type::Bool => Atom::Bool(self.varint()? != 0),
            Type::String => {
                Atom::String(std::str::from_utf8(self.delimited()?).map_err(|_| "invalid UTF-8")?)
            }
            Type::Bytes => {
                let bytes = self.delimited()?;
                counts.opaque_bytes +=
                    u64::try_from(bytes.len()).map_err(|_| "byte count overflow")?;
                Atom::Bytes(bytes)
            }
            Type::Uint32 => Atom::Uint32(low32(self.varint()?)),
            Type::Sfixed32 => Atom::Int32(i32::from_le_bytes(
                self.take(4)?.try_into().map_err(|_| "sfixed32")?,
            )),
            Type::Sfixed64 => Atom::Int64(i64::from_le_bytes(
                self.take(8)?.try_into().map_err(|_| "sfixed64")?,
            )),
            Type::Sint32 => {
                let value = low32(self.varint()?);
                Atom::Int32(((value >> 1) ^ 0_u32.wrapping_sub(value & 1)).cast_signed())
            }
            Type::Sint64 => {
                let value = self.varint()?;
                Atom::Int64(((value >> 1) ^ 0_u64.wrapping_sub(value & 1)).cast_signed())
            }
            Type::Group | Type::Message => return Err("non-scalar source kind".to_owned()),
        })
    }
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "protobuf reads a 32-bit varint field as the low 32 bits of the varint"
)]
pub(super) fn low32(value: u64) -> u32 {
    value as u32
}

pub(super) fn wire_type(kind: Type) -> u8 {
    match kind {
        Type::Double | Type::Fixed64 | Type::Sfixed64 => 1,
        Type::Float | Type::Fixed32 | Type::Sfixed32 => 5,
        Type::String | Type::Message | Type::Bytes => 2,
        Type::Group => 3,
        Type::Int64
        | Type::Uint64
        | Type::Int32
        | Type::Bool
        | Type::Uint32
        | Type::Enum
        | Type::Sint32
        | Type::Sint64 => 0,
    }
}

pub(super) fn is_packable(kind: Type) -> bool {
    !matches!(
        kind,
        Type::String | Type::Group | Type::Message | Type::Bytes
    )
}

pub(super) fn parse<'bytes>(
    bytes: &'bytes [u8],
    node: usize,
    schema: &Schema,
    counts: &mut Counts,
) -> Check<State<'bytes>> {
    let mut state = State::default();
    merge(bytes, node, schema, &mut state, counts, 0)?;
    Ok(state)
}

pub(super) fn map_default(field: &Field) -> Check<Atom<'_>> {
    Ok(match field.kind() {
        Type::Int64 | Type::Sfixed64 | Type::Sint64 => Atom::Int64(0),
        Type::Uint64 | Type::Fixed64 => Atom::Uint64(0),
        Type::Int32 | Type::Sfixed32 | Type::Sint32 => Atom::Int32(0),
        Type::Fixed32 | Type::Uint32 => Atom::Uint32(0),
        Type::Bool => Atom::Bool(false),
        Type::String => Atom::String(""),
        Type::Bytes => Atom::Bytes(&[]),
        Type::Double => Atom::Float64(0),
        Type::Float => Atom::Float32(0),
        Type::Enum => Atom::Int32(*field.enum_values.first().ok_or("empty enum declaration")?),
        Type::Group | Type::Message => return Err("unsupported map scalar kind".to_owned()),
    })
}

fn merge<'bytes>(
    bytes: &'bytes [u8],
    node_index: usize,
    schema: &Schema,
    state: &mut State<'bytes>,
    counts: &mut Counts,
    depth: usize,
) -> Check<()> {
    if depth > MAX_NESTING_DEPTH {
        return Err("message depth limit".to_owned());
    }
    let node = &schema.nodes[node_index];
    let mut reader = Reader::new(bytes);
    while reader.position != bytes.len() {
        let (number, wire) = reader.tag()?;
        let Some(field) = node.fields.get(&number) else {
            reader.skip(number, wire, depth)?;
            counts.unknown += 1;
            continue;
        };
        counts.occurrences += 1;
        if let Some(fields) = &mut counts.fields {
            fields
                .entry((node_index, number))
                .or_default()
                .wire_occurrences += 1;
        }
        let kind = field.kind();
        let repeated = field.label() == Label::Repeated;
        if repeated && wire == 2 && is_packable(kind) {
            let packed = reader.delimited()?;
            let mut packed = Reader::new(packed);
            let Slot::Repeated(values) = state
                .fields
                .entry(number)
                .or_insert_with(|| Slot::Repeated(Vec::new()))
            else {
                return Err("repeated state conflict".to_owned());
            };
            while packed.position != packed.bytes.len() {
                values.push(Slot::Scalar(packed.scalar(kind, counts)?));
                counts.packed_elements += 1;
            }
            continue;
        }
        if wire != wire_type(kind) {
            return Err(format!("source wire mismatch at {}.{number}", node.name));
        }
        if let Some(oneof) = field.descriptor.oneof_index {
            state.fields.retain(|other, _| {
                *other == number || node.fields[other].descriptor.oneof_index != Some(oneof)
            });
        }
        let mut slot = if repeated {
            None
        } else {
            state.fields.remove(&number)
        };
        if let Some(child) = field.child {
            let body = if kind == Type::Group {
                reader.group(number, depth)?
            } else {
                reader.delimited()?
            };
            let child_state = if let Some(Slot::Message(child)) = &mut slot {
                child
            } else {
                slot = Some(Slot::Message(Box::default()));
                let Some(Slot::Message(child)) = &mut slot else {
                    return Err("child state conflict".to_owned());
                };
                child
            };
            merge(body, child, schema, child_state, counts, depth + 1)?;
        } else {
            slot = Some(Slot::Scalar(reader.scalar(kind, counts)?));
        }
        let slot = slot.ok_or("missing parsed slot")?;
        if repeated {
            let Slot::Repeated(values) = state
                .fields
                .entry(number)
                .or_insert_with(|| Slot::Repeated(Vec::new()))
            else {
                return Err("repeated state conflict".to_owned());
            };
            values.push(slot);
        } else {
            state.fields.insert(number, slot);
        }
    }
    Ok(())
}
