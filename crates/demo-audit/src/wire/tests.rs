use soular_demo::protos::{FieldLayout, ProtoSet};
use soular_test_support::TestResult;

use super::*;
use crate::{AuditLimitKind, AuditLimits, AuditPhysicalSource};

static GROUP_CHILD: MessageLayout = MessageLayout {
    name: "GroupChild",
    fields: &[FieldLayout {
        number: 1,
        name: "value",
        kind: ProtobufFieldKind::Uint32,
        cardinality: FieldCardinality::Optional,
        oneof_index: None,
    }],
    is_map_entry: false,
    has_required_fields: false,
};

static GROUP_PARENT: MessageLayout = MessageLayout {
    name: "GroupParent",
    fields: &[FieldLayout {
        number: 1,
        name: "group",
        kind: ProtobufFieldKind::Group(&GROUP_CHILD),
        cardinality: FieldCardinality::Optional,
        oneof_index: None,
    }],
    is_map_entry: false,
    has_required_fields: false,
};

fn input(ledger: &mut AuditLedger, size_bytes: usize) -> Result<AuditBufferId, AuditError> {
    ledger.add_buffer(
        AuditBufferKind::FileFragment,
        bits(size_bytes)?,
        Some(AuditPhysicalSource {
            offset_bytes: 16,
            size_bytes: u64::try_from(size_bytes).map_err(|_| AuditError::CounterOverflow)?,
        }),
    )
}

#[test]
fn literal_nonminimal_headers_and_opaque_unknown_fields_have_exact_ranges() -> TestResult {
    let mut ledger = AuditLedger::new(16, AuditLimits::default());
    let body = [138, 0, 130, 0, 0, 255, 160, 6, 1];
    let root = input(&mut ledger, body.len())?;
    let layout = ProtoSet::ALL[0]
        .message_type("CMsgServerUserCmd")
        .ok_or("source layout")?
        .layout;
    let byte_fields = trace_protobuf(&mut ledger, root, &body, layout)?;
    assert_eq!(byte_fields.len(), 1);
    assert_eq!(byte_fields[0].message_name, "CMsgServerUserCmd");
    assert_eq!(byte_fields[0].field_name, "data");
    assert_eq!(byte_fields[0].field_number, 1);
    assert_eq!(byte_fields[0].kind, ByteFieldKind::Bytes);
    assert_eq!(byte_fields[0].source.range_bits, 32..48);
    assert_eq!(byte_fields[0].root_range_bytes, 4..6);
    let batch = ledger.finish()?;
    let regions = batch
        .regions()
        .iter()
        .map(|region| (region.range_bits.clone(), region.status))
        .collect::<Vec<_>>();
    assert_eq!(
        regions,
        [
            (0..32, AuditStatus::Interpreted),
            (32..48, AuditStatus::Opaque),
            (48..72, AuditStatus::Unknown)
        ]
    );
    assert_eq!(batch.physical_size_bits()?, 72);
    Ok(())
}

#[test]
fn nested_groups_partition_start_body_and_end_without_physical_double_counting() -> TestResult {
    let mut ledger = AuditLedger::new(16, AuditLimits::default());
    let body = [11, 8, 1, 12];
    let root = input(&mut ledger, body.len())?;
    assert_eq!(
        trace_protobuf(&mut ledger, root, &body, &GROUP_PARENT)?.len(),
        0
    );
    let batch = ledger.finish()?;
    assert_eq!(batch.buffers().len(), 2);
    assert_eq!(batch.source_links()[0].source.range_bits, 8..24);
    assert_eq!(
        batch
            .regions()
            .iter()
            .map(|region| (region.buffer.0, region.range_bits.clone()))
            .collect::<Vec<_>>(),
        [(0, 0..8), (0, 8..24), (0, 24..32), (1, 0..16)]
    );
    assert_eq!(batch.physical_size_bits()?, 32);
    Ok(())
}

#[test]
fn malformed_children_and_nesting_limits_never_seal_as_complete() -> TestResult {
    let mut ledger = AuditLedger::new(16, AuditLimits::default());
    let root = input(&mut ledger, 3)?;
    assert!(matches!(
        trace_protobuf(&mut ledger, root, &[11, 8, 12], &GROUP_PARENT),
        Err(AuditError::InvalidProtobuf { .. })
    ));
    let mut ledger = AuditLedger::new(
        16,
        AuditLimits {
            max_depth: 0,
            ..AuditLimits::default()
        },
    );
    let root = input(&mut ledger, 4)?;
    assert_eq!(
        trace_protobuf(&mut ledger, root, &[11, 8, 1, 12], &GROUP_PARENT)
            .err()
            .ok_or("expected rejection")?,
        AuditError::LimitExceeded {
            kind: AuditLimitKind::Depth,
            value: 1,
            limit: 0
        }
    );
    Ok(())
}
