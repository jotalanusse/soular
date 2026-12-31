use prost::Message;
use soular_demo::protos::c_demo_string_tables::{ItemsT, TableT};
use soular_demo::protos::{
    CDemoFullPacket, CDemoStringTables, CsvcMsgUpdateStringTable, ProtoSet,
    v6711::CsvcMsgCreateStringTable,
};
use soular_test_support::{BitWriter, TestResult};

use super::*;
use crate::snapshot::{message_layout, snapshot_sources};
use crate::wire::trace_protobuf;
use crate::{AuditBatch, AuditLimitKind, AuditLimits, AuditPhysicalSource, InvalidObservationKind};

fn create(entries: Vec<u8>, entry_count: i32) -> Vec<u8> {
    CsvcMsgCreateStringTable {
        name: Some("names".to_owned()),
        num_entries: Some(entry_count),
        string_data: Some(entries),
        using_varint_bitcounts: Some(true),
        ..CsvcMsgCreateStringTable::default()
    }
    .encode_to_vec()
}

fn audit(
    tables: &mut StringTables,
    origins: &mut TableOrigins,
    batch_id: u64,
    message: StringTableMessage,
    body: &[u8],
) -> TestResult<(AuditBatch, bool)> {
    let mut ledger = AuditLedger::new(batch_id, AuditLimits::default());
    let root = ledger.add_buffer(
        AuditBufferKind::FileFragment,
        bits(body.len())?,
        Some(AuditPhysicalSource {
            offset_bytes: batch_id,
            size_bytes: u64::try_from(body.len())?,
        }),
    )?;
    let name = match message {
        StringTableMessage::Create => "CSVCMsg_CreateStringTable",
        StringTableMessage::Update => "CSVCMsg_UpdateStringTable",
        StringTableMessage::ClearAll => "CSVCMsg_ClearAllStringTables",
    };
    let fields = trace_protobuf(
        &mut ledger,
        root,
        body,
        ProtoSet::V6711
            .message_type(name)
            .ok_or("missing table layout")?
            .layout,
    )?;
    let was_applied = StringTableAudit {
        ledger: &mut ledger,
        root,
        bytes_fields: &fields,
        origins,
    }
    .apply(tables, message, body)?;
    Ok((ledger.finish()?, was_applied))
}

fn dictionary_entries() -> Vec<u8> {
    let mut writer = BitWriter::new();
    writer
        .write_bit(true)
        .write_bit(true)
        .write_bit(false)
        .write_bytes(b"alpha\0")
        .write_bit(true)
        .write_ubitvar(1)
        .write_bits(7, 8)
        .write_bit(true)
        .write_bit(true)
        .write_bit(true)
        .write_bits(0, 5)
        .write_bits(2, 5)
        .write_bytes(b"z\0")
        .write_bit(false);
    writer.into_bytes()
}

#[test]
fn dictionary_keys_and_inherited_rows_link_exact_origins_without_inventing_value_inheritance()
-> TestResult {
    let body = create(dictionary_entries(), 2);
    let mut tables = StringTables::new(ProtoSet::V6711);
    let mut ordinary = tables.clone();
    ordinary.apply(StringTableMessage::Create, &body)?;
    let mut origins = TableOrigins::default();
    let (batch, was_applied) = audit(
        &mut tables,
        &mut origins,
        16,
        StringTableMessage::Create,
        &body,
    )?;
    assert!(was_applied);
    assert_eq!(
        ordinary.iter().collect::<Vec<_>>(),
        tables.iter().collect::<Vec<_>>()
    );
    assert_eq!(batch.diagnostics(), []);
    let dictionary = batch
        .source_links()
        .iter()
        .filter(|link| link.transform == AuditTransform::Dictionary)
        .collect::<Vec<_>>();
    assert_eq!(dictionary.len(), 3);
    assert!(
        dictionary
            .iter()
            .any(|link| link.target_range_bits == (0..16))
    );
    assert!(
        dictionary
            .iter()
            .any(|link| link.target_range_bits == (16..24))
    );
    assert_eq!(origins.rows.len(), 2);
    let key = origins.rows[&(TableId(0), RowIndex(0))]
        .key
        .clone()
        .ok_or("missing first key")?;
    assert!(origins.rows[&(TableId(0), RowIndex(0))].value.is_some());
    let body = CsvcMsgUpdateStringTable {
        table_id: Some(0),
        num_changed_entries: Some(1),
        string_data: Some(vec![1]),
    }
    .encode_to_vec();
    ordinary.apply(StringTableMessage::Update, &body)?;
    let (batch, was_applied) = audit(
        &mut tables,
        &mut origins,
        32,
        StringTableMessage::Update,
        &body,
    )?;
    assert!(was_applied);
    assert_eq!(
        ordinary.iter().collect::<Vec<_>>(),
        tables.iter().collect::<Vec<_>>()
    );
    assert_eq!(
        origins.rows[&(TableId(0), RowIndex(0))].key,
        Some(key.clone())
    );
    assert_eq!(origins.rows[&(TableId(0), RowIndex(0))].value, None);
    assert!(
        batch
            .references()
            .iter()
            .any(|reference| reference.source.as_ref() == Some(&key))
    );
    Ok(())
}

