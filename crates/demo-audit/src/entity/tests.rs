use std::sync::Arc;

use prost::Message;
use soular_demo::entities::{
    ClassFilter, DecodeMode, EntityOptions, FieldDefinition, Schema, SendTables,
    SerializerDefinition, ServerSettings,
};
use soular_demo::protos::{CsvcMsgPacketEntities, ProtoSet};
use soular_test_support::field_path_codes::{FINISH, PLUS_ONE};
use soular_test_support::{BitWriter, TestResult};

use super::*;
use crate::wire::trace_protobuf;
use crate::{AuditBatch, AuditLimits, AuditPhysicalSource};

#[derive(Default)]
struct Values {
    words: Vec<u32>,
}

impl AuditObserver for Values {
    fn observe_entity(
        &mut self,
        _source: crate::AuditBufferKey,
        observation: &EntityObservation<'_>,
    ) {
        if let EntityObservation::FieldValue {
            value: Some(FieldValue::Float(value)),
            ..
        } = observation
        {
            self.words.push(value.to_bits());
        }
    }
}

fn field(name: &str, kind: &str, width_bits: Option<i32>) -> FieldDefinition {
    FieldDefinition {
        name: name.to_owned(),
        field_type: kind.to_owned(),
        send_node: None,
        serializer: None,
        polymorphic_types: Vec::new(),
        encoder: None,
        value_serializer: None,
        width_bits,
        low: None,
        high: None,
        encode_flags: None,
    }
}

fn entities(options: EntityOptions) -> TestResult<(Entities, BaselineOrigins)> {
    let schema = Schema::build(
        SendTables {
            serializers: vec![SerializerDefinition {
                name: "CTestAudit".to_owned(),
                version: 0,
                fields: vec![
                    field("m_iHealth", "int32", None),
                    field("m_flValue", "float32", Some(32)),
                ],
            }],
            coordinate_parameters: None,
        },
        vec!["CTestAudit".to_owned()],
        ServerSettings {
            class_count: Some(1),
            ..ServerSettings::default()
        },
    )?;
    let mut entities = Entities::new(Arc::new(schema), options)?;
    entities.set_instance_baseline(ClassId(0), Some(Arc::from([1])));
    let mut prior = AuditLedger::new(0, AuditLimits::default());
    let buffer = prior.add_buffer(
        AuditBufferKind::FileFragment,
        8,
        Some(AuditPhysicalSource {
            offset_bytes: 0,
            size_bytes: 1,
        }),
    )?;
    prior.add_region(AuditRegion {
        buffer,
        range_bits: 0..8,
        kind: AuditRegionKind::Payload,
        status: AuditStatus::Interpreted,
    })?;
    let source = prior.source_range(buffer, 0..8)?;
    prior.finish()?;
    let mut origins = BaselineOrigins::new();
    origins.encoded.insert(ClassId(0), source);
    Ok((entities, origins))
}

fn values() -> BitWriter {
    let mut fields = BitWriter::new();
    fields
        .write_code(PLUS_ONE)
        .write_code(PLUS_ONE)
        .write_code(FINISH)
        .write_signed_varint(7)
        .write_bits(0x8000_0000, 32);
    fields
}

fn create(index: u32) -> TestResult<Vec<u8>> {
    let fields = values();
    let mut data = BitWriter::new();
    data.write_ubitvar(index)
        .write_bits(2, 2)
        .write_bits(0, 1)
        .write_bits(42, 17)
        .write_uvarint(0)
        .append_writer(&fields);
    Ok(CsvcMsgPacketEntities {
        updated_entries: Some(1),
        legacy_is_delta: Some(true),
        entity_data: Some(data.into_bytes()),
        serialized_entities: Some(vec![u8::try_from(fields.size_bits())?]),
        ..CsvcMsgPacketEntities::default()
    }
    .encode_to_vec())
}

fn audit(
    entities: &mut Entities,
    origins: &mut BaselineOrigins,
    batch_id: u64,
    body: &[u8],
    observer: &mut Values,
) -> TestResult<AuditBatch> {
    let mut ledger = AuditLedger::new(batch_id, AuditLimits::default());
    let root = ledger.add_buffer(
        AuditBufferKind::FileFragment,
        bits(body.len())?,
        Some(AuditPhysicalSource {
            offset_bytes: batch_id,
            size_bytes: u64::try_from(body.len())?,
        }),
    )?;
    let layout = ProtoSet::ALL[0]
        .message_type("CSVCMsg_PacketEntities")
        .ok_or("missing entity layout")?
        .layout;
    let fields = trace_protobuf(&mut ledger, root, body, layout)?;
    EntityAudit {
        ledger: &mut ledger,
        root,
        bytes_fields: &fields,
        origins,
    }
    .apply_observed(entities, body, observer)?;
    Ok(ledger.finish()?)
}

