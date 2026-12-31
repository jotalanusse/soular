use std::ops::Range;

use soular_demo::ids::RowIndex;
use soular_demo::protobuf::{WireFields, WireValue};
use soular_demo::protos::{MessageLayout, ProtoSet, ProtobufFieldKind};

use super::string_table::{RowOrigins, SnapshotSources};
use super::wire::ByteField;
use super::{AuditBufferId, AuditError, AuditLimitKind, AuditLimits};

pub(super) fn snapshot_sources(
    proto_set: ProtoSet,
    limits: AuditLimits,
    buffer: AuditBufferId,
    body: &[u8],
    fields: &[ByteField],
) -> Result<SnapshotSources, AuditError> {
    let limit = limits.max_row_origins;
    let layout = message_layout(proto_set, "CDemoFullPacket")?;
    let (snapshot_number, snapshot_layout) = child_field(layout, "string_table")?;
    let (table_number, table_layout) = child_field(snapshot_layout, "tables")?;
    let (row_number, row_layout) = child_field(table_layout, "items")?;
    let key_number = field_number(row_layout, "str")?;
    let value_number = field_number(row_layout, "data")?;
    let mut sources = SnapshotSources::default();
    let mut table_index = 0;
    for snapshot in spans(body, 0, snapshot_number, buffer)? {
        for table in spans(
            &body[snapshot.clone()],
            snapshot.start,
            table_number,
            buffer,
        )? {
            for (row_index, row) in spans(&body[table.clone()], table.start, row_number, buffer)?
                .into_iter()
                .enumerate()
            {
                if sources.rows.len() >= limit {
                    return Err(AuditError::LimitExceeded {
                        kind: AuditLimitKind::RowOrigins,
                        value: sources.rows.len().saturating_add(1),
                        limit,
                    });
                }
                let key = spans(&body[row.clone()], row.start, key_number, buffer)?
                    .into_iter()
                    .last();
                let value = spans(&body[row.clone()], row.start, value_number, buffer)?
                    .into_iter()
                    .last();
                let source = |range: Option<Range<usize>>| {
                    range
                        .and_then(|range| {
                            fields.iter().find(|field| field.root_range_bytes == range)
                        })
                        .map(|field| field.source.clone())
                };
                sources.rows.insert(
                    (
                        table_index,
                        RowIndex(
                            u32::try_from(row_index).map_err(|_| AuditError::CounterOverflow)?,
                        ),
                    ),
                    RowOrigins {
                        key: source(key),
                        value: source(value),
                    },
                );
            }
            table_index += 1;
        }
    }
    Ok(sources)
}

pub(super) fn message_layout(
    proto_set: ProtoSet,
    message_name: &'static str,
) -> Result<&'static MessageLayout, AuditError> {
    proto_set
        .message_type(message_name)
        .map(|message| message.layout)
        .ok_or(AuditError::MissingMessageType { message_name })
}

fn child_field(
    layout: &'static MessageLayout,
    name: &'static str,
) -> Result<(u32, &'static MessageLayout), AuditError> {
    let field = layout
        .fields
        .iter()
        .find(|field| field.name == name)
        .ok_or(AuditError::MissingLayoutField {
            message_name: layout.name,
            field_name: name,
        })?;
    let ProtobufFieldKind::Message(child) = field.kind else {
        return Err(AuditError::MissingLayoutField {
            message_name: layout.name,
            field_name: name,
        });
    };
    Ok((field.number, child))
}

fn field_number(layout: &MessageLayout, name: &'static str) -> Result<u32, AuditError> {
    layout
        .fields
        .iter()
        .find(|field| field.name == name)
        .map(|field| field.number)
        .ok_or(AuditError::MissingLayoutField {
            message_name: layout.name,
            field_name: name,
        })
}

fn spans(
    body: &[u8],
    root_offset_bytes: usize,
    number: u32,
    buffer: AuditBufferId,
) -> Result<Vec<Range<usize>>, AuditError> {
    let mut ranges = Vec::new();
    for wire in WireFields::new(body) {
        let wire = wire.map_err(|problem| AuditError::InvalidProtobuf {
            buffer,
            position_bytes: root_offset_bytes.saturating_add(problem.position_bytes),
        })?;
        if wire.number != number {
            continue;
        }
        let WireValue::LengthDelimited(range) = wire.value else {
            return Err(AuditError::InvalidProtobuf {
                buffer,
                position_bytes: root_offset_bytes,
            });
        };
        let start = root_offset_bytes
            .checked_add(range.start)
            .ok_or(AuditError::CounterOverflow)?;
        let end = root_offset_bytes
            .checked_add(range.end)
            .ok_or(AuditError::CounterOverflow)?;
        ranges.push(start..end);
    }
    Ok(ranges)
}
