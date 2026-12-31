mod recording;

use soular_ids::{RowIndex, TableId};
use soular_string_tables::{
    SnapshotRow, SnapshotTable, StringTableBufferId, StringTableKeySource, StringTableMessage,
    StringTableObservation, StringTableObserver, StringTableOperation, StringTableSnapshot,
    StringTableSpanKind, StringTableValueSource, StringTables, ValueSizeEncoding,
};
use soular_test_support::TestResult;

use crate::support::{
    Entry, Key, Layout, RawCreate, RowStep, Value, create_body, entry_data, named_rows,
    raw_create_body, update_body,
};

use recording::Recording;

struct Disabled;

impl StringTableObserver for Disabled {
    const IS_ENABLED: bool = false;

    fn observe(&mut self, _observation: StringTableObservation<'_>) {
        panic!("a disabled observer was called");
    }
}

#[test]
fn literal_ranges_partition_the_selected_last_string_data_field() -> TestResult {
    let row = [Entry::new(
        RowStep::Next,
        Key::plain("a"),
        Value::Bytes(vec![7]),
    )];
    let mut body = create_body("names", &row, Layout::default());
    let selected = entry_data(
        &[Entry::new(
            RowStep::Next,
            Key::plain("b"),
            Value::Bytes(vec![9]),
        )],
        Layout::default(),
    );
    let start_bytes = body.len() + 2;
    body.extend_from_slice(&[0x3a, 5]);
    body.extend_from_slice(&selected);
    let mut tables = StringTables::new(crate::support::PROTO_SET);
    let mut recording = Recording::default();
    tables.apply_with_observer(StringTableMessage::Create, &body, &mut recording)?;
    recording.assert_partitions(&body);
    assert_eq!(
        recording.body_ranges[&StringTableBufferId::Encoded],
        Some(start_bytes..start_bytes + 5)
    );
    assert_eq!(
        recording.ranges(StringTableBufferId::Encoded),
        [0..1, 1..3, 3..19, 19..26, 26..34, 34..40]
    );
    assert_eq!(recording.keys[0].2.as_deref(), Some("b"));
    assert_eq!(recording.values[0].2.as_deref(), Some([9].as_slice()));
    assert_eq!(recording.commits.len(), 1);
    let current = &recording.written_rows[0].1.current;
    let stored = tables
        .table(TableId(0))
        .ok_or("missing table")?
        .row(RowIndex(0))
        .ok_or("missing row")?;
    assert_eq!(current, stored);
    assert_eq!(
        current.value().ok_or("missing value")?.as_ptr(),
        stored.value().ok_or("missing value")?.as_ptr()
    );
    assert_eq!(recording.result, Some(true));
    Ok(())
}

#[test]
fn omitted_keys_reference_prior_rows_while_omitted_values_clear_them() -> TestResult {
    let mut tables = StringTables::new(crate::support::PROTO_SET);
    tables.apply(
        StringTableMessage::Create,
        &create_body(
            "names",
            &[Entry::new(
                RowStep::Next,
                Key::plain("a"),
                Value::Bytes(vec![7]),
            )],
            Layout::default(),
        ),
    )?;
    let rewritten = update_body(
        0,
        &[Entry::new(
            RowStep::Next,
            Key::plain("a"),
            Value::Bytes(vec![7]),
        )],
        Layout::default(),
    );
    let mut same_contents = Recording::default();
    tables.apply_with_observer(StringTableMessage::Update, &rewritten, &mut same_contents)?;
    assert_eq!(
        same_contents.keys[0].1,
        StringTableKeySource::Written { history: None }
    );
    assert!(same_contents.written_rows[0].1.is_unchanged());
    let body = update_body(
        0,
        &[Entry::new(RowStep::Next, Key::Missing, Value::Missing)],
        Layout::default(),
    );
    let mut recording = Recording::default();
    tables.apply_with_observer(StringTableMessage::Update, &body, &mut recording)?;
    recording.assert_partitions(&body);
    assert_eq!(
        recording.ranges(StringTableBufferId::Encoded),
        [0..1, 1..2, 2..3, 3..8]
    );
    assert_eq!(recording.keys[0].1, StringTableKeySource::Inherited);
    assert_eq!(recording.keys[0].2.as_deref(), Some("a"));
    assert_eq!(recording.values[0].1, StringTableValueSource::Cleared);
    assert_eq!(recording.values[0].2, None);
    assert_eq!(
        recording.written_rows[0]
            .1
            .previous
            .as_ref()
            .and_then(|row| row.value()),
        Some([7].as_slice())
    );
    Ok(())
}

