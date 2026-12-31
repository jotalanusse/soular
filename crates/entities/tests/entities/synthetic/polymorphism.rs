use super::*;

fn schema_with_polymorphic_types(
    polymorphic_type_count: usize,
) -> Result<Arc<Schema>, SchemaError> {
    let shape_names: Vec<String> = (0..=polymorphic_type_count)
        .map(|position| format!("CShape{position}"))
        .collect();
    let mut send_tables = SendTables::default();
    for (position, shape_name) in shape_names.iter().enumerate() {
        let mut fields = vec![value_field("m_nShared", "int32")];
        if position == polymorphic_type_count {
            fields.push(value_field("m_nLast", "uint32"));
        }
        send_tables.serializer(shape_name, &fields);
    }
    let polymorphic_names: Vec<&str> = shape_names[1..].iter().map(String::as_str).collect();
    send_tables.serializer(
        POLYMORPHIC_CLASS_NAME,
        &[FieldDefinition {
            field_type: "CShape0*",
            polymorphic_serializer_names: &polymorphic_names,
            ..pointer_field("m_pShape", "CShape0")
        }],
    );
    send_tables.schema(&[POLYMORPHIC_CLASS_NAME])
}

#[test]
fn a_field_whose_polymorphic_types_disagree_is_ambiguous() -> TestResult {
    let mut send_tables = SendTables::default();
    send_tables.serializer("CShapeA", &[value_field("m_nValue", "int32")]);
    send_tables.serializer(
        "CShapeB",
        &[
            value_field("m_nOther", "int32"),
            value_field("m_nValue", "int32"),
        ],
    );
    send_tables.serializer(
        POLYMORPHIC_CLASS_NAME,
        &[FieldDefinition {
            field_type: "CShapeA*",
            polymorphic_serializer_names: &["CShapeB"],
            ..pointer_field("m_pShape", "CShapeA")
        }],
    );
    let schema = send_tables.schema(&[POLYMORPHIC_CLASS_NAME])?;
    let error = schema
        .field_key(POLYMORPHIC_CLASS_NAME, "m_pShape.m_nValue")
        .unwrap_err();
    assert_eq!(
        error.to_string(),
        "field m_pShape.m_nValue of CTestPolymorphic differs between the polymorphic types that have it"
    );
    Ok(())
}

#[test]
fn a_field_behind_more_selections_than_a_key_holds_is_unsupported() -> TestResult {
    let level_count = 5;
    let base_names: Vec<String> = (0..=level_count)
        .map(|level| format!("CBase{level}"))
        .collect();
    let step_names: Vec<String> = (0..=level_count)
        .map(|level| format!("CStep{level}"))
        .collect();
    let step_name_refs: Vec<&str> = step_names.iter().map(String::as_str).collect();
    let pointer_types: Vec<String> = base_names.iter().map(|name| format!("{name}*")).collect();
    let next = |level: usize| FieldDefinition {
        field_type: &pointer_types[level],
        polymorphic_serializer_names: std::slice::from_ref(&step_name_refs[level]),
        ..pointer_field("m_pNext", &base_names[level])
    };
    let mut send_tables = SendTables::default();
    for level in (1..=level_count).rev() {
        send_tables.serializer(&base_names[level], &[value_field("m_nOther", "int32")]);
        if level == level_count {
            send_tables.serializer(&step_names[level], &[value_field("m_nLeaf", "int32")]);
        } else {
            send_tables.serializer(&step_names[level], &[next(level + 1)]);
        }
    }
    send_tables.serializer(HOLDER_CLASS_NAME, &[next(1)]);
    let schema = send_tables.schema(&[HOLDER_CLASS_NAME])?;
    let four_selections = "m_pNext.m_pNext.m_pNext.m_pNext.m_nOther";
    schema.field_key(HOLDER_CLASS_NAME, four_selections)?;
    let field_name = "m_pNext.m_pNext.m_pNext.m_pNext.m_pNext.m_nLeaf";
    let error = schema.field_key(HOLDER_CLASS_NAME, field_name).unwrap_err();
    assert_eq!(
        error.to_string(),
        format!(
            "field {field_name} of {HOLDER_CLASS_NAME} depends on more than 4 polymorphic selections, which is not supported"
        )
    );
    Ok(())
}

