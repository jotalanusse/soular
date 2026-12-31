use super::*;

fn element_count_update(element_count: u64) -> BitWriter {
    let mut fields = BitWriter::new();
    fields
        .write_code(PLUS_FOUR)
        .write_code(FINISH)
        .write_uvarint(element_count);
    fields
}

#[test]
fn a_vector_growing_past_the_storage_limit_is_an_error() -> TestResult {
    let limits = EntityLimits {
        max_stored_values: 64,
        ..EntityLimits::default()
    };
    let mut entities = entities_with(EntityOptions {
        limits,
        ..EntityOptions::default()
    })?;
    entities.apply(&EntityPacket::new().create(5, &first_field_values()).body())?;
    let error = entities
        .apply(
            &EntityPacket::new()
                .update(5, &element_count_update(60))
                .body(),
        )
        .unwrap_err();
    assert!(
        matches!(
            error,
            EntityError::LimitExceeded {
                kind: EntityLimitKind::StoredValues,
                limit: 64,
                ..
            }
        ),
        "{error}"
    );
    Ok(())
}

#[test]
fn a_baseline_copy_past_the_storage_limit_has_the_same_shape_as_a_vector_growing_past_it()
-> TestResult {
    let mut entities = entities_with_limits(EntityLimits {
        max_stored_values: 1,
        ..EntityLimits::default()
    })?;
    let error = entities
        .apply(&EntityPacket::new().create(5, &first_field_values()).body())
        .unwrap_err();
    assert!(
        matches!(
            error,
            EntityError::LimitExceeded {
                kind: EntityLimitKind::StoredValues,
                limit: 1,
                ..
            }
        ),
        "{error}"
    );
    Ok(())
}

#[test]
fn shrinking_a_vector_gives_back_its_storage() -> TestResult {
    let limits = EntityLimits {
        max_stored_values: 64,
        ..EntityLimits::default()
    };
    let mut entities = entities_with(EntityOptions {
        limits,
        ..EntityOptions::default()
    })?;
    entities.apply(&EntityPacket::new().create(5, &first_field_values()).body())?;
    let grow_vector = element_count_update(40);
    let shrink_vector = element_count_update(1);
    for _ in 0..100 {
        entities.apply(&EntityPacket::new().update(5, &grow_vector).body())?;
        entities.apply(&EntityPacket::new().update(5, &shrink_vector).body())?;
    }
    Ok(())
}

fn entities_with_limits(limits: EntityLimits) -> Result<Entities, EntityError> {
    entities_with(EntityOptions {
        limits,
        ..EntityOptions::default()
    })
}

#[test]
fn vector_elements_past_the_last_path_component_are_not_walked() -> TestResult {
    let mut entities = entities_with_limits(EntityLimits {
        max_vector_elements: 1 << 17,
        ..EntityLimits::default()
    })?;
    entities.apply(&EntityPacket::new().create(5, &first_field_values()).body())?;
    entities.apply(
        &EntityPacket::new()
            .update(5, &element_count_update(65_537))
            .body(),
    )?;
    let entity = entities
        .get(EntityIndex::new(5).ok_or("not an entity index")?)
        .ok_or("no entity at index 5")?;
    let element_paths: Vec<Vec<u16>> = entity
        .values()
        .into_iter()
        .map(|(path, _)| path.components().to_vec())
        .filter(|components| components.len() == 2)
        .collect();
    assert_eq!(element_paths.len(), 65_536);
    assert_eq!(element_paths.last(), Some(&vec![3, u16::MAX]));
    Ok(())
}