#[test]
fn fixed_bit_values_preserve_partial_and_empty_extents() -> TestResult {
    for width in [0, 2] {
        let mut entries = BitWriter::new();
        entries
            .write_bit(true)
            .write_bit(false)
            .write_bit(true)
            .write_bits(3, usize::try_from(width)?);
        let body = CsvcMsgCreateStringTable {
            name: Some("names".to_owned()),
            num_entries: Some(1),
            user_data_fixed_size: Some(true),
            user_data_size_bits: Some(width),
            string_data: Some(entries.into_bytes()),
            ..CsvcMsgCreateStringTable::default()
        }
        .encode_to_vec();
        let mut tables = StringTables::new(ProtoSet::V6711);
        let mut origins = TableOrigins::default();
        let (batch, was_applied) = audit(
            &mut tables,
            &mut origins,
            16,
            StringTableMessage::Create,
            &body,
        )?;
        assert!(was_applied);
        let source = origins.rows[&(TableId(0), RowIndex(0))]
            .value
            .as_ref()
            .ok_or("empty written values must remain present")?;
        assert_eq!(source.range_bits.end, if width == 0 { 0 } else { 8 });
        let link = batch
            .source_links()
            .iter()
            .find(|link| link.buffer == source.buffer.buffer)
            .ok_or("missing value transform")?;
        assert_eq!(link.source.range_bits, 3..3 + u64::try_from(width)?);
        assert_eq!(
            link.transform,
            if width == 0 {
                AuditTransform::BitCopy
            } else {
                AuditTransform::BitPacking
            }
        );
    }
    Ok(())
}

#[test]
fn nested_snappy_transforms_and_failed_row_rollbacks_seal_complete_partitions() -> TestResult {
    let mut entries = BitWriter::new();
    entries
        .write_bit(true)
        .write_bit(true)
        .write_bit(false)
        .write_bytes(b"a\0")
        .write_bit(true)
        .write_bit(true)
        .write_ubitvar(5)
        .write_bytes(&[3, 8, 7, 9, 11]);
    let entries = entries.into_bytes();
    assert_eq!(entries.len(), 9);
    let mut encoded = vec![9, 32];
    encoded.extend_from_slice(&entries);
    let mut message = CsvcMsgCreateStringTable {
        name: Some("names".to_owned()),
        num_entries: Some(1),
        flags: Some(1),
        string_data: Some(encoded),
        data_compressed: Some(true),
        using_varint_bitcounts: Some(true),
        ..CsvcMsgCreateStringTable::default()
    };
    let mut tables = StringTables::new(ProtoSet::V6711);
    let mut origins = TableOrigins::default();
    let (batch, was_applied) = audit(
        &mut tables,
        &mut origins,
        16,
        StringTableMessage::Create,
        &message.encode_to_vec(),
    )?;
    assert!(was_applied);
    assert_eq!(
        batch
            .source_links()
            .iter()
            .filter(|link| link.transform == AuditTransform::Snappy)
            .count(),
        2
    );
    assert_eq!(batch.diagnostics(), []);
    let mut invalid = BitWriter::new();
    invalid
        .write_bit(true)
        .write_bit(true)
        .write_bit(false)
        .write_bytes(b"b\0")
        .write_bit(true)
        .write_bit(true)
        .write_ubitvar(2)
        .write_bytes(&[3, 255]);
    message.name = Some("broken".to_owned());
    message.string_data = Some(invalid.into_bytes());
    message.data_compressed = Some(false);
    let before = origins.rows.clone();
    let (batch, was_applied) = audit(
        &mut tables,
        &mut origins,
        32,
        StringTableMessage::Create,
        &message.encode_to_vec(),
    )?;
    assert!(!was_applied);
    assert_eq!(origins.rows.len(), before.len());
    assert!(
        batch
            .diagnostics()
            .iter()
            .any(|diagnostic| diagnostic.kind == AuditDiagnosticKind::StringTableRejected)
    );
    assert!(
        batch.regions().iter().any(|region| region.status
            == AuditStatus::Unqualified(AuditUnqualifiedReason::DecoderError))
    );
    Ok(())
}