#[test]
fn entity_source_spans_and_cached_baselines_keep_observation_separate_from_inheritance()
-> TestResult {
    let (mut entities, mut origins) = entities(EntityOptions::default())?;
    let mut ordinary = entities.clone();
    let body = create(5)?;
    ordinary.apply(&body)?;
    let mut observed = Values::default();
    let batch = audit(&mut entities, &mut origins, 16, &body, &mut observed)?;
    assert_eq!(ordinary.differences_from(&entities), []);
    assert_eq!(observed.words, [0x8000_0000]);
    let data = batch
        .buffers()
        .iter()
        .find(|buffer| buffer.kind == AuditBufferKind::EntityData)
        .ok_or("missing entity data")?;
    let ranges = batch
        .regions()
        .iter()
        .filter(|region| region.buffer == data.key.buffer)
        .map(|region| region.range_bits.clone())
        .collect::<Vec<_>>();
    assert_eq!(ranges, [0..34, 34..38, 38..46, 46..78, 78..80]);
    assert!(batch.regions().iter().any(|region| matches!(
        region.kind,
        AuditRegionKind::EntityValue {
            negative_zero_components: 1,
            value_kind: AuditValueKind::Float32,
            ..
        }
    )));
    assert_eq!(batch.diagnostics(), []);
    let body = create(6)?;
    let batch = audit(
        &mut entities,
        &mut origins,
        128,
        &body,
        &mut Values::default(),
    )?;
    assert!(batch.references().iter().any(|reference| {
        matches!(
            reference.kind,
            AuditReferenceKind::Baseline {
                was_cached: true,
                origin: AuditBaselineOrigin::Decoded,
                ..
            }
        ) && reference
            .source
            .as_ref()
            .is_some_and(|source| source.buffer.batch_id == 16)
    }));
    assert!(
        batch
            .buffers()
            .iter()
            .all(|buffer| !matches!(buffer.kind, AuditBufferKind::InstanceBaseline { .. }))
    );
    Ok(())
}

#[test]
fn tracing_after_an_unobserved_cache_fill_never_claims_baseline_values_were_seen() -> TestResult {
    let (mut entities, mut origins) = entities(EntityOptions::default())?;
    entities.apply(&create(5)?)?;
    let batch = audit(
        &mut entities,
        &mut origins,
        16,
        &create(6)?,
        &mut Values::default(),
    )?;
    assert!(batch.references().iter().any(|reference| matches!(
        reference.kind,
        AuditReferenceKind::Baseline {
            origin: AuditBaselineOrigin::Unobserved,
            ..
        }
    )));
    assert!(
        batch
            .diagnostics()
            .iter()
            .any(|diagnostic| diagnostic.kind == AuditDiagnosticKind::CachedBaselineUnobserved)
    );
    Ok(())
}

#[test]
fn lenient_rollback_discards_provisional_values_before_classifying_the_exact_skip() -> TestResult {
    let (mut entities, mut origins) = entities(EntityOptions {
        mode: DecodeMode::Lenient,
        ..EntityOptions::default()
    })?;
    entities.apply(&create(5)?)?;
    let mut fields = BitWriter::new();
    fields
        .write_code(PLUS_ONE)
        .write_code(PLUS_ONE)
        .write_code(FINISH)
        .write_signed_varint(99)
        .write_bits(0xab, 8);
    let mut data = BitWriter::new();
    data.write_ubitvar(5)
        .write_bits(0, 2)
        .append_writer(&fields);
    let body = CsvcMsgPacketEntities {
        updated_entries: Some(1),
        legacy_is_delta: Some(true),
        entity_data: Some(data.into_bytes()),
        serialized_entities: Some(vec![u8::try_from(fields.size_bits())?]),
        ..CsvcMsgPacketEntities::default()
    }
    .encode_to_vec();
    let mut ordinary = entities.clone();
    ordinary.apply(&body)?;
    let batch = audit(
        &mut entities,
        &mut origins,
        16,
        &body,
        &mut Values::default(),
    )?;
    assert_eq!(ordinary.differences_from(&entities), []);
    let data = batch
        .buffers()
        .iter()
        .find(|buffer| buffer.kind == AuditBufferKind::EntityData)
        .ok_or("missing entity data")?;
    let regions = batch
        .regions()
        .iter()
        .filter(|region| region.buffer == data.key.buffer)
        .collect::<Vec<_>>();
    assert_eq!(
        regions
            .iter()
            .map(|region| region.range_bits.clone())
            .collect::<Vec<_>>(),
        [0..8, 8..36, 36..40]
    );
    assert_eq!(
        regions[1].status,
        AuditStatus::Unqualified(AuditUnqualifiedReason::DecoderError)
    );
    Ok(())
}

#[test]
fn filtered_entity_payloads_have_explicit_ranges_without_value_or_baseline_claims() -> TestResult {
    let (mut entities, mut origins) = entities(EntityOptions {
        classes: ClassFilter::only(std::iter::empty::<&str>()),
        ..EntityOptions::default()
    })?;
    let batch = audit(
        &mut entities,
        &mut origins,
        16,
        &create(5)?,
        &mut Values::default(),
    )?;
    assert!(
        batch
            .regions()
            .iter()
            .any(|region| region.status == AuditStatus::Filtered && region.range_bits == (34..78))
    );
    assert_eq!(batch.references(), []);
    assert!(
        batch
            .regions()
            .iter()
            .all(|region| !matches!(region.kind, AuditRegionKind::EntityValue { .. }))
    );
    Ok(())
}