#[test]
fn a_vector_count_past_the_element_limit_is_an_error() -> TestResult {
    let mut entities = entities_with_limits(EntityLimits {
        max_vector_elements: 4,
        ..EntityLimits::default()
    })?;
    entities.apply(&EntityPacket::new().create(5, &first_field_values()).body())?;
    let error = entities
        .apply(
            &EntityPacket::new()
                .update(5, &element_count_update(5))
                .body(),
        )
        .unwrap_err();
    assert!(
        matches!(
            error,
            EntityError::Field {
                source: FieldWriteProblem::LimitExceeded {
                    kind: EntityLimitKind::VectorElements,
                    value: 5,
                    limit: 4,
                },
                ..
            }
        ),
        "{error:?}"
    );
    assert_eq!(
        error.to_string(),
        "cannot write the field at path 3 of entity 5 (CTestEntity)"
    );
    assert_eq!(
        std::error::Error::source(&error)
            .ok_or("no source")?
            .to_string(),
        "the element count of one vector is 5, over the limit of 4"
    );
    Ok(())
}

#[test]
fn a_vector_element_written_past_the_element_limit_is_an_error() -> TestResult {
    let mut entities = entities_with_limits(EntityLimits {
        max_vector_elements: 4,
        ..EntityLimits::default()
    })?;
    entities.apply(&EntityPacket::new().create(5, &first_field_values()).body())?;
    let mut fields = BitWriter::new();
    fields
        .write_code(PLUS_FOUR)
        .write_code(PUSH_ONE_LEFT_DELTA_ZERO_RIGHT_ZERO)
        .write_code(PLUS_FOUR)
        .write_code(FINISH);
    fields.write_uvarint(2).write_uvarint(7).write_uvarint(9);
    let result = entities.apply(&EntityPacket::new().update(5, &fields).body());
    assert!(
        matches!(
            result,
            Err(EntityError::Field {
                source: FieldWriteProblem::LimitExceeded {
                    kind: EntityLimitKind::VectorElements,
                    value: 5,
                    limit: 4,
                },
                ..
            })
        ),
        "{result:?}"
    );
    Ok(())
}

#[test]
fn an_update_with_more_field_paths_than_the_limit_is_an_error() -> TestResult {
    let mut entities = entities_with_limits(EntityLimits {
        max_field_paths: 3,
        ..EntityLimits::default()
    })?;
    let result = entities.apply(&EntityPacket::new().create(5, &first_field_values()).body());
    assert!(
        matches!(
            result,
            Err(EntityError::FieldPaths {
                source: FieldPathProblem::LimitExceeded {
                    kind: EntityLimitKind::FieldPaths,
                    value: 4,
                    limit: 3,
                },
                ..
            })
        ),
        "{result:?}"
    );
    let error = result.unwrap_err();
    assert_eq!(
        error.to_string(),
        "cannot read the changed field paths of entity 5 (CTestEntity)"
    );
    assert_eq!(
        std::error::Error::source(&error)
            .ok_or("no source")?
            .to_string(),
        "the changed field path count of one entity update is 4, over the limit of 3"
    );
    Ok(())
}

#[test]
fn skips_past_the_skipped_entity_limit_are_counted_but_not_kept() -> TestResult {
    let mut damaged = first_field_values();
    damaged.write_bit(false);
    let body = EntityPacket::new()
        .create(5, &damaged)
        .create(7, &damaged)
        .body();
    let mut entities = entities_with(EntityOptions {
        mode: DecodeMode::Lenient,
        limits: EntityLimits {
            max_skipped_entities: 1,
            ..EntityLimits::default()
        },
        ..EntityOptions::default()
    })?;
    entities.apply(&body)?;
    assert_eq!(entities.skipped_count(), 2);
    assert_eq!(entities.skipped().len(), 1);
    assert_eq!(
        entities.skipped()[0].location.entity_index,
        EntityIndex::new(5).ok_or("not an entity index")?
    );
    Ok(())
}