#[test]
fn history_origins_follow_the_oldest_of_the_last_32_entries() -> TestResult {
    let names = (0..40)
        .map(|index| format!("k{index:02}"))
        .collect::<Vec<_>>();
    let mut rows = named_rows(&names.iter().map(String::as_str).collect::<Vec<_>>());
    for (position, prefix, suffix) in [(0, 3, "x"), (31, 3, "y"), (31, 31, "z")] {
        rows.push(Entry::new(
            RowStep::Next,
            Key::from_history(position, prefix, suffix),
            Value::Missing,
        ));
    }
    let body = create_body("names", &rows, Layout::default());
    let mut tables = StringTables::new(crate::support::PROTO_SET);
    let mut recording = Recording::default();
    tables.apply_with_observer(StringTableMessage::Create, &body, &mut recording)?;
    recording.assert_partitions(&body);
    for (entry, source, requested, used, key) in [
        (40, 8, 3, 3, "k08x"),
        (41, 40, 3, 3, "k08y"),
        (42, 41, 31, 4, "k08yz"),
    ] {
        let StringTableKeySource::Written {
            history: Some(history),
        } = recording.keys[entry].1
        else {
            return Err("missing history origin".into());
        };
        assert_eq!(history.source_entry_index, Some(source));
        assert_eq!(history.requested_prefix_size_bytes, requested);
        assert_eq!(history.used_prefix_size_bytes, used);
        assert_eq!(recording.keys[entry].2.as_deref(), Some(key));
    }
    Ok(())
}

#[test]
fn nested_snappy_outputs_retain_exact_input_spans_and_separate_buffers() -> TestResult {
    let layout = Layout {
        may_be_compressed: true,
        ..Layout::default()
    };
    let rows = [Entry::new(
        RowStep::Next,
        Key::plain("a"),
        Value::Compressed(vec![3, 8, 7, 9, 11]),
    )];
    let entries = entry_data(&rows, layout);
    assert_eq!(entries.len(), 9);
    let mut compressed = vec![9, 32];
    compressed.extend_from_slice(&entries);
    let body = raw_create_body(RawCreate {
        table_name: "names",
        entry_count: 1,
        flags: 1,
        fixed_size_bits: None,
        size_encoding: layout.size_encoding,
        is_data_compressed: true,
        entry_data: compressed,
    });
    let mut tables = StringTables::new(crate::support::PROTO_SET);
    let mut recording = Recording::default();
    tables.apply_with_observer(StringTableMessage::Create, &body, &mut recording)?;
    recording.assert_partitions(&body);
    assert_eq!(
        recording.ranges(StringTableBufferId::Encoded),
        std::iter::once(0..88).collect::<Vec<_>>()
    );
    assert_eq!(
        recording.ranges(StringTableBufferId::Entries),
        [0..1, 1..3, 3..19, 19..27, 27..67, 67..72]
    );
    assert_eq!(
        recording.ranges(StringTableBufferId::Value(RowIndex(0))),
        std::iter::once(0..24).collect::<Vec<_>>()
    );
    assert_eq!(recording.transforms.len(), 2);
    assert_eq!(
        recording.transforms[0].1.buffer,
        StringTableBufferId::Encoded
    );
    assert_eq!(
        recording.transforms[1].1.buffer,
        StringTableBufferId::Entries
    );
    assert_eq!(
        (
            recording.transforms[1].1.start_bits,
            recording.transforms[1].1.end_bits
        ),
        (27, 67)
    );
    assert_eq!(recording.transforms[1].2, [3, 8, 7, 9, 11]);
    assert_eq!(
        recording.values[0].2.as_deref(),
        Some([7, 9, 11].as_slice())
    );
    Ok(())
}

