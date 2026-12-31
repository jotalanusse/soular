mod errors;
mod snapshots;

use prost::Message;

use soular_ids::{RowIndex, TableId};
use soular_protos::v6711::CsvcMsgCreateStringTable;
use soular_string_tables::{
    EntryProblem, RowChangeKind, SnapshotRow, SnapshotTable, StringTableError,
    StringTableLimitKind, StringTableLimits, StringTableMessage, StringTableSnapshot, StringTables,
    ValueLayout, ValueSizeEncoding,
};
use soular_test_support::TestResult;

use crate::support::{
    Entry, Key, Layout, RawCreate, RowStep, Value, create_body, entry_data, named_rows,
    raw_create_body, update_body,
};

fn keys(tables: &StringTables, table_name: &str) -> Vec<Option<String>> {
    tables
        .table_by_name(table_name)
        .map_or_else(Vec::new, |table| {
            table
                .rows()
                .iter()
                .map(|row| row.key().map(str::to_owned))
                .collect()
        })
}

fn values(tables: &StringTables, table_name: &str) -> Vec<Option<Vec<u8>>> {
    tables
        .table_by_name(table_name)
        .map_or_else(Vec::new, |table| {
            table
                .rows()
                .iter()
                .map(|row| row.value().map(<[u8]>::to_vec))
                .collect()
        })
}

fn tables_with_names() -> Result<StringTables, StringTableError> {
    let mut tables = StringTables::new(crate::support::PROTO_SET);
    tables.apply(
        StringTableMessage::Create,
        &create_body("names", &named_rows(&["a"]), Layout::default()),
    )?;
    Ok(tables)
}

#[test]
fn jumps_are_relative_to_the_previous_entry() -> TestResult {
    let mut tables = StringTables::new(crate::support::PROTO_SET);
    tables.apply(
        StringTableMessage::Create,
        &create_body("names", &named_rows(&["a", "b", "c"]), Layout::default()),
    )?;
    let update = [
        Entry::new(RowStep::JumpBy(0), Key::Missing, Value::Bytes(vec![7])),
        Entry::new(RowStep::JumpBy(0), Key::plain("d"), Value::Missing),
    ];
    tables.apply(
        StringTableMessage::Update,
        &update_body(0, &update, Layout::default()),
    )?;
    assert_eq!(
        keys(&tables, "names"),
        ["a", "b", "c", "d"].map(|key| Some(key.to_owned()))
    );
    assert_eq!(values(&tables, "names")[1], Some(vec![7]));
    let written: Vec<(RowIndex, RowChangeKind)> = tables
        .changes()
        .iter()
        .map(|change| (change.row_index, change.kind()))
        .collect();
    assert_eq!(
        written,
        [
            (RowIndex(1), RowChangeKind::Updated),
            (RowIndex(3), RowChangeKind::Created)
        ]
    );
    Ok(())
}

#[test]
fn a_history_key_reuses_a_prefix_of_an_earlier_key() -> TestResult {
    let mut tables = StringTables::new(crate::support::PROTO_SET);
    let entries = [
        Entry::new(RowStep::Next, Key::plain("modifier_alpha"), Value::Missing),
        Entry::new(
            RowStep::Next,
            Key::from_history(0, 9, "beta"),
            Value::Missing,
        ),
        Entry::new(
            RowStep::Next,
            Key::from_history(1, 31, "_two"),
            Value::Missing,
        ),
    ];
    tables.apply(
        StringTableMessage::Create,
        &create_body("names", &entries, Layout::default()),
    )?;
    assert_eq!(
        keys(&tables, "names"),
        [
            Some("modifier_alpha".to_owned()),
            Some("modifier_beta".to_owned()),
            Some("modifier_beta_two".to_owned()),
        ]
    );
    Ok(())
}

#[test]
fn the_key_history_includes_entries_that_kept_their_key() -> TestResult {
    let mut tables = StringTables::new(crate::support::PROTO_SET);
    tables.apply(
        StringTableMessage::Create,
        &create_body("names", &named_rows(&["alpha_one"]), Layout::default()),
    )?;
    let update = [
        Entry::new(RowStep::Next, Key::Missing, Value::Bytes(vec![1])),
        Entry::new(
            RowStep::Next,
            Key::from_history(0, 6, "two"),
            Value::Missing,
        ),
    ];
    tables.apply(
        StringTableMessage::Update,
        &update_body(0, &update, Layout::default()),
    )?;
    assert_eq!(keys(&tables, "names")[1].as_deref(), Some("alpha_two"));
    Ok(())
}

