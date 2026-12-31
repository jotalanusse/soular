use super::*;

#[test]
fn field_data_must_use_exactly_its_payload_size() -> TestResult {
    let mut packet = EntityPacket::new();
    packet.create(5, &first_field_values());
    let mut wrong_sizes = CsvcMsgPacketEntities::decode(packet.body().as_slice())?;
    let mut too_large = Vec::new();
    push_uvarint(
        &mut too_large,
        u64::try_from(first_field_values().size_bits() + 1)?,
    );
    wrong_sizes.serialized_entities = Some(too_large);
    assert!(matches!(
        entities()?.apply(&wrong_sizes.encode_to_vec()),
        Err(EntityError::PayloadSizeMismatch { expected_size_bits, read_size_bits, .. })
            if expected_size_bits == read_size_bits + 1
    ));
    Ok(())
}

#[test]
fn strict_mode_stops_at_a_damaged_entity_and_refuses_later_messages() -> TestResult {
    let mut fields = first_field_values();
    fields.write_bit(false);
    let body = EntityPacket::new()
        .create(5, &fields)
        .create(7, &first_field_values())
        .body();
    let mut entities = entities()?;
    assert!(matches!(
        entities.apply(&body),
        Err(EntityError::PayloadSizeMismatch { expected_size_bits, read_size_bits, .. })
            if expected_size_bits == read_size_bits + 1
    ));
    assert!(
        entities
            .get(EntityIndex::new(7).ok_or("not an entity index")?)
            .is_none(),
        "the entry after the damaged payload was not decoded"
    );
    assert!(matches!(
        entities.apply(&body),
        Err(EntityError::AfterError)
    ));
    Ok(())
}

#[test]
fn lenient_mode_skips_a_damaged_payload_and_decodes_the_next_entity() -> TestResult {
    let mut fields = first_field_values();
    fields.write_bit(false);
    let body = EntityPacket::new()
        .create(5, &fields)
        .create(7, &first_field_values())
        .body();
    let mut entities = entities_with(EntityOptions {
        mode: DecodeMode::Lenient,
        ..EntityOptions::default()
    })?;
    entities.apply(&body)?;
    let damaged_index = EntityIndex::new(5).ok_or("not an entity index")?;
    let valid_index = EntityIndex::new(7).ok_or("not an entity index")?;
    assert!(
        !entities
            .get(damaged_index)
            .ok_or("no damaged entity")?
            .is_decoded()
    );
    let health = entities.schema().field_key(CLASS_NAME, "m_iHealth")?;
    assert_eq!(
        entities
            .get(valid_index)
            .ok_or("no next entity")?
            .value(&health),
        Some(FieldValue::Signed(15))
    );
    assert_eq!(entities.skipped_count(), 1);
    assert_eq!(entities.skipped().len(), 1);
    assert_eq!(entities.skipped()[0].location.entity_index, damaged_index);
    assert!(matches!(
        entities.skipped()[0].error,
        EntityError::PayloadSizeMismatch { expected_size_bits, read_size_bits, .. }
            if expected_size_bits == read_size_bits + 1
    ));
    let mut update = BitWriter::new();
    update
        .write_code(PLUS_ONE)
        .write_code(FINISH)
        .write_signed_varint(19);
    entities.apply(&EntityPacket::new().update(7, &update).body())?;
    assert_eq!(
        entities
            .get(valid_index)
            .ok_or("no updated entity")?
            .value(&health),
        Some(FieldValue::Signed(19))
    );
    assert_eq!(
        entities.skipped_count(),
        1,
        "a later message remains usable"
    );
    Ok(())
}

#[test]
fn an_entity_sent_without_its_payload_size_is_an_error() -> TestResult {
    let mut packet = EntityPacket::new();
    packet.create(5, &first_field_values());
    assert!(matches!(
        entities()?.apply(&packet.body_without_payload_sizes()),
        Err(EntityError::InvalidPayloadSize {
            entry_index: 0,
            source: BitError::ReadPastEnd { .. },
        })
    ));
    Ok(())
}

