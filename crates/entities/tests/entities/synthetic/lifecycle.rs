use super::*;

fn handle(entity_index: u32, serial_number: u32) -> EntityHandle {
    let index_bits = EntityIndex::COUNT.trailing_zeros();
    EntityHandle(entity_index | (EntitySerial(serial_number).handle_bits() << index_bits))
}

#[test]
fn a_created_entity_holds_the_values_it_was_sent() -> TestResult {
    let entities = entities_with_created_entity()?;
    let schema = Arc::clone(entities.schema());
    let entity = entities
        .get(EntityIndex::new(5).ok_or("not an entity index")?)
        .ok_or("no entity at index 5")?;
    let key = |name: &str| schema.field_key(CLASS_NAME, name).unwrap();
    assert_eq!(
        entity.value(&key("m_iHealth")),
        Some(FieldValue::Signed(15))
    );
    assert_eq!(
        entity.value(&key("m_flSpeed")),
        Some(FieldValue::Float(2.5))
    );
    assert_eq!(
        entity.value(&key("m_nMode")),
        Some(FieldValue::Unsigned(200))
    );
    assert_eq!(
        entity.value(&key("m_vecTargets")),
        Some(FieldValue::ElementCount(2))
    );
    assert_eq!(
        entity.value(&key("m_vecTargets.1")),
        Some(FieldValue::Unsigned(0))
    );
    assert_eq!(
        entity.value(&key("m_vecTargets.2")),
        None,
        "element 2 is past the vector's end"
    );
    assert_eq!(
        entities.changes().next().ok_or("no change")?.kind(),
        EntityChangeKind::Created
    );
    assert_eq!(
        entities.changes().next().ok_or("no change")?.paths().len(),
        4
    );
    Ok(())
}

#[test]
fn an_update_writes_vector_elements_and_strings() -> TestResult {
    let mut entities = entities_with_created_entity()?;
    let mut fields = BitWriter::new();
    fields
        .write_code(PLUS_FOUR)
        .write_code(PUSH_ONE_LEFT_DELTA_ZERO_RIGHT_ZERO)
        .write_code(PLUS_ONE)
        .write_code(POP_ALL_BUT_ONE_PLUS_ONE)
        .write_code(FINISH);
    fields
        .write_uvarint(3)
        .write_uvarint(7)
        .write_uvarint(9)
        .write_bytes(b"pawn\0");
    entities.apply(&EntityPacket::new().update(5, &fields).body())?;
    let schema = Arc::clone(entities.schema());
    let entity = entities
        .get(EntityIndex::new(5).ok_or("not an entity index")?)
        .ok_or("no entity at index 5")?;
    let key = |name: &str| schema.field_key(CLASS_NAME, name).unwrap();
    assert_eq!(
        entity.value(&key("m_vecTargets")),
        Some(FieldValue::ElementCount(3))
    );
    assert_eq!(
        entity.value(&key("m_vecTargets.0")),
        Some(FieldValue::Unsigned(7))
    );
    assert_eq!(
        entity.value(&key("m_vecTargets.1")),
        Some(FieldValue::Unsigned(9))
    );
    assert_eq!(
        entity.value(&key("m_vecTargets.2")),
        Some(FieldValue::Unsigned(0))
    );
    assert_eq!(
        entity.value(&key("m_szName")),
        Some(FieldValue::String(b"pawn"))
    );
    assert_eq!(
        entity.value(&key("m_iHealth")),
        Some(FieldValue::Signed(15)),
        "a field the update does not write keeps its value"
    );
    assert_eq!(
        entities.changes().next().ok_or("no change")?.kind(),
        EntityChangeKind::Updated
    );
    Ok(())
}

