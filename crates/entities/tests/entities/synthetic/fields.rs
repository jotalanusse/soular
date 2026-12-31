use super::*;

fn native_code(operation_name: &str) -> Result<&'static str, String> {
    NATIVE_OPERATIONS
        .iter()
        .find(|(name, _, _)| *name == operation_name)
        .map(|(_, _, code)| *code)
        .ok_or_else(|| format!("no native operation {operation_name}"))
}

fn nested_write_problem(fields: &BitWriter) -> TestResult<(Vec<u16>, FieldWriteProblem)> {
    let mut entities = entities_for(nested_schema()?, EntityOptions::default())?;
    let mut health = BitWriter::new();
    health
        .write_code(PLUS_ONE)
        .write_code(FINISH)
        .write_signed_varint(7);
    entities.apply(&EntityPacket::new().create(1, &health).body())?;
    match entities.apply(&EntityPacket::new().update(1, fields).body()) {
        Err(EntityError::Field { path, source, .. }) => Ok((path.components().to_vec(), source)),
        other => Err(format!("no field write error: {other:?}").into()),
    }
}

#[test]
fn a_struct_fields_storage_names_the_serializer_of_its_struct() -> TestResult {
    let schema = nested_schema()?;
    let class = schema.class_by_name(NESTED_CLASS_NAME).ok_or("no class")?;
    let serializer = schema.class_serializer(class).ok_or("no serializer")?;
    let serializer_id = schema
        .serializers()
        .iter()
        .position(|candidate| std::ptr::eq(candidate, serializer))
        .map(SerializerId::from_position)
        .ok_or("no serializer id")?;
    let storage = schema
        .serializer_storage(serializer_id)
        .ok_or("no storage")?
        .map_err(ToString::to_string)?;
    let mut struct_serializers = Vec::new();
    for field in &storage.fields {
        match field {
            FieldStorage::Struct { serializer_id, .. }
            | FieldStorage::StructVector { serializer_id, .. } => {
                let nested = schema
                    .serializer(*serializer_id)
                    .ok_or("no nested serializer")?;
                struct_serializers.push(nested.name.as_str());
            }
            FieldStorage::Words { .. }
            | FieldStorage::Blob { .. }
            | FieldStorage::FixedArray { .. }
            | FieldStorage::Vector { .. } => {}
        }
    }
    assert_eq!(struct_serializers, ["CInner", "CItem"]);
    Ok(())
}

#[test]
fn pointers_fixed_arrays_and_struct_vectors_hold_what_was_written() -> TestResult {
    let mut entities = entities_for(nested_schema()?, EntityOptions::default())?;
    let mut health = BitWriter::new();
    health
        .write_code(PLUS_ONE)
        .write_code(FINISH)
        .write_signed_varint(7);
    entities.apply(&EntityPacket::new().create(1, &health).body())?;

    let mut inner = BitWriter::new();
    inner
        .write_code(PLUS_TWO)
        .write_code(PUSH_ONE_LEFT_DELTA_ZERO_RIGHT_ZERO)
        .write_code(PLUS_ONE)
        .write_code(FINISH);
    inner
        .write_bit(true)
        .write_signed_varint(-3)
        .write_uvarint(9);
    entities.apply(&EntityPacket::new().update(1, &inner).body())?;

    let mut fixed_array_element = BitWriter::new();
    fixed_array_element
        .write_code(PUSH_ONE_LEFT_DELTA_N_RIGHT_NON_ZERO_PACK_6_BITS)
        .write_bits(1, 3)
        .write_bits(1, 3)
        .write_code(FINISH);
    fixed_array_element.write_uvarint(11);
    entities.apply(&EntityPacket::new().update(1, &fixed_array_element).body())?;

    let mut items = BitWriter::new();
    items
        .write_code(PLUS_FOUR)
        .write_code(PUSH_TWO_LEFT_DELTA_ZERO)
        .write_ubitvar_field_path(1)
        .write_ubitvar_field_path(0)
        .write_code(FINISH);
    items.write_uvarint(2).write_uvarint(5);
    entities.apply(&EntityPacket::new().update(1, &items).body())?;
    assert_eq!(
        entities.changes().next().ok_or("no change")?.paths().len(),
        2
    );

    let schema = Arc::clone(entities.schema());
    let key = |name: &str| schema.field_key(NESTED_CLASS_NAME, name).unwrap();
    let value = |entities: &Entities, name: &str| {
        entities
            .get(EntityIndex::new(1)?)?
            .value(&key(name))
            .map(FieldValue::to_owned_value)
    };
    let expected = [
        ("m_iHealth", Some(FieldValue::Signed(7))),
        ("m_pInner", Some(FieldValue::Presence(true))),
        ("m_pInner.m_nA", Some(FieldValue::Signed(-3))),
        ("m_pInner.m_nB", Some(FieldValue::Unsigned(9))),
        ("m_aSlots.0", Some(FieldValue::Unsigned(0))),
        ("m_aSlots.2", Some(FieldValue::Unsigned(11))),
        ("m_vecItems", Some(FieldValue::ElementCount(2))),
        ("m_vecItems.0.m_nId", Some(FieldValue::Unsigned(0))),
        ("m_vecItems.1.m_nId", Some(FieldValue::Unsigned(5))),
    ];
    for (name, expected) in expected {
        assert_eq!(
            value(&entities, name),
            expected.map(FieldValue::to_owned_value),
            "{name}: the value should be what was written"
        );
    }
    assert_eq!(
        schema.field_name(ClassId(0), &key("m_vecItems.1.m_nId").path()),
        Some("m_vecItems.1.m_nId".to_owned())
    );

    let mut absent = BitWriter::new();
    absent
        .write_code(PLUS_TWO)
        .write_code(FINISH)
        .write_bit(false);
    entities.apply(&EntityPacket::new().update(1, &absent).body())?;
    assert_eq!(
        value(&entities, "m_pInner"),
        Some(FieldValue::Presence(false).to_owned_value())
    );
    assert_eq!(
        value(&entities, "m_pInner.m_nA"),
        None,
        "a field inside an absent struct has no value"
    );
    assert_eq!(
        value(&entities, "m_aSlots.2"),
        Some(FieldValue::Unsigned(11).to_owned_value()),
        "a field outside the absent struct keeps its value"
    );
    Ok(())
}