#[test]
fn a_polymorphic_pointer_holds_the_serializer_it_selects() -> TestResult {
    let mut entities = polymorphic_entities()?;
    entities.apply(&EntityPacket::new().create(5, &shape_b_values()).body())?;
    let schema = Arc::clone(entities.schema());
    let entity = entities
        .get(EntityIndex::new(5).ok_or("not an entity index")?)
        .ok_or("no entity at index 5")?;
    let key = |name: &str| schema.field_key(POLYMORPHIC_CLASS_NAME, name).unwrap();
    assert_eq!(
        entity.value(&key("m_iHealth")),
        Some(FieldValue::Signed(15))
    );
    assert_eq!(
        entity.value(&key("m_pShape")),
        Some(FieldValue::Presence(true))
    );
    assert_eq!(
        entity.value(&key("m_pShape.m_flB")),
        Some(FieldValue::Float(2.5))
    );
    assert_eq!(
        entity.value(&key("m_pShape.m_nC")),
        Some(FieldValue::Unsigned(7))
    );
    assert_eq!(
        entity.value(&key("m_pShape.m_nA")),
        None,
        "m_nA belongs to CShapeA, which the pointer does not hold"
    );
    let paths: Vec<Vec<u16>> = entity
        .values()
        .into_iter()
        .map(|(path, _)| path.components().to_vec())
        .collect();
    assert_eq!(paths, vec![vec![0], vec![1], vec![1, 0], vec![1, 1]]);
    Ok(())
}

#[test]
fn a_polymorphic_pointer_under_another_pointer_holds_the_serializer_it_selects() -> TestResult {
    let mut send_tables = SendTables::default();
    send_tables.serializer("CShapeA", &[value_field("m_nA", "int32")]);
    send_tables.serializer(
        "CShapeB",
        &[
            FieldDefinition {
                width_bits: Some(32),
                ..value_field("m_flB", "float32")
            },
            value_field("m_nC", "uint32"),
        ],
    );
    send_tables.serializer(
        "CHolder",
        &[FieldDefinition {
            field_type: "CShapeA*",
            polymorphic_serializer_names: &["CShapeB"],
            ..pointer_field("m_pShape", "CShapeA")
        }],
    );
    send_tables.serializer(HOLDER_CLASS_NAME, &[pointer_field("m_pHolder", "CHolder")]);
    let schema = send_tables.schema(&[HOLDER_CLASS_NAME])?;
    let mut entities = entities_for(Arc::clone(&schema), EntityOptions::default())?;
    let mut fields = BitWriter::new();
    fields
        .write_code(PLUS_ONE)
        .write_code(PUSH_ONE_LEFT_DELTA_ZERO_RIGHT_ZERO)
        .write_code(PUSH_ONE_LEFT_DELTA_ZERO_RIGHT_ZERO)
        .write_code(PLUS_ONE)
        .write_code(FINISH);
    fields
        .write_bit(true)
        .write_bit(true)
        .write_ubitvar(1)
        .write_bits(f32::to_bits(2.5).into(), 32)
        .write_uvarint(7);
    entities.apply(&EntityPacket::new().create(5, &fields).body())?;
    let entity = entities
        .get(EntityIndex::new(5).ok_or("not an entity index")?)
        .ok_or("no entity at index 5")?;
    let key = |name: &str| schema.field_key(HOLDER_CLASS_NAME, name);
    assert_eq!(
        entity.value(&key("m_pHolder.m_pShape.m_flB")?),
        Some(FieldValue::Float(2.5))
    );
    assert_eq!(
        entity.value(&key("m_pHolder.m_pShape.m_nC")?),
        Some(FieldValue::Unsigned(7))
    );
    assert_eq!(
        entity.value(&key("m_pHolder.m_pShape.m_nA")?),
        None,
        "m_nA belongs to CShapeA, which the inner pointer does not hold"
    );
    Ok(())
}

#[test]
fn switching_a_polymorphic_pointer_resets_its_values() -> TestResult {
    let mut entities = polymorphic_entities()?;
    entities.apply(&EntityPacket::new().create(5, &shape_b_values()).body())?;
    entities.apply(&EntityPacket::new().update(5, &select_shape(Some(0))).body())?;
    let schema = Arc::clone(entities.schema());
    let key = |name: &str| schema.field_key(POLYMORPHIC_CLASS_NAME, name).unwrap();
    {
        let entity = entities
            .get(EntityIndex::new(5).ok_or("not an entity index")?)
            .ok_or("no entity at index 5")?;
        assert_eq!(
            entity.value(&key("m_pShape.m_nA")),
            Some(FieldValue::Signed(0))
        );
        assert_eq!(entity.value(&key("m_pShape.m_flB")), None);
        let paths: Vec<Vec<u16>> = entity
            .values()
            .into_iter()
            .map(|(path, _)| path.components().to_vec())
            .collect();
        assert_eq!(paths, vec![vec![0], vec![1], vec![1, 0]]);
    }
    entities.apply(&EntityPacket::new().update(5, &select_shape(Some(1))).body())?;
    let entity = entities
        .get(EntityIndex::new(5).ok_or("not an entity index")?)
        .ok_or("no entity at index 5")?;
    assert_eq!(
        entity.value(&key("m_pShape.m_flB")),
        Some(FieldValue::Float(0.0)),
        "the values of CShapeB were reset when the pointer switched to CShapeA"
    );
    Ok(())
}