fn snapshot_body() -> Vec<u8> {
    let mut body = CDemoFullPacket {
        string_table: Some(CDemoStringTables {
            tables: vec![TableT {
                table_name: Some("names".to_owned()),
                items: vec![ItemsT {
                    str: Some("new".to_owned()),
                    data: Some(vec![17]),
                }],
                ..TableT::default()
            }],
        }),
        packet: None,
    }
    .encode_to_vec();
    let fragment = CDemoFullPacket {
        string_table: Some(CDemoStringTables {
            tables: vec![TableT {
                table_name: Some("names".to_owned()),
                items: vec![ItemsT {
                    str: Some("last".to_owned()),
                    data: Some(Vec::new()),
                }],
                ..TableT::default()
            }],
        }),
        packet: None,
    }
    .encode_to_vec();
    body.extend_from_slice(&fragment);
    body
}

#[test]
fn snapshot_rows_join_by_ordinal_and_last_scalar_occurrence() -> TestResult {
    let mut tables = StringTables::new(ProtoSet::V6711);
    tables.apply(StringTableMessage::Create, &create(dictionary_entries(), 2))?;
    let body = snapshot_body();
    let mut ledger = AuditLedger::new(16, AuditLimits::default());
    let root = ledger.add_buffer(
        AuditBufferKind::FileFragment,
        bits(body.len())?,
        Some(AuditPhysicalSource {
            offset_bytes: 16,
            size_bytes: u64::try_from(body.len())?,
        }),
    )?;
    let fields = trace_protobuf(
        &mut ledger,
        root,
        &body,
        ProtoSet::V6711
            .message_type("CDemoFullPacket")
            .ok_or("missing snapshot layout")?
            .layout,
    )?;
    let sources = snapshot_sources(
        ProtoSet::V6711,
        AuditLimits::default(),
        root,
        &body,
        &fields,
    )?;
    assert_eq!(sources.rows.len(), 2);
    let snapshot = StringTableSnapshot::from(
        soular_demo::protos::decode::<CDemoFullPacket>(&body)?
            .string_table
            .ok_or("missing decoded snapshot")?,
    );
    let mut ordinary = tables.clone();
    ordinary.restore(&snapshot)?;
    let mut origins = TableOrigins::default();
    let was_applied = StringTableAudit {
        ledger: &mut ledger,
        root,
        bytes_fields: &fields,
        origins: &mut origins,
    }
    .restore(&mut tables, &snapshot, &sources)?;
    assert!(was_applied);
    assert_eq!(
        ordinary.iter().collect::<Vec<_>>(),
        tables.iter().collect::<Vec<_>>()
    );
    assert_eq!(origins.rows.len(), 1);
    let value = origins.rows[&(TableId(0), RowIndex(0))]
        .value
        .as_ref()
        .ok_or("present empty snapshot value lost")?;
    assert!(value.range_bits.is_empty());
    let batch = ledger.finish()?;
    assert_eq!(batch.diagnostics(), []);
    assert!(
        batch
            .regions()
            .iter()
            .any(|region| matches!(region.kind, AuditRegionKind::StringTableKey { .. }))
    );
    Ok(())
}

