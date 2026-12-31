mod recording;

use soular_entities::{
    ClassFilter, EntityBufferId, EntityCreateHeader, EntityEntryOperation, EntityObservation,
    EntityObserver, EntitySkipReason, EntitySpanKind, OwnedFieldValue, PreviousValues,
};

use super::*;
use recording::{Recording, ranges};

struct Disabled;

impl EntityObserver for Disabled {
    const IS_ENABLED: bool = false;

    fn observe(&mut self, _observation: EntityObservation<'_>) {
        panic!("a disabled observer was called");
    }
}

fn health(value: i64) -> BitWriter {
    let mut fields = BitWriter::new();
    fields
        .write_code(PLUS_ONE)
        .write_code(FINISH)
        .write_signed_varint(value);
    fields
}

#[test]
fn independent_wire_ranges_partition_each_buffer_and_borrow_actual_values() -> TestResult {
    let mut entities = entities()?;
    entities.set_instance_baseline(ClassId(0), Some(Arc::from([0x52, 0xf8])));
    let body = EntityPacket::new().create(5, &first_field_values()).body();
    let mut message = CsvcMsgPacketEntities::decode(body.as_slice())?;
    message.entity_data.as_mut().ok_or("missing entity data")?[3] |= 0xa8;
    let body = message.encode_to_vec();
    let mut recording = Recording::default();
    entities.apply_with_observer(&body, &mut recording)?;
    recording.assert_partition(&body);
    assert_eq!(
        ranges(&recording, EntityBufferId::EntityData),
        [0..34, 34..40, 40..48, 48..80, 80..88, 88..96]
    );
    assert_eq!(
        ranges(&recording, EntityBufferId::PayloadSizes),
        std::iter::once(0..8).collect::<Vec<_>>()
    );
    assert_eq!(
        ranges(&recording, EntityBufferId::Baseline(ClassId(0))),
        [0..3, 3..11, 11..16]
    );
    assert_eq!(
        recording
            .values
            .iter()
            .map(|value| (value.path.clone(), value.value.clone()))
            .collect::<Vec<_>>(),
        [
            (vec![0], Some(OwnedFieldValue::Signed(5))),
            (vec![0], Some(OwnedFieldValue::Signed(15))),
            (vec![1], Some(OwnedFieldValue::Float(2.5))),
            (vec![2], Some(OwnedFieldValue::Unsigned(200))),
            (vec![3], Some(OwnedFieldValue::ElementCount(2))),
        ]
    );
    assert_eq!(
        recording.baseline_references,
        [(
            EntityIndex::new(5).ok_or("entity index")?,
            false,
            vec![0x52, 0xf8]
        )]
    );
    assert_eq!(recording.commits.len(), 2);
    assert!(recording.spans.iter().any(|(_, kind)| matches!(
        kind,
        EntitySpanKind::EntryHeader {
            operation: EntityEntryOperation::Create,
            create: Some(EntityCreateHeader {
                class_id: ClassId(0),
                serial_number: EntitySerial(42),
                reserved_varint: 42,
            }),
            ..
        }
    )));
    assert_eq!(recording.result, Some(true));
    Ok(())
}

#[test]
fn cached_baselines_are_references_instead_of_current_wire_value_spans() -> TestResult {
    let mut entities = entities()?;
    entities.apply(&EntityPacket::new().create(5, &health(15)).body())?;
    let body = EntityPacket::new().create(6, &health(7)).body();
    let mut recording = Recording::default();
    entities.apply_with_observer(&body, &mut recording)?;
    assert_eq!(
        recording.baseline_references,
        [(EntityIndex::new(6).ok_or("entity index")?, true, vec![1])]
    );
    assert_eq!(ranges(&recording, EntityBufferId::Baseline(ClassId(0))), []);
    assert!(
        recording
            .values
            .iter()
            .all(|value| value.payload.buffer == EntityBufferId::EntityData)
    );
    assert_eq!(recording.commits.len(), 1);
    assert_eq!(
        ranges(&recording, EntityBufferId::EntityData),
        [0..34, 34..37, 37..45, 45..48]
    );
    Ok(())
}