#[test]
fn a_field_path_that_does_not_end_at_a_value_is_an_error() -> TestResult {
    let mut fixed_array = BitWriter::new();
    fixed_array
        .write_code(native_code("PlusThree")?)
        .write_code(FINISH);
    assert_eq!(
        nested_write_problem(&fixed_array)?,
        (vec![2], FieldWriteProblem::PathEndsBeforeValue)
    );

    let mut struct_element = BitWriter::new();
    struct_element
        .write_code(PLUS_FOUR)
        .write_code(PUSH_ONE_LEFT_DELTA_ZERO_RIGHT_ZERO)
        .write_code(FINISH);
    struct_element.write_uvarint(1);
    assert_eq!(
        nested_write_problem(&struct_element)?,
        (vec![3, 0], FieldWriteProblem::PathEndsBeforeValue)
    );

    let mut past_a_value = BitWriter::new();
    past_a_value
        .write_code(PLUS_ONE)
        .write_code(PUSH_ONE_LEFT_DELTA_ZERO_RIGHT_ZERO)
        .write_code(FINISH);
    past_a_value.write_signed_varint(7);
    assert_eq!(
        nested_write_problem(&past_a_value)?,
        (vec![0, 0], FieldWriteProblem::PathPastValue)
    );
    Ok(())
}

#[test]
fn a_field_path_past_its_array_or_fields_is_an_error() -> TestResult {
    let mut past_the_array = BitWriter::new();
    past_the_array
        .write_code(PUSH_ONE_LEFT_DELTA_N_RIGHT_NON_ZERO_PACK_6_BITS)
        .write_bits(1, 3)
        .write_bits(4, 3)
        .write_code(FINISH);
    assert_eq!(
        nested_write_problem(&past_the_array)?,
        (
            vec![2, 5],
            FieldWriteProblem::ElementIndexPastEnd {
                element_index: 5,
                element_count: 3,
            }
        )
    );

    let mut past_the_fields = BitWriter::new();
    past_the_fields
        .write_code(PLUS_FOUR)
        .write_code(PLUS_FOUR)
        .write_code(FINISH);
    past_the_fields.write_uvarint(0);
    assert_eq!(
        nested_write_problem(&past_the_fields)?,
        (vec![7], FieldWriteProblem::UnknownField)
    );
    Ok(())
}

#[test]
fn a_vector_without_an_element_type_is_undecodable() -> TestResult {
    let mut send_tables = SendTables::default();
    send_tables.serializer(CLASS_NAME, &[value_field("m_vecValues", "CUtlVector")]);
    let schema = send_tables.schema(&[CLASS_NAME])?;
    let (_, undecodable_field) = schema
        .undecodable_classes()
        .next()
        .ok_or("no undecodable class")?;
    assert_eq!(undecodable_field.source, FieldProblem::MissingElementType);
    Ok(())
}

#[test]
fn a_struct_with_more_fields_than_a_field_index_reaches_is_undecodable() -> TestResult {
    let field_names: Vec<String> = (0..=65_536).map(|index| format!("m_n{index}")).collect();
    let fields: Vec<_> = field_names
        .iter()
        .map(|name| value_field(name, "int32"))
        .collect();
    let mut send_tables = SendTables::default();
    send_tables.serializer("CAtTheLimit", &fields[..65_536]);
    send_tables.serializer("CPastTheLimit", &fields);
    let schema = send_tables.schema(&["CAtTheLimit", "CPastTheLimit"])?;
    let undecodable_classes: Vec<_> = schema
        .undecodable_classes()
        .map(|(class, undecodable_field)| (class.name.clone(), undecodable_field.source.clone()))
        .collect();
    assert_eq!(
        undecodable_classes,
        vec![(
            "CPastTheLimit".to_owned(),
            FieldProblem::FieldCountOutOfRange
        )]
    );
    Ok(())
}