#[test]
fn an_overlong_payload_size_is_an_error_that_carries_its_cause() -> TestResult {
    let original = EntityPacket::new().create(5, &first_field_values()).body();
    let mut message = CsvcMsgPacketEntities::decode(original.as_slice())?;
    message.serialized_entities = Some(vec![0xff, 0xff, 0xff, 0xff, 0xff, 0x01]);
    let error = entities()?.apply(&message.encode_to_vec()).unwrap_err();
    assert!(matches!(
        error,
        EntityError::InvalidPayloadSize {
            entry_index: 0,
            source: BitError::InvalidVarint { .. },
        }
    ));
    assert_eq!(error.to_string(), "cannot read the payload size of entry 0");
    assert_eq!(
        std::error::Error::source(&error)
            .ok_or("no source")?
            .to_string(),
        "invalid varint at bit 0: it does not end within its maximum size"
    );
    Ok(())
}

#[test]
fn every_message_after_a_failed_one_is_an_error_until_cleared() -> TestResult {
    let mut entities = entities()?;
    let mut fields = BitWriter::new();
    fields.write_code(FINISH);
    assert!(
        entities
            .apply(&EntityPacket::new().update(5, &fields).body())
            .is_err()
    );
    let create = EntityPacket::new().create(5, &first_field_values()).body();
    assert!(matches!(
        entities.apply(&create),
        Err(EntityError::AfterError)
    ));
    entities.clear();
    entities.apply(&create)?;
    Ok(())
}

#[test]
fn an_entity_message_rejects_a_whole_unused_data_byte() -> TestResult {
    let mut fields = BitWriter::new();
    fields.write_code(FINISH);
    let original = EntityPacket::new().create(5, &fields).body();
    let mut message = CsvcMsgPacketEntities::decode(original.as_slice())?;
    message
        .entity_data
        .as_mut()
        .ok_or("no entity data")?
        .push(0xff);
    let mut entities = entities()?;
    assert_eq!(
        entities.apply(&message.encode_to_vec()),
        Err(EntityError::TrailingEntityData {
            unread_size_bits: 12,
        })
    );
    assert_eq!(entities.apply(&original), Err(EntityError::AfterError));
    entities.clear();
    entities.apply(&original)?;
    Ok(())
}

#[test]
fn an_entity_message_rejects_unused_payload_size_bytes() -> TestResult {
    let mut fields = BitWriter::new();
    fields.write_code(FINISH);
    let original = EntityPacket::new().create(5, &fields).body();
    let mut message = CsvcMsgPacketEntities::decode(original.as_slice())?;
    message
        .serialized_entities
        .as_mut()
        .ok_or("no payload sizes")?
        .push(0);
    for mode in [DecodeMode::Strict, DecodeMode::Lenient] {
        let mut entities = entities_with(EntityOptions {
            mode,
            ..EntityOptions::default()
        })?;
        assert_eq!(
            entities.apply(&message.encode_to_vec()),
            Err(EntityError::TrailingPayloadSizes {
                unread_size_bits: 8,
            })
        );
    }
    Ok(())
}

#[test]
fn nonzero_entity_alignment_bits_remain_valid() -> TestResult {
    let mut fields = BitWriter::new();
    fields.write_code(FINISH);
    let mut message =
        CsvcMsgPacketEntities::decode(EntityPacket::new().create(5, &fields).body().as_slice())?;
    let entity_data = message.entity_data.as_mut().ok_or("no entity data")?;
    assert_eq!(entity_data.len(), 5);
    *entity_data.last_mut().ok_or("empty entity data")? |= 0xf0;
    let mut entities = entities()?;
    entities.apply(&message.encode_to_vec())?;
    assert!(
        entities
            .get(EntityIndex::new(5).ok_or("entity index")?)
            .is_some()
    );
    Ok(())
}

#[test]
fn an_empty_entity_message_cannot_hide_unused_streams() -> TestResult {
    for (entity_data, payload_sizes, expected) in [
        (
            vec![0xff],
            Vec::new(),
            EntityError::TrailingEntityData {
                unread_size_bits: 8,
            },
        ),
        (
            Vec::new(),
            vec![0],
            EntityError::TrailingPayloadSizes {
                unread_size_bits: 8,
            },
        ),
    ] {
        let message = CsvcMsgPacketEntities {
            updated_entries: Some(0),
            legacy_is_delta: Some(true),
            entity_data: Some(entity_data),
            serialized_entities: Some(payload_sizes),
            ..CsvcMsgPacketEntities::default()
        };
        assert_eq!(entities()?.apply(&message.encode_to_vec()), Err(expected));
    }
    Ok(())
}