#[test]
fn lenient_rewinds_discard_provisional_spans_before_one_exact_skip() -> TestResult {
    let mut entities = entities_with(EntityOptions {
        mode: DecodeMode::Lenient,
        ..EntityOptions::default()
    })?;
    entities.apply(
        &EntityPacket::new()
            .create(5, &health(15))
            .create(6, &health(3))
            .body(),
    )?;
    let mut damaged = BitWriter::new();
    damaged
        .write_code(PLUS_ONE)
        .write_code(PLUS_ONE)
        .write_code(FINISH)
        .write_signed_varint(99)
        .write_bits(0xab, 8);
    let body = EntityPacket::new()
        .update(5, &damaged)
        .update(6, &health(7))
        .body();
    let mut recording = Recording::default();
    entities.apply_with_observer(&body, &mut recording)?;
    recording.assert_partition(&body);
    assert_eq!(
        ranges(&recording, EntityBufferId::EntityData),
        [0..8, 8..36, 36..44, 44..47, 47..55, 55..56]
    );
    assert_eq!(
        ranges(&recording, EntityBufferId::PayloadSizes),
        [0..8, 8..16]
    );
    assert_eq!(recording.rollbacks.len(), 1);
    assert_eq!((recording.rollbacks[0].1, recording.rollbacks[0].2), (1, 1));
    assert_eq!(recording.values.len(), 1);
    assert_eq!(recording.values[0].value, Some(OwnedFieldValue::Signed(7)));
    assert_eq!(
        recording.values[0].payload.entity_index,
        EntityIndex::new(6).ok_or("entity index")?
    );
    assert!(recording.spans.iter().any(|(_, kind)| matches!(
        kind,
        EntitySpanKind::Skipped {
            reason: EntitySkipReason::InvalidPayload,
            ..
        }
    )));
    assert_eq!(entities.skipped_count(), 1);
    assert_eq!(recording.result, Some(true));
    Ok(())
}

#[test]
fn filtered_payloads_are_classified_without_baseline_or_value_claims() -> TestResult {
    let mut entities = entities_with(EntityOptions {
        classes: ClassFilter::only(std::iter::empty::<&str>()),
        ..EntityOptions::default()
    })?;
    let body = EntityPacket::new().create(5, &first_field_values()).body();
    let mut recording = Recording::default();
    entities.apply_with_observer(&body, &mut recording)?;
    recording.assert_partition(&body);
    assert_eq!(
        ranges(&recording, EntityBufferId::EntityData),
        [0..34, 34..96]
    );
    assert_eq!(recording.values, []);
    assert_eq!(recording.baseline_references, []);
    assert_eq!(recording.commits, []);
    assert!(recording.spans.iter().any(|(_, kind)| matches!(
        kind,
        EntitySpanKind::Skipped {
            reason: EntitySkipReason::ClassFiltered,
            ..
        }
    )));
    Ok(())
}

#[test]
fn strict_failures_roll_back_observations_and_keep_the_failure_contract() -> TestResult {
    let mut entities = entities()?;
    let mut damaged = health(15);
    damaged.write_bit(true);
    let body = EntityPacket::new().create(5, &damaged).body();
    let mut recording = Recording::default();
    assert!(matches!(
        entities.apply_with_observer(&body, &mut recording),
        Err(EntityError::PayloadSizeMismatch { .. })
    ));
    assert_eq!(recording.rollbacks.len(), 1);
    assert_eq!(recording.result, Some(false));
    assert!(
        recording
            .values
            .iter()
            .all(|value| value.payload.buffer != EntityBufferId::EntityData)
    );
    let mut later = Recording::default();
    assert!(matches!(
        entities.apply_with_observer(&body, &mut later),
        Err(EntityError::AfterError)
    ));
    assert!(later.buffers.is_empty());
    assert_eq!(later.result, Some(false));
    entities.clear();
    let valid = EntityPacket::new().create(5, &health(7)).body();
    entities.apply_with_observer(&valid, &mut Recording::default())?;
    Ok(())
}