#[test]
fn retained_origin_limits_fail_before_publishing_any_staged_rows() -> TestResult {
    let body = create(dictionary_entries(), 2);
    let mut ledger = AuditLedger::new(
        16,
        AuditLimits {
            max_row_origins: 1,
            ..AuditLimits::default()
        },
    );
    let root = ledger.add_buffer(
        AuditBufferKind::FileFragment,
        bits(body.len())?,
        Some(AuditPhysicalSource {
            offset_bytes: 16,
            size_bytes: u64::try_from(body.len())?,
        }),
    )?;
    let fields = trace_protobuf(
        &mut ledger,
        root,
        &body,
        ProtoSet::V6711
            .message_type("CSVCMsg_CreateStringTable")
            .ok_or("missing create layout")?
            .layout,
    )?;
    let mut tables = StringTables::new(ProtoSet::V6711);
    let mut origins = TableOrigins::default();
    origins
        .rows
        .insert((TableId(9), RowIndex(7)), RowOrigins::default());
    let result = StringTableAudit {
        ledger: &mut ledger,
        root,
        bytes_fields: &fields,
        origins: &mut origins,
    }
    .apply(&mut tables, StringTableMessage::Create, &body);
    assert_eq!(
        result,
        Err(AuditError::LimitExceeded {
            kind: AuditLimitKind::RowOrigins,
            value: 3,
            limit: 1
        })
    );
    assert_eq!(origins.rows.len(), 1);
    assert!(origins.rows.contains_key(&(TableId(9), RowIndex(7))));
    Ok(())
}

#[test]
fn snapshot_row_origins_stop_at_their_limit() -> TestResult {
    let body = snapshot_body();
    let mut ledger = AuditLedger::new(16, AuditLimits::default());
    let root = ledger.add_buffer(
        AuditBufferKind::FileFragment,
        bits(body.len())?,
        Some(AuditPhysicalSource {
            offset_bytes: 16,
            size_bytes: u64::try_from(body.len())?,
        }),
    )?;
    let fields = trace_protobuf(
        &mut ledger,
        root,
        &body,
        ProtoSet::V6711
            .message_type("CDemoFullPacket")
            .ok_or("missing snapshot layout")?
            .layout,
    )?;
    let limits = AuditLimits {
        max_row_origins: 1,
        ..AuditLimits::default()
    };
    assert!(matches!(
        snapshot_sources(ProtoSet::V6711, limits, root, &body, &fields),
        Err(AuditError::LimitExceeded {
            kind: AuditLimitKind::RowOrigins,
            value: 2,
            limit: 1
        })
    ));
    Ok(())
}

#[test]
fn a_commit_without_a_begun_row_breaks_the_observer_protocol() -> TestResult {
    let mut ledger = AuditLedger::new(16, AuditLimits::default());
    let root = ledger.add_buffer(AuditBufferKind::FileFragment, 0, None)?;
    let mut origins = TableOrigins::default();
    let mut adapter = Adapter::new(
        StringTableAudit {
            ledger: &mut ledger,
            root,
            bytes_fields: &[],
            origins: &mut origins,
        },
        None,
    );
    assert_eq!(
        adapter.commit(StringTableRowId {
            table_id: TableId(0),
            row_index: RowIndex(0),
            entry_index: 0,
        }),
        Err(AuditError::InvalidObservation {
            buffer: root,
            kind: InvalidObservationKind::CommitWithoutRow,
        })
    );
    Ok(())
}

#[test]
fn a_message_type_the_proto_set_lacks_is_named() {
    assert_eq!(
        message_layout(ProtoSet::V6711, "CDemoNoSuchMessage").err(),
        Some(AuditError::MissingMessageType {
            message_name: "CDemoNoSuchMessage",
        })
    );
}