#[test]
fn fixed_sub_byte_values_keep_their_wire_extent_and_derived_upper_zero_bits() -> TestResult {
    let layout = Layout {
        fixed_size_bits: Some(2),
        ..Layout::default()
    };
    let rows = [Entry::new(
        RowStep::Next,
        Key::Missing,
        Value::FixedBits {
            value: 3,
            size_bits: 2,
        },
    )];
    let body = create_body("names", &rows, layout);
    let mut tables = StringTables::new(crate::support::PROTO_SET);
    let mut recording = Recording::default();
    tables.apply_with_observer(StringTableMessage::Create, &body, &mut recording)?;
    recording.assert_partitions(&body);
    assert_eq!(
        recording.ranges(StringTableBufferId::Encoded),
        [0..1, 1..2, 2..3, 3..5, 5..8]
    );
    assert_eq!(recording.keys[0].1, StringTableKeySource::Missing);
    assert_eq!(recording.values[0].2.as_deref(), Some([3].as_slice()));
    let StringTableValueSource::Written {
        span,
        decoded_buffer,
    } = recording.values[0].1
    else {
        return Err("missing written value".into());
    };
    assert_eq!(
        (span.start_bits, span.end_bits, decoded_buffer),
        (3, 5, None)
    );
    Ok(())
}

#[test]
fn failed_rows_roll_back_provisional_fields_and_failed_creates_do_not_publish_tables() {
    let layout = Layout {
        may_be_compressed: true,
        ..Layout::default()
    };
    let rows = [
        Entry::new(RowStep::Next, Key::plain("a"), Value::Bytes(vec![7])),
        Entry::new(
            RowStep::Next,
            Key::plain("b"),
            Value::Compressed(vec![3, 255]),
        ),
    ];
    let body = create_body("names", &rows, layout);
    let mut tables = StringTables::new(crate::support::PROTO_SET);
    let mut recording = Recording::default();
    assert!(
        tables
            .apply_with_observer(StringTableMessage::Create, &body, &mut recording)
            .is_err()
    );
    assert_eq!(recording.commits.len(), 1);
    assert_eq!(recording.rollbacks.len(), 1);
    assert_eq!(
        (
            recording.rollbacks[0].0.row_index,
            recording.rollbacks[0].1,
            recording.rollbacks[0].2
        ),
        (RowIndex(1), 5, 1)
    );
    assert_eq!(recording.keys.len(), 1);
    assert_eq!(recording.values.len(), 1);
    assert_eq!(tables.len(), 0);
    assert_eq!(tables.changes().len(), 1);
    assert_eq!(recording.result, Some(false));
    let mut later = Recording::default();
    assert!(
        tables
            .apply_with_observer(StringTableMessage::Create, &body, &mut later)
            .is_err()
    );
    assert!(later.buffers.is_empty());
    assert_eq!(later.result, Some(false));
    tables.clear();
    let compressed = raw_create_body(RawCreate {
        table_name: "names",
        entry_count: 1,
        flags: 0,
        fixed_size_bits: None,
        size_encoding: Layout::default().size_encoding,
        is_data_compressed: true,
        entry_data: vec![0x80],
    });
    let mut failed_transform = Recording::default();
    assert!(
        tables
            .apply_with_observer(
                StringTableMessage::Create,
                &compressed,
                &mut failed_transform
            )
            .is_err()
    );
    assert_eq!(failed_transform.transforms, []);
    assert_eq!(failed_transform.rollbacks, []);
    assert_eq!(failed_transform.result, Some(false));
}

