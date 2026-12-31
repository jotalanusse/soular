#[cfg(test)]
mod tests;

use std::ops::Range;

use soular_bitstream::BITS_PER_BYTE;
use soular_demo::protobuf::{WireFields, WireValue};
use soular_demo::protos::{FieldCardinality, FieldLayout, MessageLayout, ProtobufFieldKind};

use super::{
    AuditBufferId, AuditBufferKind, AuditError, AuditLedger, AuditLimitKind, AuditRegion,
    AuditRegionKind, AuditSourceLink, AuditSourceRange, AuditStatus, AuditTransform,
};

#[derive(Debug, Clone)]
pub(super) struct ByteField {
    pub message_name: &'static str,
    pub field_name: &'static str,
    pub field_number: u32,
    pub kind: ByteFieldKind,
    pub source: AuditSourceRange,
    pub root_range_bytes: Range<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ByteFieldKind {
    Bytes,
    String,
}

#[derive(Clone, Copy)]
struct MessageSite {
    buffer: AuditBufferId,
    layout: &'static MessageLayout,
    root_offset_bytes: usize,
    depth: usize,
}

struct NestedField {
    number: u32,
    field_range: Range<usize>,
    payload: Range<usize>,
    child: &'static MessageLayout,
}

#[derive(Clone, Copy)]
struct FieldSite {
    buffer: AuditBufferId,
    message_name: &'static str,
    number: u32,
}

pub(super) fn trace_protobuf(
    ledger: &mut AuditLedger,
    buffer: AuditBufferId,
    body: &[u8],
    layout: &'static MessageLayout,
) -> Result<Vec<ByteField>, AuditError> {
    let mut fields = Vec::new();
    trace_message(
        ledger,
        body,
        MessageSite {
            buffer,
            layout,
            root_offset_bytes: 0,
            depth: 0,
        },
        &mut fields,
    )?;
    Ok(fields)
}

pub(super) fn derived_buffer(
    ledger: &mut AuditLedger,
    kind: AuditBufferKind,
    size_bits: u64,
    source: AuditSourceRange,
    transform: AuditTransform,
) -> Result<AuditBufferId, AuditError> {
    let buffer = ledger.add_buffer(kind, size_bits, None)?;
    ledger.add_source_link(AuditSourceLink {
        buffer,
        target_range_bits: 0..size_bits,
        source,
        transform,
    })?;
    Ok(buffer)
}

pub(super) fn bits(size_bytes: usize) -> Result<u64, AuditError> {
    to_u64(size_bytes)?
        .checked_mul(BITS_PER_BYTE as u64)
        .ok_or(AuditError::CounterOverflow)
}

pub(super) fn to_u64(value: usize) -> Result<u64, AuditError> {
    u64::try_from(value).map_err(|_| AuditError::CounterOverflow)
}

fn trace_message(
    ledger: &mut AuditLedger,
    body: &[u8],
    site: MessageSite,
    bytes_fields: &mut Vec<ByteField>,
) -> Result<(), AuditError> {
    let MessageSite {
        buffer,
        layout,
        depth,
        ..
    } = site;
    if depth > ledger.limits().max_depth {
        return Err(AuditError::LimitExceeded {
            kind: AuditLimitKind::Depth,
            value: depth,
            limit: ledger.limits().max_depth,
        });
    }
    let mut reader = WireFields::new(body);
    while reader.position_bytes() < body.len() {
        let start_bytes = reader.position_bytes();
        let wire = reader
            .next()
            .ok_or(AuditError::InvalidProtobuf {
                buffer,
                position_bytes: start_bytes,
            })?
            .map_err(|problem| AuditError::InvalidProtobuf {
                buffer,
                position_bytes: problem.position_bytes,
            })?;
        let end_bytes = reader.position_bytes();
        let Some(field) = layout.field(wire.number) else {
            field_region(
                ledger,
                buffer,
                layout.name,
                wire.number,
                start_bytes..end_bytes,
                AuditStatus::Unknown,
            )?;
            continue;
        };
        if !matches_wire(field.kind, field.cardinality, &wire.value) {
            field_region(
                ledger,
                buffer,
                layout.name,
                wire.number,
                start_bytes..end_bytes,
                AuditStatus::Unsupported,
            )?;
            continue;
        }
        let nested = message_layout(field.kind).zip(match &wire.value {
            WireValue::LengthDelimited(range) | WireValue::Group(range) => Some(range.clone()),
            WireValue::Varint(_) | WireValue::Fixed64(_) | WireValue::Fixed32(_) => None,
        });
        if let Some((child, range)) = nested {
            trace_nested(
                ledger,
                body,
                site,
                NestedField {
                    number: field.number,
                    field_range: start_bytes..end_bytes,
                    payload: range,
                    child,
                },
                bytes_fields,
            )?;
        } else if let (
            ProtobufFieldKind::Bytes | ProtobufFieldKind::String,
            WireValue::LengthDelimited(range),
        ) = (field.kind, &wire.value)
        {
            bytes_fields.push(trace_bytes(
                ledger,
                site,
                field,
                start_bytes..end_bytes,
                range,
            )?);
        } else {
            field_region(
                ledger,
                buffer,
                layout.name,
                field.number,
                start_bytes..end_bytes,
                AuditStatus::Interpreted,
            )?;
        }
    }
    Ok(())
}

fn message_layout(kind: ProtobufFieldKind) -> Option<&'static MessageLayout> {
    match kind {
        ProtobufFieldKind::Message(layout) | ProtobufFieldKind::Group(layout) => Some(layout),
        ProtobufFieldKind::Double
        | ProtobufFieldKind::Float
        | ProtobufFieldKind::Int64
        | ProtobufFieldKind::Uint64
        | ProtobufFieldKind::Int32
        | ProtobufFieldKind::Fixed64
        | ProtobufFieldKind::Fixed32
        | ProtobufFieldKind::Bool
        | ProtobufFieldKind::String
        | ProtobufFieldKind::Bytes
        | ProtobufFieldKind::Uint32
        | ProtobufFieldKind::Enum(_)
        | ProtobufFieldKind::Sfixed32
        | ProtobufFieldKind::Sfixed64
        | ProtobufFieldKind::Sint32
        | ProtobufFieldKind::Sint64 => None,
    }
}

