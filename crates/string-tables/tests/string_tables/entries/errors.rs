use super::*;

fn entry_problem(error: StringTableError) -> EntryProblem {
    let StringTableError::Entry { source, .. } = error else {
        panic!("expected an entry error, got {error}");
    };
    source
}

#[test]
fn a_jump_past_the_end_names_the_table_and_row_count() -> TestResult {
    let mut tables = StringTables::new(crate::support::PROTO_SET);
    tables.apply(
        StringTableMessage::Create,
        &create_body("names", &named_rows(&["a"]), Layout::default()),
    )?;
    let update = [Entry::new(
        RowStep::JumpBy(5),
        Key::plain("x"),
        Value::Missing,
    )];
    let error = tables
        .apply(
            StringTableMessage::Update,
            &update_body(0, &update, Layout::default()),
        )
        .unwrap_err();
    assert_eq!(error.to_string(), "cannot read table names");
    assert_eq!(
        std::error::Error::source(&error)
            .ok_or("no source")?
            .to_string(),
        "row index 6 is past the end of the table's 1 rows"
    );
    assert!(matches!(
        entry_problem(error),
        EntryProblem::RowIndexPastEnd {
            row_index: 6,
            row_count: 1
        }
    ));
    Ok(())
}

#[test]
fn an_update_of_an_unknown_table_id_is_an_error() -> TestResult {
    assert!(matches!(
        tables_with_names()?.apply(
            StringTableMessage::Update,
            &update_body(3, &[], Layout::default())
        ),
        Err(StringTableError::UnknownTable {
            table_id: TableId(3)
        })
    ));
    Ok(())
}

#[test]
fn a_second_table_with_the_same_name_is_an_error() -> TestResult {
    assert!(matches!(
        tables_with_names()?.apply(
            StringTableMessage::Create,
            &create_body("names", &[], Layout::default())
        ),
        Err(StringTableError::DuplicateTable { .. })
    ));
    Ok(())
}

#[test]
fn a_key_that_is_not_utf8_is_an_error() -> TestResult {
    let not_text = [Entry::new(
        RowStep::Next,
        Key::Plain(vec![0xff, 0xfe]),
        Value::Missing,
    )];
    assert!(matches!(
        entry_problem(
            tables_with_names()?
                .apply(
                    StringTableMessage::Create,
                    &create_body("binary", &not_text, Layout::default())
                )
                .unwrap_err()
        ),
        EntryProblem::InvalidKeyText
    ));
    Ok(())
}

#[test]
fn a_negative_entry_count_is_an_error() -> TestResult {
    let mut negative =
        CsvcMsgCreateStringTable::decode(&create_body("negative", &[], Layout::default())[..])?;
    negative.num_entries = Some(-1);
    assert!(matches!(
        entry_problem(
            tables_with_names()?
                .apply(StringTableMessage::Create, &negative.encode_to_vec())
                .unwrap_err()
        ),
        EntryProblem::InvalidEntryCount { entry_count: -1 }
    ));
    Ok(())
}

#[test]
fn entry_data_cut_short_is_an_error() -> TestResult {
    let mut message = CsvcMsgCreateStringTable::decode(
        &create_body("cut", &named_rows(&["abc"]), Layout::default())[..],
    )?;
    message.num_entries = Some(2);
    assert!(matches!(
        entry_problem(
            tables_with_names()?
                .apply(StringTableMessage::Create, &message.encode_to_vec())
                .unwrap_err()
        ),
        EntryProblem::Bits(_)
    ));
    Ok(())
}

#[test]
fn an_invalid_create_body_is_a_decode_error() -> TestResult {
    assert!(matches!(
        tables_with_names()?.apply(StringTableMessage::Create, &[0xff, 0xff]),
        Err(StringTableError::Decode {
            message: StringTableMessage::Create,
            ..
        })
    ));
    Ok(())
}