#[test]
fn snapshot_origins_keep_table_ordinals_and_unknown_names_restore_nothing() -> TestResult {
    let mut tables = StringTables::new(crate::support::PROTO_SET);
    tables.apply(
        StringTableMessage::Create,
        &create_body("names", &named_rows(&["a"]), Layout::default()),
    )?;
    let saved = tables.iter().cloned().collect::<Vec<_>>();
    let snapshot_row = |key: &str| SnapshotRow {
        key: Some(key.to_owned()),
        value: Some(vec![1, 2]),
    };
    let mut snapshot = StringTableSnapshot {
        tables: vec![
            SnapshotTable {
                name: "names".to_owned(),
                rows: vec![snapshot_row("first")],
            },
            SnapshotTable {
                name: "absent".to_owned(),
                rows: vec![snapshot_row("last")],
            },
        ],
    };
    let mut failed = Recording::default();
    assert!(
        tables
            .restore_with_observer(&snapshot, &mut failed)
            .is_err()
    );
    assert_eq!(tables.iter().cloned().collect::<Vec<_>>(), saved);
    assert_eq!(failed.restored_rows, []);
    assert_eq!(failed.result, Some(false));
    snapshot.tables[1].name = "names".to_owned();
    let mut recording = Recording::default();
    tables.restore_with_observer(&snapshot, &mut recording)?;
    assert_eq!(recording.operation, Some(StringTableOperation::Restore));
    assert_eq!(
        recording.restored_tables,
        [(TableId(0), 0, 1), (TableId(0), 1, 1)]
    );
    assert_eq!(
        recording
            .restored_rows
            .iter()
            .map(|(_, table_index, row_index, row)| (*table_index, *row_index, row.key()))
            .collect::<Vec<_>>(),
        [
            (0, RowIndex(0), Some("first")),
            (1, RowIndex(0), Some("last"))
        ]
    );
    assert_eq!(
        tables
            .table(TableId(0))
            .ok_or("missing table")?
            .row(RowIndex(0))
            .ok_or("missing row")?
            .key(),
        Some("last")
    );
    assert!(recording.buffers.is_empty());
    assert_eq!(recording.spans, []);
    tables.apply(
        StringTableMessage::Update,
        &update_body(
            0,
            &[Entry::new(RowStep::Next, Key::Missing, Value::Missing)],
            Layout::default(),
        ),
    )?;
    Ok(())
}

#[test]
fn enabled_and_disabled_observation_preserve_all_state_and_failure_results() -> TestResult {
    let mut ordinary = StringTables::new(crate::support::PROTO_SET);
    let mut observed = ordinary.clone();
    let mut disabled = ordinary.clone();
    let residual = create_body(
        "names",
        &[Entry::new(RowStep::Next, Key::Missing, Value::Missing)],
        Layout::default(),
    );
    let raw = raw_create_body(RawCreate {
        table_name: "residual",
        entry_count: 1,
        flags: 0,
        fixed_size_bits: None,
        size_encoding: Layout::default().size_encoding,
        is_data_compressed: false,
        entry_data: vec![1, 0xa5],
    });
    let mut residual_tables = StringTables::new(crate::support::PROTO_SET);
    let mut recording = Recording::default();
    residual_tables.apply_with_observer(StringTableMessage::Create, &raw, &mut recording)?;
    recording.assert_partitions(&raw);
    assert!(
        recording
            .spans
            .iter()
            .any(|(span, _, kind)| *kind == StringTableSpanKind::Residual
                && (span.start_bits, span.end_bits) == (3, 16))
    );
    let messages = [
        (StringTableMessage::Create, residual),
        (
            StringTableMessage::Update,
            update_body(
                0,
                &[Entry::new(
                    RowStep::Next,
                    Key::plain("b"),
                    Value::Bytes(vec![9]),
                )],
                Layout::default(),
            ),
        ),
        (StringTableMessage::ClearAll, Vec::new()),
        (
            StringTableMessage::Create,
            create_body("names", &named_rows(&["c"]), Layout::default()),
        ),
        (
            StringTableMessage::Update,
            update_body(99, &[], Layout::default()),
        ),
        (
            StringTableMessage::Create,
            create_body("other", &[], Layout::default()),
        ),
    ];
    for (message, body) in messages {
        let expected = ordinary
            .apply(message, &body)
            .map_err(|error| error.to_string());
        assert_eq!(
            observed
                .apply_with_observer(message, &body, &mut Recording::default())
                .map_err(|error| error.to_string()),
            expected
        );
        assert_eq!(
            disabled
                .apply_with_observer(message, &body, &mut Disabled)
                .map_err(|error| error.to_string()),
            expected
        );
        assert_eq!(
            ordinary.iter().cloned().collect::<Vec<_>>(),
            observed.iter().cloned().collect::<Vec<_>>()
        );
        assert_eq!(
            ordinary.iter().cloned().collect::<Vec<_>>(),
            disabled.iter().cloned().collect::<Vec<_>>()
        );
        assert_eq!(ordinary.changes(), observed.changes());
        assert_eq!(ordinary.changes(), disabled.changes());
    }
    Ok(())
}