fn trace_bytes(
    ledger: &mut AuditLedger,
    site: MessageSite,
    field: &FieldLayout,
    field_range: Range<usize>,
    payload: &Range<usize>,
) -> Result<ByteField, AuditError> {
    let kind = if matches!(field.kind, ProtobufFieldKind::Bytes) {
        ByteFieldKind::Bytes
    } else {
        ByteFieldKind::String
    };
    split_payload(
        ledger,
        FieldSite {
            buffer: site.buffer,
            message_name: site.layout.name,
            number: field.number,
        },
        field_range,
        payload,
        if kind == ByteFieldKind::Bytes {
            AuditStatus::Opaque
        } else {
            AuditStatus::Interpreted
        },
    )?;
    let root_start = site
        .root_offset_bytes
        .checked_add(payload.start)
        .ok_or(AuditError::CounterOverflow)?;
    let root_end = site
        .root_offset_bytes
        .checked_add(payload.end)
        .ok_or(AuditError::CounterOverflow)?;
    Ok(ByteField {
        message_name: site.layout.name,
        field_name: field.name,
        field_number: field.number,
        kind,
        source: ledger.source_range(site.buffer, bits(payload.start)?..bits(payload.end)?)?,
        root_range_bytes: root_start..root_end,
    })
}

fn split_payload(
    ledger: &mut AuditLedger,
    field: FieldSite,
    field_range: Range<usize>,
    payload: &Range<usize>,
    status: AuditStatus,
) -> Result<(), AuditError> {
    let FieldSite {
        buffer,
        message_name,
        number,
    } = field;
    ledger.add_region(AuditRegion {
        buffer,
        range_bits: bits(field_range.start)?..bits(payload.start)?,
        kind: AuditRegionKind::ProtobufFieldHeader {
            message_name,
            number,
        },
        status: AuditStatus::Interpreted,
    })?;
    ledger.add_region(AuditRegion {
        buffer,
        range_bits: bits(payload.start)?..bits(payload.end)?,
        kind: AuditRegionKind::ProtobufField {
            message_name,
            number,
        },
        status,
    })?;
    if payload.end < field_range.end {
        ledger.add_region(AuditRegion {
            buffer,
            range_bits: bits(payload.end)?..bits(field_range.end)?,
            kind: AuditRegionKind::ProtobufGroupEnd {
                message_name,
                number,
            },
            status: AuditStatus::Interpreted,
        })?;
    }
    Ok(())
}