#[test]
fn a_failed_baseline_rolls_back_its_own_buffer_before_the_entity_is_skipped() -> TestResult {
    let mut entities = entities_with(EntityOptions {
        mode: DecodeMode::Lenient,
        ..EntityOptions::default()
    })?;
    entities.set_instance_baseline(ClassId(0), Some(Arc::from([0x52, 0xf8, 0])));
    let body = EntityPacket::new().create(5, &health(15)).body();
    let mut recording = Recording::default();
    entities.apply_with_observer(&body, &mut recording)?;
    assert_eq!(recording.rollbacks.len(), 1);
    assert_eq!(
        recording.rollbacks[0].0.buffer,
        EntityBufferId::Baseline(ClassId(0))
    );
    assert_eq!((recording.rollbacks[0].1, recording.rollbacks[0].2), (1, 1));
    assert_eq!(ranges(&recording, EntityBufferId::Baseline(ClassId(0))), []);
    assert_eq!(
        ranges(&recording, EntityBufferId::EntityData),
        [0..34, 34..45, 45..48]
    );
    assert_eq!(recording.values, []);
    assert_eq!(recording.commits, []);
    assert!(recording.spans.iter().any(|(_, kind)| matches!(
        kind,
        EntitySpanKind::Skipped {
            reason: EntitySkipReason::UnavailableState,
            ..
        }
    )));
    assert!(matches!(
        entities.skipped()[0].error,
        EntityError::BaselineSizeMismatch {
            unread_size_bits: 13,
            ..
        }
    ));
    assert_eq!(recording.result, Some(true));
    Ok(())
}

#[test]
fn observed_blob_slices_borrow_storage_and_float_values_keep_ieee_bits() -> TestResult {
    let mut tables = SendTables::default();
    tables.serializer(
        CLASS_NAME,
        &[
            value_field("m_szName", "CUtlString"),
            FieldDefinition {
                width_bits: Some(32),
                ..value_field("m_flValue", "float32")
            },
        ],
    );
    let mut entities = entities_for(tables.schema(&[CLASS_NAME])?, EntityOptions::default())?;
    let mut fields = BitWriter::new();
    fields
        .write_code(PLUS_ONE)
        .write_code(PLUS_ONE)
        .write_code(FINISH)
        .write_bytes(&[0xff, 0x80, 0])
        .write_bits(0x7fc0_1234, 32);
    let body = EntityPacket::new().create(5, &fields).body();
    let mut recording = Recording::default();
    entities.apply_with_observer(&body, &mut recording)?;
    recording.assert_partition(&body);
    assert_eq!(
        ranges(&recording, EntityBufferId::EntityData),
        [0..34, 34..38, 38..62, 62..94, 94..96]
    );
    let entity = entities
        .get(EntityIndex::new(5).ok_or("entity index")?)
        .ok_or("missing entity")?;
    let key = entities.schema().field_key(CLASS_NAME, "m_szName")?;
    let Some(FieldValue::String(bytes)) = entity.value(&key) else {
        return Err("missing string".into());
    };
    assert_eq!(bytes, [0xff, 0x80]);
    assert_eq!(recording.borrowed_addresses, [bytes.as_ptr().addr()]);
    let Some(OwnedFieldValue::Float(value)) = &recording.values[1].value else {
        return Err("missing float".into());
    };
    assert_eq!(value.to_bits(), 0x7fc0_1234);
    Ok(())
}