#[test]
fn every_limit_is_reported_with_its_kind() -> TestResult {
    let limits = StringTableLimits {
        max_tables: 2,
        max_rows_per_table: 2,
        max_key_size_bytes: 4,
        max_value_size_bytes: 8,
        max_table_data_size_bytes: 64,
    };
    let limit_kind = |error: StringTableError| {
        let problem = entry_problem(error);
        let EntryProblem::LimitExceeded { kind, .. } = problem else {
            panic!("expected a limit, got {problem}");
        };
        kind
    };
    let fresh = || StringTables::with_limits(crate::support::PROTO_SET, limits);
    let long_key_error = fresh()
        .apply(
            StringTableMessage::Create,
            &create_body("keys", &named_rows(&["toolong"]), Layout::default()),
        )
        .unwrap_err();
    assert_eq!(limit_kind(long_key_error), StringTableLimitKind::KeySize);
    let row_count_error = fresh()
        .apply(
            StringTableMessage::Create,
            &create_body("rows", &named_rows(&["a", "b", "c"]), Layout::default()),
        )
        .unwrap_err();
    assert_eq!(
        limit_kind(row_count_error),
        StringTableLimitKind::RowsPerTable
    );
    let big_value = [Entry::new(
        RowStep::Next,
        Key::plain("a"),
        Value::Bytes(vec![0; 9]),
    )];
    let value_size_error = fresh()
        .apply(
            StringTableMessage::Create,
            &create_body("values", &big_value, Layout::default()),
        )
        .unwrap_err();
    assert_eq!(
        limit_kind(value_size_error),
        StringTableLimitKind::ValueSize
    );
    let compressed_layout = Layout {
        may_be_compressed: true,
        ..Layout::default()
    };
    let big_decompressed = [Entry::new(
        RowStep::Next,
        Key::plain("a"),
        Value::Compressed(snap::raw::Encoder::new().compress_vec(&[0; 100])?),
    )];
    let decompressed_size_error = fresh()
        .apply(
            StringTableMessage::Create,
            &create_body("packed", &big_decompressed, compressed_layout),
        )
        .unwrap_err();
    assert_eq!(
        limit_kind(decompressed_size_error),
        StringTableLimitKind::ValueSize
    );
    let mut tables = fresh();
    tables.apply(
        StringTableMessage::Create,
        &create_body("one", &[], Layout::default()),
    )?;
    tables.apply(
        StringTableMessage::Create,
        &create_body("two", &[], Layout::default()),
    )?;
    let table_count_error = tables
        .apply(
            StringTableMessage::Create,
            &create_body("three", &[], Layout::default()),
        )
        .unwrap_err();
    assert!(matches!(
        table_count_error,
        StringTableError::LimitExceeded {
            kind: StringTableLimitKind::Tables,
            value: 3,
            limit: 2
        }
    ));
    assert_eq!(
        table_count_error.to_string(),
        "the table count is 3, over the limit of 2"
    );
    Ok(())
}

#[test]
fn every_message_after_a_failed_one_is_an_error() {
    let mut tables = StringTables::new(crate::support::PROTO_SET);
    assert!(
        tables
            .apply(
                StringTableMessage::Update,
                &update_body(0, &[], Layout::default())
            )
            .is_err()
    );
    assert!(matches!(
        tables.apply(
            StringTableMessage::Create,
            &create_body("names", &named_rows(&["a"]), Layout::default())
        ),
        Err(StringTableError::AfterError)
    ));
    assert!(tables.is_empty(), "nothing is applied after the failure");
}

#[test]
fn clearing_after_a_failed_message_makes_the_tables_usable_again() -> TestResult {
    let mut tables = StringTables::new(crate::support::PROTO_SET);
    assert!(
        tables
            .apply(
                StringTableMessage::Update,
                &update_body(0, &[], Layout::default())
            )
            .is_err()
    );
    tables.clear();
    tables.apply(
        StringTableMessage::Create,
        &create_body("names", &named_rows(&["a"]), Layout::default()),
    )?;
    assert_eq!(tables.len(), 1);
    Ok(())
}

#[test]
fn an_update_of_a_negative_table_id_is_an_error() -> TestResult {
    let mut tables = tables_with_names()?;
    assert!(matches!(
        tables.apply(
            StringTableMessage::Update,
            &update_body(-1, &named_rows(&["b"]), Layout::default()),
        ),
        Err(StringTableError::TableIdOutOfRange { raw_table_id: -1 })
    ));
    Ok(())
}