#[test]
fn history_indexes_count_from_the_oldest_of_the_last_32_keys() -> TestResult {
    let names: Vec<String> = (0..40).map(|number| format!("k{number:02}")).collect();
    let mut entries: Vec<Entry> = names
        .iter()
        .map(|name| Entry::new(RowStep::Next, Key::plain(name), Value::Missing))
        .collect();
    entries.push(Entry::new(
        RowStep::Next,
        Key::from_history(0, 3, "x"),
        Value::Missing,
    ));
    entries.push(Entry::new(
        RowStep::Next,
        Key::from_history(31, 3, "y"),
        Value::Missing,
    ));
    entries.push(Entry::new(
        RowStep::Next,
        Key::from_history(31, 31, "z"),
        Value::Missing,
    ));
    let mut tables = StringTables::new(crate::support::PROTO_SET);
    tables.apply(
        StringTableMessage::Create,
        &create_body("names", &entries, Layout::default()),
    )?;
    let keys = keys(&tables, "names");
    assert_eq!(
        keys[40].as_deref(),
        Some("k08x"),
        "position 0 is the oldest of the last 32 keys"
    );
    assert_eq!(
        keys[41].as_deref(),
        Some("k08y"),
        "position 31 is the newest key"
    );
    assert_eq!(
        keys[42].as_deref(),
        Some("k08yz"),
        "a long prefix takes the whole newest key"
    );
    Ok(())
}

#[test]
fn a_history_index_with_no_key_yet_adds_no_prefix() -> TestResult {
    let mut tables = StringTables::new(crate::support::PROTO_SET);
    let entries = [Entry::new(
        RowStep::Next,
        Key::from_history(5, 4, "plain"),
        Value::Missing,
    )];
    tables.apply(
        StringTableMessage::Create,
        &create_body("names", &entries, Layout::default()),
    )?;
    assert_eq!(keys(&tables, "names"), [Some("plain".to_owned())]);
    Ok(())
}

#[test]
fn an_update_without_a_value_clears_it_and_without_a_key_keeps_the_key() -> TestResult {
    let mut tables = StringTables::new(crate::support::PROTO_SET);
    let create = [Entry::new(
        RowStep::Next,
        Key::plain("0"),
        Value::Bytes(vec![1, 2]),
    )];
    tables.apply(
        StringTableMessage::Create,
        &create_body("userinfo", &create, Layout::default()),
    )?;
    let update = [Entry::new(RowStep::Next, Key::Missing, Value::Missing)];
    tables.apply(
        StringTableMessage::Update,
        &update_body(0, &update, Layout::default()),
    )?;
    assert_eq!(keys(&tables, "userinfo"), [Some("0".to_owned())]);
    assert_eq!(values(&tables, "userinfo"), [None]);
    let change = &tables.changes()[0];
    assert_eq!(
        change.previous.as_ref().ok_or("no previous row")?.value(),
        Some(&[1, 2][..])
    );
    assert_eq!(change.current.value(), None);
    assert!(!change.is_unchanged());
    Ok(())
}

#[test]
fn rewriting_a_row_with_the_same_contents_is_reported_as_unchanged() -> TestResult {
    let mut tables = StringTables::new(crate::support::PROTO_SET);
    let row = [Entry::new(
        RowStep::Next,
        Key::plain("a"),
        Value::Bytes(vec![9]),
    )];
    tables.apply(
        StringTableMessage::Create,
        &create_body("names", &row, Layout::default()),
    )?;
    tables.apply(
        StringTableMessage::Update,
        &update_body(0, &row, Layout::default()),
    )?;
    assert!(tables.changes()[0].is_unchanged());
    Ok(())
}

#[test]
fn fixed_size_values_take_exactly_their_bits() -> TestResult {
    let layout = Layout {
        fixed_size_bits: Some(2),
        ..Layout::default()
    };
    let entries = [
        Entry::new(
            RowStep::Next,
            Key::plain("first"),
            Value::FixedBits {
                value: 0b10,
                size_bits: 2,
            },
        ),
        Entry::new(
            RowStep::Next,
            Key::plain("second"),
            Value::FixedBits {
                value: 0b01,
                size_bits: 2,
            },
        ),
    ];
    let mut tables = StringTables::new(crate::support::PROTO_SET);
    tables.apply(
        StringTableMessage::Create,
        &create_body("precache", &entries, layout),
    )?;
    assert_eq!(
        tables.table(TableId(0)).ok_or("no table 0")?.value_layout(),
        ValueLayout::Fixed { size_bits: 2 }
    );
    assert_eq!(keys(&tables, "precache")[1].as_deref(), Some("second"));
    assert_eq!(values(&tables, "precache"), [Some(vec![2]), Some(vec![1])]);
    Ok(())
}