#[test]
fn observing_lifecycle_messages_preserves_state_changes_and_error_results() -> TestResult {
    for mode in [DecodeMode::Strict, DecodeMode::Lenient] {
        let mut ordinary = entities_with(EntityOptions {
            mode,
            previous_values: PreviousValues::Kept,
            ..EntityOptions::default()
        })?;
        let mut observed = ordinary.clone();
        let mut disabled = ordinary.clone();
        let mut invalid = health(15);
        invalid.write_bit(false);
        let bodies = [
            EntityPacket::new().create(5, &first_field_values()).body(),
            EntityPacket::new().update(5, &health(7)).body(),
            EntityPacket::new().leave(5).body(),
            EntityPacket::new().create(5, &health(8)).body(),
            EntityPacket::new().delete(5).body(),
            EntityPacket::new().create(6, &health(9)).non_delta_body(),
            EntityPacket::new().update(6, &invalid).body(),
            EntityPacket::new().update(6, &health(3)).body(),
        ];
        for body in bodies {
            let mut recording = Recording::default();
            let expected = ordinary.apply(&body);
            assert_eq!(
                observed.apply_with_observer(&body, &mut recording),
                expected
            );
            assert_eq!(disabled.apply_with_observer(&body, &mut Disabled), expected);
            assert_eq!(ordinary.differences_from(&observed), []);
            assert_eq!(ordinary.differences_from(&disabled), []);
            assert_eq!(ordinary.skipped(), observed.skipped());
            assert_eq!(ordinary.skipped(), disabled.skipped());
            assert_eq!(ordinary.skipped_count(), observed.skipped_count());
            let lifecycle = |entities: &Entities| {
                entities
                    .iter()
                    .map(|entity| {
                        (
                            entity.entity_index(),
                            entity.serial_number(),
                            entity.class_id(),
                            entity.is_visible(),
                            entity.is_decoded(),
                        )
                    })
                    .collect::<Vec<_>>()
            };
            assert_eq!(lifecycle(&ordinary), lifecycle(&observed));
            assert_eq!(lifecycle(&ordinary), lifecycle(&disabled));
            let changes = |entities: &Entities| {
                entities
                    .changes()
                    .map(|change| {
                        (
                            change.entity_index(),
                            change.serial_number(),
                            change.class_id(),
                            change.kind(),
                            change.paths().to_vec(),
                            change.previous_values().map(<[_]>::to_vec),
                        )
                    })
                    .collect::<Vec<_>>()
            };
            assert_eq!(changes(&ordinary), changes(&observed));
            assert_eq!(changes(&ordinary), changes(&disabled));
        }
    }
    Ok(())
}

#[test]
fn two_true_polymorphic_selections_retain_distinct_exact_selectors() -> TestResult {
    let mut entities = polymorphic_entities()?;
    entities.apply(&EntityPacket::new().create(5, &select_shape(None)).body())?;
    for (selected, expected, present, value_end_bits) in [
        (None, 0, false, 15),
        (Some(0), 1, true, 21),
        (Some(1), 2, true, 21),
    ] {
        let body = EntityPacket::new()
            .update(5, &select_shape(selected))
            .body();
        let mut recording = Recording::default();
        entities.apply_with_observer(&body, &mut recording)?;
        recording.assert_partition(&body);
        assert_eq!(recording.values.len(), 1);
        assert_eq!(recording.values[0].path, [1]);
        assert_eq!(
            recording.values[0].value,
            Some(OwnedFieldValue::Presence(present))
        );
        assert_eq!(recording.values[0].presence_selector, Some(expected));
        assert_eq!(
            (
                recording.values[0].span.start_bits,
                recording.values[0].span.end_bits
            ),
            (14, value_end_bits)
        );
        let key = entities
            .schema()
            .field_key(POLYMORPHIC_CLASS_NAME, "m_pShape")?;
        assert_eq!(
            entities
                .get(EntityIndex::new(5).ok_or("entity index")?)
                .ok_or("missing entity")?
                .value(&key),
            Some(FieldValue::Presence(present))
        );
    }
    Ok(())
}

#[test]
fn a_written_child_is_observed_even_when_public_pointer_visibility_hides_it() -> TestResult {
    let mut entities = entities_for(nested_schema()?, EntityOptions::default())?;
    let mut fields = BitWriter::new();
    fields
        .write_code(PLUS_TWO)
        .write_code(PUSH_ONE_LEFT_DELTA_ZERO_RIGHT_ZERO)
        .write_code(FINISH)
        .write_bit(false)
        .write_signed_varint(42);
    let body = EntityPacket::new().create(5, &fields).body();
    let mut recording = Recording::default();
    entities.apply_with_observer(&body, &mut recording)?;
    recording.assert_partition(&body);
    assert_eq!(
        ranges(&recording, EntityBufferId::EntityData),
        [0..34, 34..52, 52..53, 53..61, 61..64]
    );
    assert_eq!(
        recording.values[0].value,
        Some(OwnedFieldValue::Presence(false))
    );
    assert_eq!(recording.values[0].presence_selector, Some(0));
    assert_eq!(recording.values[1].path, [1, 0]);
    assert_eq!(recording.values[1].value, Some(OwnedFieldValue::Signed(42)));
    let key = entities
        .schema()
        .field_key(NESTED_CLASS_NAME, "m_pInner.m_nA")?;
    assert_eq!(
        entities
            .get(EntityIndex::new(5).ok_or("entity index")?)
            .ok_or("missing entity")?
            .value(&key),
        None
    );
    Ok(())
}