fn matches_wire(kind: ProtobufFieldKind, cardinality: FieldCardinality, value: &WireValue) -> bool {
    if cardinality == FieldCardinality::Repeated && matches!(value, WireValue::LengthDelimited(_)) {
        return !matches!(kind, ProtobufFieldKind::Group(_));
    }
    match kind {
        ProtobufFieldKind::Double | ProtobufFieldKind::Fixed64 | ProtobufFieldKind::Sfixed64 => {
            matches!(value, WireValue::Fixed64(_))
        }
        ProtobufFieldKind::Float | ProtobufFieldKind::Fixed32 | ProtobufFieldKind::Sfixed32 => {
            matches!(value, WireValue::Fixed32(_))
        }
        ProtobufFieldKind::String | ProtobufFieldKind::Message(_) | ProtobufFieldKind::Bytes => {
            matches!(value, WireValue::LengthDelimited(_))
        }
        ProtobufFieldKind::Group(_) => matches!(value, WireValue::Group(_)),
        ProtobufFieldKind::Int64
        | ProtobufFieldKind::Uint64
        | ProtobufFieldKind::Int32
        | ProtobufFieldKind::Bool
        | ProtobufFieldKind::Uint32
        | ProtobufFieldKind::Enum(_)
        | ProtobufFieldKind::Sint32
        | ProtobufFieldKind::Sint64 => matches!(value, WireValue::Varint(_)),
    }
}

fn field_region(
    ledger: &mut AuditLedger,
    buffer: AuditBufferId,
    message_name: &'static str,
    number: u32,
    range_bytes: Range<usize>,
    status: AuditStatus,
) -> Result<(), AuditError> {
    ledger.add_region(AuditRegion {
        buffer,
        range_bits: bits(range_bytes.start)?..bits(range_bytes.end)?,
        kind: AuditRegionKind::ProtobufField {
            message_name,
            number,
        },
        status,
    })
}

fn trace_nested(
    ledger: &mut AuditLedger,
    body: &[u8],
    site: MessageSite,
    field: NestedField,
    bytes_fields: &mut Vec<ByteField>,
) -> Result<(), AuditError> {
    split_payload(
        ledger,
        FieldSite {
            buffer: site.buffer,
            message_name: site.layout.name,
            number: field.number,
        },
        field.field_range,
        &field.payload,
        AuditStatus::Delegated,
    )?;
    let source = ledger.source_range(
        site.buffer,
        bits(field.payload.start)?..bits(field.payload.end)?,
    )?;
    let child_buffer = derived_buffer(
        ledger,
        AuditBufferKind::Protobuf {
            message_name: field.child.name,
        },
        bits(field.payload.len())?,
        source,
        AuditTransform::Direct,
    )?;
    let root_start = site
        .root_offset_bytes
        .checked_add(field.payload.start)
        .ok_or(AuditError::CounterOverflow)?;
    trace_message(
        ledger,
        &body[field.payload],
        MessageSite {
            buffer: child_buffer,
            layout: field.child,
            root_offset_bytes: root_start,
            depth: site.depth + 1,
        },
        bytes_fields,
    )
}