#[test]
fn compressed_values_and_compressed_table_data_are_decompressed() -> TestResult {
    let layout = Layout {
        may_be_compressed: true,
        ..Layout::default()
    };
    let large: Vec<u8> = (0..200)
        .map(|number| u8::try_from(number % 7).unwrap())
        .collect();
    let entries = [
        Entry::new(
            RowStep::Next,
            Key::plain("1"),
            Value::Compressed(snap::raw::Encoder::new().compress_vec(&large)?),
        ),
        Entry::new(RowStep::Next, Key::plain("2"), Value::Bytes(vec![5, 6])),
    ];
    let entry_data = entry_data(&entries, layout);
    let body = CsvcMsgCreateStringTable {
        name: Some("instancebaseline".to_owned()),
        num_entries: Some(2),
        user_data_fixed_size: Some(false),
        flags: Some(1),
        string_data: Some(snap::raw::Encoder::new().compress_vec(&entry_data)?),
        data_compressed: Some(true),
        using_varint_bitcounts: Some(true),
        ..CsvcMsgCreateStringTable::default()
    }
    .encode_to_vec();
    let mut tables = StringTables::new(crate::support::PROTO_SET);
    tables.apply(StringTableMessage::Create, &body)?;
    assert_eq!(
        values(&tables, "instancebaseline"),
        [Some(large), Some(vec![5, 6])]
    );
    Ok(())
}

#[test]
fn seventeen_bit_value_sizes_are_read_when_ubitvars_are_off() -> TestResult {
    let layout = Layout {
        size_encoding: ValueSizeEncoding::SeventeenBits,
        ..Layout::default()
    };
    let entries = [
        Entry::new(RowStep::Next, Key::plain("a"), Value::Bytes(vec![1, 2, 3])),
        Entry::new(RowStep::Next, Key::plain("b"), Value::Missing),
    ];
    let mut tables = StringTables::new(crate::support::PROTO_SET);
    tables.apply(
        StringTableMessage::Create,
        &create_body("old", &entries, layout),
    )?;
    assert_eq!(values(&tables, "old"), [Some(vec![1, 2, 3]), None]);
    assert_eq!(keys(&tables, "old")[1].as_deref(), Some("b"));
    Ok(())
}

#[test]
fn rows_shared_with_a_consumer_survive_later_writes() -> TestResult {
    let mut tables = StringTables::new(crate::support::PROTO_SET);
    let row = [Entry::new(
        RowStep::Next,
        Key::plain("a"),
        Value::Bytes(vec![1]),
    )];
    tables.apply(
        StringTableMessage::Create,
        &create_body("names", &row, Layout::default()),
    )?;
    let kept = tables.table(TableId(0)).ok_or("no table 0")?.rows()[0].clone();
    let rewrite = [Entry::new(
        RowStep::Next,
        Key::plain("b"),
        Value::Bytes(vec![2]),
    )];
    tables.apply(
        StringTableMessage::Update,
        &update_body(0, &rewrite, Layout::default()),
    )?;
    assert_eq!((kept.key(), kept.value()), (Some("a"), Some(&[1][..])));
    assert_eq!(tables.changes()[0].previous.as_ref(), Some(&kept));
    Ok(())
}

#[test]
fn clearing_removes_every_table_and_ids_start_again() -> TestResult {
    let mut tables = StringTables::new(crate::support::PROTO_SET);
    tables.apply(
        StringTableMessage::Create,
        &create_body("first", &named_rows(&["a"]), Layout::default()),
    )?;
    tables.apply(StringTableMessage::ClearAll, &[])?;
    assert_eq!(tables.len(), 0);
    tables.apply(
        StringTableMessage::Create,
        &create_body("second", &named_rows(&["b"]), Layout::default()),
    )?;
    assert_eq!(
        tables
            .table_by_name("second")
            .ok_or("no table named second")?
            .id(),
        TableId(0)
    );
    assert!(tables.table_by_name("first").is_none());
    Ok(())
}