#[test]
fn an_absent_polymorphic_pointer_has_no_fields() -> TestResult {
    let mut entities = polymorphic_entities()?;
    entities.apply(&EntityPacket::new().create(5, &shape_b_values()).body())?;
    entities.apply(&EntityPacket::new().update(5, &select_shape(None)).body())?;
    let schema = Arc::clone(entities.schema());
    let key = |name: &str| schema.field_key(POLYMORPHIC_CLASS_NAME, name).unwrap();
    let entity = entities
        .get(EntityIndex::new(5).ok_or("not an entity index")?)
        .ok_or("no entity at index 5")?;
    assert_eq!(
        entity.value(&key("m_pShape")),
        Some(FieldValue::Presence(false))
    );
    assert_eq!(entity.value(&key("m_pShape.m_flB")), None);
    assert_eq!(entity.value(&key("m_pShape.m_nA")), None);
    Ok(())
}

#[test]
fn a_polymorphic_selection_past_its_serializers_is_an_error() -> TestResult {
    let mut entities = polymorphic_entities()?;
    entities.apply(&EntityPacket::new().create(5, &shape_b_values()).body())?;
    assert!(
        entities
            .apply(&EntityPacket::new().update(5, &select_shape(Some(2))).body())
            .is_err()
    );
    Ok(())
}

#[test]
fn a_pointer_with_62_polymorphic_types_reads_only_the_fields_of_its_selection() -> TestResult {
    let schema = schema_with_polymorphic_types(62)?;
    let shared = schema.field_key(POLYMORPHIC_CLASS_NAME, "m_pShape.m_nShared")?;
    let last = schema.field_key(POLYMORPHIC_CLASS_NAME, "m_pShape.m_nLast")?;
    let mut entities = entities_for(Arc::clone(&schema), EntityOptions::default())?;
    let mut last_shape = BitWriter::new();
    last_shape
        .write_code(PLUS_ONE)
        .write_code(PUSH_ONE_LEFT_DELTA_ZERO_RIGHT_ZERO)
        .write_code(PLUS_ONE)
        .write_code(FINISH);
    last_shape
        .write_bit(true)
        .write_ubitvar(62)
        .write_signed_varint(-4)
        .write_uvarint(9);
    entities.apply(&EntityPacket::new().create(5, &last_shape).body())?;
    let entity_index = EntityIndex::new(5).ok_or("not an entity index")?;
    let entity = entities.get(entity_index).ok_or("no entity at index 5")?;
    assert_eq!(entity.value(&shared), Some(FieldValue::Signed(-4)));
    assert_eq!(entity.value(&last), Some(FieldValue::Unsigned(9)));
    let mut next_to_last_shape = BitWriter::new();
    next_to_last_shape
        .write_code(PLUS_ONE)
        .write_code(FINISH)
        .write_bit(true)
        .write_ubitvar(61);
    entities.apply(&EntityPacket::new().update(5, &next_to_last_shape).body())?;
    let entity = entities.get(entity_index).ok_or("no entity at index 5")?;
    assert_eq!(entity.value(&shared), Some(FieldValue::Signed(0)));
    assert_eq!(
        entity.value(&last),
        None,
        "m_nLast belongs to CShape62, which the pointer no longer holds"
    );
    Ok(())
}

#[test]
fn a_pointer_with_more_than_62_polymorphic_types_is_undecodable() -> TestResult {
    let schema = schema_with_polymorphic_types(63)?;
    let (class, undecodable_field) = schema
        .undecodable_classes()
        .next()
        .ok_or("no undecodable class")?;
    assert_eq!(class.name, POLYMORPHIC_CLASS_NAME);
    assert_eq!(
        undecodable_field.source,
        FieldProblem::LimitExceeded {
            kind: SchemaLimitKind::PolymorphicTypes,
            value: 63,
            limit: 62,
        }
    );
    let error = schema
        .field_key(POLYMORPHIC_CLASS_NAME, "m_pShape.m_nShared")
        .unwrap_err();
    assert!(matches!(error, SchemaError::UndecodableClass { .. }));
    assert_eq!(error.to_string(), "CTestPolymorphic cannot be decoded");
    let field = std::error::Error::source(&error).ok_or("no undecodable field")?;
    assert_eq!(
        field.to_string(),
        "the field CTestPolymorphic v0.m_pShape (CShape0*) cannot be decoded"
    );
    assert_eq!(
        field.source().ok_or("no field problem")?.to_string(),
        "the polymorphic type count of one pointer is 63, over the limit of 62"
    );
    Ok(())
}