#[test]
fn unresolved_history_and_empty_fixed_values_are_explicit_without_invented_sources() -> TestResult {
    let layout = Layout {
        fixed_size_bits: Some(0),
        ..Layout::default()
    };
    let rows = [Entry::new(
        RowStep::Next,
        Key::from_history(5, 4, "plain"),
        Value::FixedBits {
            value: 0,
            size_bits: 0,
        },
    )];
    let body = create_body("names", &rows, layout);
    let mut tables = StringTables::new(crate::support::PROTO_SET);
    let mut recording = Recording::default();
    tables.apply_with_observer(StringTableMessage::Create, &body, &mut recording)?;
    recording.assert_partitions(&body);
    let StringTableKeySource::Written {
        history: Some(history),
    } = recording.keys[0].1
    else {
        return Err("missing history origin".into());
    };
    assert_eq!(history.source_entry_index, None);
    assert_eq!(
        (
            history.requested_prefix_size_bytes,
            history.used_prefix_size_bytes
        ),
        (4, 0)
    );
    assert_eq!(recording.keys[0].2.as_deref(), Some("plain"));
    assert_eq!(recording.values[0].2.as_deref(), Some([].as_slice()));
    let StringTableValueSource::Written { span, .. } = recording.values[0].1 else {
        return Err("missing value origin".into());
    };
    assert_eq!(span.start_bits, span.end_bits);
    Ok(())
}

#[test]
fn both_value_size_encodings_keep_independently_named_header_bit_bounds() -> TestResult {
    for (size_encoding, data_start_bits) in [
        (ValueSizeEncoding::Ubitvar, 26),
        (ValueSizeEncoding::SeventeenBits, 37),
    ] {
        let layout = Layout {
            size_encoding,
            ..Layout::default()
        };
        let body = create_body(
            "names",
            &[Entry::new(
                RowStep::Next,
                Key::plain("a"),
                Value::Bytes(vec![7]),
            )],
            layout,
        );
        let mut tables = StringTables::new(crate::support::PROTO_SET);
        let mut recording = Recording::default();
        tables.apply_with_observer(StringTableMessage::Create, &body, &mut recording)?;
        recording.assert_partitions(&body);
        let header = recording
            .spans
            .iter()
            .find(|(_, _, kind)| *kind == StringTableSpanKind::ValueHeader)
            .ok_or("missing value header")?
            .0;
        assert_eq!((header.start_bits, header.end_bits), (19, data_start_bits));
        let StringTableValueSource::Written { span, .. } = recording.values[0].1 else {
            return Err("missing value origin".into());
        };
        assert_eq!(
            (span.start_bits, span.end_bits),
            (data_start_bits, data_start_bits + 8)
        );
    }
    Ok(())
}
