use proptest::collection::vec;
use proptest::prelude::*;
use prost::Message;
use soular_protos::CsvcMsgUpdateStringTable;
use soular_string_tables::{
    StringTableLimits, StringTableMessage, StringTables, ValueSizeEncoding,
};

use crate::support::{Layout, RawCreate, create_body, named_rows, raw_create_body};

const LIMITS: StringTableLimits = StringTableLimits {
    max_tables: 4,
    max_rows_per_table: 512,
    max_key_size_bytes: 64,
    max_value_size_bytes: 1024,
    max_table_data_size_bytes: 4096,
};

fn check_limits(tables: &StringTables) -> Result<(), TestCaseError> {
    prop_assert!(tables.len() <= LIMITS.max_tables);
    for table in tables {
        prop_assert!(table.rows().len() <= LIMITS.max_rows_per_table);
        for row in table.rows() {
            prop_assert!(row.key().map_or(0, str::len) <= LIMITS.max_key_size_bytes);
            prop_assert!(row.value().map_or(0, <[u8]>::len) <= LIMITS.max_value_size_bytes);
        }
    }
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(1024))]

    #[test]
    fn random_entry_data_never_panics_and_respects_limits(
        entry_data in vec(any::<u8>(), 0..256),
        entry_count in -2..600_i32,
        flags in 0..4_i32,
        fixed_size_bits in proptest::option::of(-1..40_i32),
        is_data_compressed in any::<bool>(),
    ) {
        let mut tables = StringTables::with_limits(crate::support::PROTO_SET, LIMITS);
        let size_encoding = if flags & 2 == 0 {
            ValueSizeEncoding::Ubitvar
        } else {
            ValueSizeEncoding::SeventeenBits
        };
        let body = raw_create_body(RawCreate {
            table_name: "random",
            entry_count,
            flags,
            fixed_size_bits,
            size_encoding,
            is_data_compressed,
            entry_data,
        });
        let applied = tables.apply(StringTableMessage::Create, &body);
        if applied.is_ok() {
            prop_assert_eq!(tables.len(), 1);
        }
        check_limits(&tables)?;
    }

    #[test]
    fn random_updates_of_an_existing_table_never_panic(
        updates in vec((vec(any::<u8>(), 0..128), 0..300_i32, -1..3_i32), 1..8),
    ) {
        let mut tables = StringTables::with_limits(crate::support::PROTO_SET, LIMITS);
        let rows = named_rows(&["a", "b", "c", "d"]);
        let layout = Layout { may_be_compressed: true, ..Layout::default() };
        tables
            .apply(StringTableMessage::Create, &create_body("names", &rows, layout))
            .map_err(|error| TestCaseError::fail(error.to_string()))?;
        for (entry_data, entry_count, table_id) in updates {
            let body = CsvcMsgUpdateStringTable {
                table_id: Some(table_id),
                num_changed_entries: Some(entry_count),
                string_data: Some(entry_data),
            }
            .encode_to_vec();
            if tables.apply(StringTableMessage::Update, &body).is_ok() {
                prop_assert!(tables.changes().len() <= usize::try_from(entry_count).unwrap_or(0));
            }
            check_limits(&tables)?;
        }
    }

    #[test]
    fn random_message_bodies_never_panic(body in vec(any::<u8>(), 0..128)) {
        for message in [StringTableMessage::Create, StringTableMessage::Update, StringTableMessage::ClearAll] {
            let mut tables = StringTables::with_limits(crate::support::PROTO_SET, LIMITS);
            if message != StringTableMessage::Create {
                tables
                    .apply(
                        StringTableMessage::Create,
                        &create_body("names", &named_rows(&["a"]), Layout::default()),
                    )
                    .map_err(|error| TestCaseError::fail(error.to_string()))?;
            }
            let _ = tables.apply(message, &body);
            check_limits(&tables)?;
            let _ = tables.players();
            let _ = tables.active_modifiers();
            let _ = tables.modifier_changes(tables.changes());
        }
    }
}