#[test]
fn a_fixed_array_past_the_element_limit_is_undecodable_with_its_length() -> TestResult {
    let mut send_tables = SendTables::default();
    send_tables.serializer("CHuge", &[value_field("m_aValues", "uint32[65537]")]);
    let schema = send_tables.schema(&["CHuge"])?;
    let (_, undecodable_field) = schema
        .undecodable_classes()
        .next()
        .ok_or("no undecodable class")?;
    assert_eq!(
        undecodable_field.source,
        FieldProblem::LimitExceeded {
            kind: SchemaLimitKind::FixedArrayElements,
            value: 65_537,
            limit: 65_536,
        }
    );
    Ok(())
}

#[test]
fn a_struct_with_more_values_than_field_indices_reach_is_rejected_without_allocating_it()
-> TestResult {
    let names: Vec<String> = (0..=4).map(|level| format!("CLevel{level}")).collect();
    let pointer_names: Vec<String> = (0..16).map(|index| format!("m_p{index}")).collect();
    let mut send_tables = SendTables::default();
    send_tables.serializer(&names[0], &[value_field("m_nValue", "int32")]);
    for level in 1..names.len() {
        let pointers: Vec<_> = pointer_names
            .iter()
            .map(|name| pointer_field(name, &names[level - 1]))
            .collect();
        send_tables.serializer(&names[level], &pointers);
    }
    send_tables.serializer(
        "CArrays",
        &[
            value_field("m_aFirst", "uint32[40000]"),
            value_field("m_aSecond", "uint32[40000]"),
        ],
    );
    let schema = send_tables.schema(&["CLevel3", "CLevel4", "CArrays"])?;
    let undecodable_classes: Vec<_> = schema
        .undecodable_classes()
        .map(|(class, undecodable_field)| {
            (
                class.name.clone(),
                undecodable_field.field_name.clone(),
                undecodable_field.source.clone(),
            )
        })
        .collect();
    let struct_values = |value| FieldProblem::LimitExceeded {
        kind: SchemaLimitKind::StructValues,
        value,
        limit: 65_536,
    };
    assert_eq!(
        undecodable_classes,
        vec![
            (
                "CLevel4".to_owned(),
                "m_p7".to_owned(),
                struct_values(67_720)
            ),
            (
                "CArrays".to_owned(),
                "m_aSecond".to_owned(),
                struct_values(80_000)
            ),
        ]
    );
    Ok(())
}

#[test]
fn a_struct_nested_deeper_than_field_paths_reach_is_rejected() -> TestResult {
    let mut send_tables = SendTables::default();
    send_tables.serializer("CLevel0", &[value_field("m_nValue", "int32")]);
    for level in 1..=10 {
        let below = format!("CLevel{}", level - 1);
        send_tables.serializer(
            &format!("CLevel{level}"),
            &[pointer_field("m_next", &below)],
        );
    }
    let schema = send_tables.schema(&["CLevel9", "CLevel10"])?;
    let undecodable_classes: Vec<_> = schema
        .undecodable_classes()
        .map(|(class, undecodable_field)| (class.name.clone(), undecodable_field.source.clone()))
        .collect();
    assert_eq!(
        undecodable_classes,
        vec![(
            "CLevel10".to_string(),
            FieldProblem::NestingDepthOutOfRange { depth: 11 }
        )]
    );
    assert!(
        schema
            .field_key(
                "CLevel9",
                "m_next.m_next.m_next.m_next.m_next.m_next.m_next.m_next.m_next.m_nValue"
            )
            .is_ok()
    );
    Ok(())
}

#[test]
fn a_message_with_more_entries_than_its_limit_is_an_error() -> TestResult {
    let options = EntityOptions {
        limits: EntityLimits {
            max_entries: 1,
            ..EntityLimits::default()
        },
        ..EntityOptions::default()
    };
    let body = EntityPacket::new()
        .create(1, &first_field_values())
        .create(2, &first_field_values())
        .body();
    assert!(matches!(
        entities_with(options)?.apply(&body),
        Err(EntityError::LimitExceeded {
            value: 2,
            limit: 1,
            ..
        })
    ));
    Ok(())
}