fn fixed_size_error(
    size_bits: i32,
    limits: StringTableLimits,
) -> Result<StringTableError, &'static str> {
    let body = create_body(
        "fixed",
        &named_rows(&["a"]),
        Layout {
            fixed_size_bits: Some(size_bits),
            ..Layout::default()
        },
    );
    StringTables::with_limits(crate::support::PROTO_SET, limits)
        .apply(StringTableMessage::Create, &body)
        .err()
        .ok_or("the fixed value size is accepted")
}

#[test]
fn a_negative_fixed_value_size_is_invalid_and_an_oversized_one_is_over_its_limit() -> TestResult {
    let limits = StringTableLimits {
        max_value_size_bytes: 4,
        ..StringTableLimits::default()
    };
    let negative = entry_problem(fixed_size_error(-1, limits)?);
    assert!(
        matches!(
            negative,
            EntryProblem::InvalidFixedValueSize { size_bits: -1 }
        ),
        "{negative}"
    );
    let oversized = entry_problem(fixed_size_error(33, limits)?);
    assert!(
        matches!(
            oversized,
            EntryProblem::LimitExceeded {
                kind: StringTableLimitKind::ValueSize,
                value: 5,
                limit: 4,
            }
        ),
        "{oversized}"
    );
    Ok(())
}

#[test]
fn a_declared_decompressed_size_over_its_limit_is_refused_before_decompressing() {
    let gibibyte_snappy_header = vec![0x80, 0x80, 0x80, 0x80, 0x04, 0x00];
    let compressed_layout = Layout {
        may_be_compressed: true,
        ..Layout::default()
    };
    let value = [Entry::new(
        RowStep::Next,
        Key::plain("a"),
        Value::Compressed(gibibyte_snappy_header.clone()),
    )];
    let value_error = StringTables::new(crate::support::PROTO_SET)
        .apply(
            StringTableMessage::Create,
            &create_body("values", &value, compressed_layout),
        )
        .unwrap_err();
    assert!(matches!(
        entry_problem(value_error),
        EntryProblem::LimitExceeded {
            kind: StringTableLimitKind::ValueSize,
            value: 0x4000_0000,
            limit,
        } if limit == StringTableLimits::default().max_value_size_bytes
    ));

    let table_data = raw_create_body(RawCreate {
        table_name: "table data",
        entry_count: 1,
        flags: 0,
        fixed_size_bits: None,
        size_encoding: ValueSizeEncoding::Ubitvar,
        is_data_compressed: true,
        entry_data: gibibyte_snappy_header,
    });
    let table_data_error = StringTables::new(crate::support::PROTO_SET)
        .apply(StringTableMessage::Create, &table_data)
        .unwrap_err();
    assert!(matches!(
        entry_problem(table_data_error),
        EntryProblem::LimitExceeded {
            kind: StringTableLimitKind::TableDataSize,
            value: 0x4000_0000,
            limit,
        } if limit == StringTableLimits::default().max_table_data_size_bytes
    ));
}

#[test]
fn compressed_table_data_larger_than_its_limit_is_an_error() -> TestResult {
    let entries: Vec<Entry> = (0..64)
        .map(|number| {
            Entry::new(
                RowStep::Next,
                Key::plain(&number.to_string()),
                Value::Missing,
            )
        })
        .collect();
    let entry_data = entry_data(&entries, Layout::default());
    let body = raw_create_body(RawCreate {
        table_name: "big",
        entry_count: 64,
        flags: 0,
        fixed_size_bits: None,
        size_encoding: ValueSizeEncoding::Ubitvar,
        is_data_compressed: true,
        entry_data: snap::raw::Encoder::new().compress_vec(&entry_data)?,
    });
    let limits = StringTableLimits {
        max_table_data_size_bytes: entry_data.len() - 1,
        ..StringTableLimits::default()
    };
    let error = StringTables::with_limits(crate::support::PROTO_SET, limits)
        .apply(StringTableMessage::Create, &body)
        .unwrap_err();
    let EntryProblem::LimitExceeded { kind, .. } = entry_problem(error) else {
        panic!("expected a limit");
    };
    assert_eq!(kind, StringTableLimitKind::TableDataSize);
    Ok(())
}
