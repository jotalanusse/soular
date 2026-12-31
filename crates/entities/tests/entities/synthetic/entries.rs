use super::*;

#[test]
fn a_class_id_wider_than_32_bits_is_an_invalid_entry_header() -> TestResult {
    let mut send_tables = SendTables::default();
    send_tables.serializer(CLASS_NAME, &[value_field("m_iHealth", "int32")]);
    let schema = Schema::build(
        send_tables.0.clone(),
        vec![CLASS_NAME.to_owned()],
        ServerSettings {
            class_count: Some(1 << 40),
            ..ServerSettings::default()
        },
    )?;
    let mut entities = entities_for(Arc::new(schema), EntityOptions::default())?;
    let error = entities
        .apply(&EntityPacket::new().create(5, &first_field_values()).body())
        .unwrap_err();
    assert!(
        matches!(
            error,
            EntityError::InvalidEntryHeader {
                source: BitError::WidthOutOfRange { width_bits: 41, .. }
            }
        ),
        "{error:?}"
    );
    Ok(())
}

#[test]
fn unknown_names_and_classes_are_errors() -> TestResult {
    let schema = flat_schema()?;
    assert!(schema.field_key(CLASS_NAME, "m_iHealthy").is_err());
    assert!(schema.field_key(CLASS_NAME, "m_vecTargets.x").is_err());
    assert!(schema.field_key("CNoSuchClass", "m_iHealth").is_err());
    Ok(())
}

#[test]
fn a_create_of_a_class_without_a_serializer_is_an_error() -> TestResult {
    let mut send_tables = SendTables::default();
    send_tables.serializer(CLASS_NAME, &[value_field("m_iHealth", "int32")]);
    let schema = send_tables.schema(&["CTestWithoutSerializer"])?;
    let mut entities = entities_for(schema, EntityOptions::default())?;
    let mut fields = BitWriter::new();
    fields.write_code(FINISH);
    assert!(matches!(
        entities.apply(&EntityPacket::new().create(5, &fields).body()),
        Err(EntityError::MissingSerializer { .. })
    ));
    Ok(())
}

#[test]
fn baseline_features_soular_does_not_handle_are_errors() -> TestResult {
    for message in [
        CsvcMsgPacketEntities {
            update_baseline: Some(true),
            ..CsvcMsgPacketEntities::default()
        },
        CsvcMsgPacketEntities {
            has_pvs_vis_bits_deprecated: Some(1),
            ..CsvcMsgPacketEntities::default()
        },
    ] {
        assert!(matches!(
            entities()?.apply(&message.encode_to_vec()),
            Err(EntityError::UnsupportedFeature { .. })
        ));
    }
    Ok(())
}

#[test]
fn an_entity_index_past_the_last_one_is_an_error() -> TestResult {
    let mut entity_data = BitWriter::new();
    entity_data.write_ubitvar(u32::try_from(EntityIndex::COUNT)?);
    assert!(matches!(
        entities()?.apply(&random_packet(1, entity_data.into_bytes(), &[])),
        Err(EntityError::EntityIndexPastEnd { .. })
    ));
    Ok(())
}

#[test]
fn a_create_of_a_class_the_schema_lacks_is_an_error() -> TestResult {
    let body = EntityPacket::new()
        .create_of_class(5, 1, &first_field_values())
        .body();
    assert!(matches!(
        entities()?.apply(&body),
        Err(EntityError::UnknownClassId {
            class_id: ClassId(1)
        })
    ));
    Ok(())
}

#[test]
fn a_create_without_a_baseline_is_an_error() -> TestResult {
    let mut entities = Entities::new(flat_schema()?, EntityOptions::default())?;
    assert!(matches!(
        entities.apply(&EntityPacket::new().create(5, &first_field_values()).body()),
        Err(EntityError::MissingBaseline { .. })
    ));
    Ok(())
}

#[test]
fn a_baseline_with_bytes_left_over_is_an_error() -> TestResult {
    let mut entities = Entities::new(flat_schema()?, EntityOptions::default())?;
    let mut baseline = BitWriter::new();
    baseline.write_code(FINISH).write_bits(0, 16);
    entities.set_instance_baseline(ClassId(0), Some(Arc::from(baseline.into_bytes())));
    assert!(matches!(
        entities.apply(&EntityPacket::new().create(5, &first_field_values()).body()),
        Err(EntityError::BaselineSizeMismatch { .. })
    ));
    Ok(())
}