#[test]
fn an_entity_leaves_enters_again_and_is_deleted() -> TestResult {
    let mut entities = entities_with_created_entity()?;
    entities.apply(&EntityPacket::new().leave(5).body())?;
    assert_eq!(
        entities.changes().next().ok_or("no change")?.kind(),
        EntityChangeKind::Left
    );
    let dormant = entities
        .get(EntityIndex::new(5).ok_or("not an entity index")?)
        .ok_or("no entity at index 5")?;
    assert!(!dormant.is_visible(), "the entity is dormant after leaving");
    assert!(
        dormant.is_decoded(),
        "the entity keeps its state while dormant"
    );
    let mut no_fields = BitWriter::new();
    no_fields.write_code(FINISH);
    entities.apply(&EntityPacket::new().update(5, &no_fields).body())?;
    assert_eq!(
        entities.changes().next().ok_or("no change")?.kind(),
        EntityChangeKind::Entered
    );
    let entered = entities
        .get(EntityIndex::new(5).ok_or("not an entity index")?)
        .ok_or("no entity at index 5")?;
    assert!(entered.is_visible());
    assert_eq!(
        entered.value(&entities.schema().field_key(CLASS_NAME, "m_iHealth")?),
        Some(FieldValue::Signed(15)),
        "an update that brings a dormant entity back keeps its state"
    );
    entities.apply(&EntityPacket::new().delete(5).body())?;
    assert_eq!(
        entities.changes().next().ok_or("no change")?.kind(),
        EntityChangeKind::Deleted
    );
    assert!(
        entities
            .get(EntityIndex::new(5).ok_or("not an entity index")?)
            .is_none()
    );
    Ok(())
}

#[test]
fn a_create_over_a_visible_entity_with_its_serial_enters_it_again_from_the_baseline() -> TestResult
{
    let mut entities = entities_for(
        flat_schema()?,
        EntityOptions {
            previous_values: PreviousValues::Kept,
            ..EntityOptions::default()
        },
    )?;
    entities.apply(&EntityPacket::new().create(5, &first_field_values()).body())?;
    let mut health = BitWriter::new();
    health
        .write_code(PLUS_ONE)
        .write_code(FINISH)
        .write_signed_varint(19);
    entities.apply(&EntityPacket::new().create(5, &health).body())?;
    let schema = Arc::clone(entities.schema());
    let key = |name: &str| schema.field_key(CLASS_NAME, name);
    let entity = entities
        .get(EntityIndex::new(5).ok_or("not an entity index")?)
        .ok_or("no entity at index 5")?;
    assert_eq!(
        entity.value(&key("m_iHealth")?),
        Some(FieldValue::Signed(19))
    );
    assert_eq!(
        entity.value(&key("m_flSpeed")?),
        Some(FieldValue::Float(0.0)),
        "a field the create does not write returns to its baseline value"
    );
    assert_eq!(
        entity.value(&key("m_vecTargets")?),
        Some(FieldValue::ElementCount(0))
    );
    let change = entities.changes().next().ok_or("no change")?;
    assert_eq!(
        change.serial_number(),
        EntitySerial(u32::try_from(EntityPacket::SERIAL_NUMBER)?)
    );
    assert_eq!(
        change.previous_values(),
        Some([Some(FieldValue::Signed(0).to_owned_value())].as_slice()),
        "the previous values of a create are the baseline's"
    );
    assert_eq!(
        change.kind(),
        EntityChangeKind::Entered,
        "every field may have changed, so the change is not an update"
    );
    Ok(())
}

#[test]
fn an_update_of_a_missing_entity_is_an_error() -> TestResult {
    let mut fields = BitWriter::new();
    fields.write_code(FINISH);
    assert!(matches!(
        entities()?.apply(&EntityPacket::new().update(5, &fields).body()),
        Err(EntityError::UnknownEntity { .. })
    ));
    Ok(())
}

#[test]
fn a_full_update_deletes_every_entity_it_does_not_mention() -> TestResult {
    let mut entities = entities_with_created_entity()?;
    entities.apply(
        &EntityPacket::new()
            .create(7, &first_field_values())
            .non_delta_body(),
    )?;
    assert!(
        entities
            .get(EntityIndex::new(5).ok_or("not an entity index")?)
            .is_none()
    );
    assert!(
        entities
            .get(EntityIndex::new(7).ok_or("not an entity index")?)
            .is_some()
    );
    assert!(
        entities
            .changes()
            .any(|change| change.kind() == EntityChangeKind::Deleted)
    );
    Ok(())
}

#[test]
fn a_handle_with_another_serial_number_finds_no_entity() -> TestResult {
    let entities = entities_with_created_entity()?;
    let serial_number = u32::try_from(EntityPacket::SERIAL_NUMBER)?;
    assert!(
        entities
            .entity_by_handle(handle(5, serial_number))
            .is_some()
    );
    assert!(
        entities
            .entity_by_handle(handle(5, serial_number - 1))
            .is_none()
    );
    assert!(entities.entity_by_handle(EntityHandle::INVALID).is_none());
    Ok(())
}
