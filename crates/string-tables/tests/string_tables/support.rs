use prost::Message;
use soular_bitstream::BITS_PER_BYTE;
use soular_protos::{CsvcMsgUpdateStringTable, v6711::CsvcMsgCreateStringTable};
use soular_string_tables::ValueSizeEncoding;
use soular_test_support::BitWriter;

pub(crate) const PROTO_SET: soular_protos::ProtoSet = soular_protos::ProtoSet::V6711;

const HISTORY_INDEX_BITS: usize = 5;
const HISTORY_PREFIX_SIZE_BITS: usize = 5;
const SEVENTEEN_BIT_VALUE_SIZE_BITS: usize = 17;
const KEY_TERMINATOR: u64 = 0;

#[derive(Debug, Clone, Copy)]
pub(crate) enum RowStep {
    Next,
    JumpBy(u32),
}

#[derive(Debug, Clone)]
pub(crate) enum Key {
    Missing,
    Plain(Vec<u8>),
    FromHistory {
        history_index: u64,
        prefix_size_bytes: u64,
        suffix: Vec<u8>,
    },
}

impl Key {
    pub(crate) fn plain(text: &str) -> Self {
        Self::Plain(text.as_bytes().to_vec())
    }

    pub(crate) fn from_history(history_index: u64, prefix_size_bytes: u64, suffix: &str) -> Self {
        Self::FromHistory {
            history_index,
            prefix_size_bytes,
            suffix: suffix.as_bytes().to_vec(),
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) enum Value {
    Missing,
    Bytes(Vec<u8>),
    Compressed(Vec<u8>),
    FixedBits { value: u64, size_bits: usize },
}

#[derive(Debug, Clone)]
pub(crate) struct Entry {
    pub(crate) row_step: RowStep,
    pub(crate) key: Key,
    pub(crate) value: Value,
}

impl Entry {
    pub(crate) fn new(row_step: RowStep, key: Key, value: Value) -> Self {
        Self {
            row_step,
            key,
            value,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Layout {
    pub(crate) fixed_size_bits: Option<i32>,
    pub(crate) may_be_compressed: bool,
    pub(crate) size_encoding: ValueSizeEncoding,
}

impl Default for Layout {
    fn default() -> Self {
        Self {
            fixed_size_bits: None,
            may_be_compressed: false,
            size_encoding: ValueSizeEncoding::Ubitvar,
        }
    }
}

pub(crate) struct RawCreate<'table_name> {
    pub(crate) table_name: &'table_name str,
    pub(crate) entry_count: i32,
    pub(crate) flags: i32,
    pub(crate) fixed_size_bits: Option<i32>,
    pub(crate) size_encoding: ValueSizeEncoding,
    pub(crate) is_data_compressed: bool,
    pub(crate) entry_data: Vec<u8>,
}

pub(crate) fn entry_data(entries: &[Entry], layout: Layout) -> Vec<u8> {
    let mut writer = BitWriter::new();
    for entry in entries {
        match entry.row_step {
            RowStep::Next => {
                writer.write_bit(true);
            }
            RowStep::JumpBy(delta) => {
                writer.write_bit(false);
                writer.write_uvarint(u64::from(delta));
            }
        }
        match &entry.key {
            Key::Missing => {
                writer.write_bit(false);
            }
            Key::Plain(bytes) => {
                writer.write_bit(true);
                writer.write_bit(false);
                writer.write_bytes(bytes);
                writer.write_bits(KEY_TERMINATOR, BITS_PER_BYTE);
            }
            Key::FromHistory {
                history_index,
                prefix_size_bytes,
                suffix,
            } => {
                writer.write_bit(true);
                writer.write_bit(true);
                writer.write_bits(*history_index, HISTORY_INDEX_BITS);
                writer.write_bits(*prefix_size_bytes, HISTORY_PREFIX_SIZE_BITS);
                writer.write_bytes(suffix);
                writer.write_bits(KEY_TERMINATOR, BITS_PER_BYTE);
            }
        }
        match &entry.value {
            Value::Missing => {
                writer.write_bit(false);
            }
            Value::FixedBits { value, size_bits } => {
                writer.write_bit(true);
                writer.write_bits(*value, *size_bits);
            }
            Value::Bytes(bytes) => {
                writer.write_bit(true);
                if layout.may_be_compressed {
                    writer.write_bit(false);
                }
                write_value_size(&mut writer, bytes.len(), layout.size_encoding);
                writer.write_bytes(bytes);
            }
            Value::Compressed(compressed) => {
                writer.write_bit(true);
                writer.write_bit(true);
                write_value_size(&mut writer, compressed.len(), layout.size_encoding);
                writer.write_bytes(compressed);
            }
        }
    }
    writer.into_bytes()
}

pub(crate) fn raw_create_body(create: RawCreate<'_>) -> Vec<u8> {
    CsvcMsgCreateStringTable {
        name: Some(create.table_name.to_owned()),
        num_entries: Some(create.entry_count),
        user_data_fixed_size: Some(create.fixed_size_bits.is_some()),
        user_data_size_bits: create.fixed_size_bits,
        flags: Some(create.flags),
        string_data: Some(create.entry_data),
        data_compressed: Some(create.is_data_compressed),
        using_varint_bitcounts: Some(create.size_encoding == ValueSizeEncoding::Ubitvar),
        ..CsvcMsgCreateStringTable::default()
    }
    .encode_to_vec()
}

pub(crate) fn create_body(table_name: &str, entries: &[Entry], layout: Layout) -> Vec<u8> {
    raw_create_body(RawCreate {
        table_name,
        entry_count: i32::try_from(entries.len()).unwrap_or(i32::MAX),
        flags: i32::from(layout.may_be_compressed),
        fixed_size_bits: layout.fixed_size_bits,
        size_encoding: layout.size_encoding,
        is_data_compressed: false,
        entry_data: entry_data(entries, layout),
    })
}

pub(crate) fn update_body(table_id: i32, entries: &[Entry], layout: Layout) -> Vec<u8> {
    CsvcMsgUpdateStringTable {
        table_id: Some(table_id),
        num_changed_entries: Some(i32::try_from(entries.len()).unwrap_or(i32::MAX)),
        string_data: Some(entry_data(entries, layout)),
    }
    .encode_to_vec()
}

pub(crate) fn named_rows(keys: &[&str]) -> Vec<Entry> {
    keys.iter()
        .map(|key| Entry::new(RowStep::Next, Key::plain(key), Value::Missing))
        .collect()
}

fn write_value_size(writer: &mut BitWriter, size_bytes: usize, size_encoding: ValueSizeEncoding) {
    let size_bytes = u32::try_from(size_bytes).unwrap_or(u32::MAX);
    match size_encoding {
        ValueSizeEncoding::Ubitvar => writer.write_ubitvar(size_bytes),
        ValueSizeEncoding::SeventeenBits => {
            writer.write_bits(u64::from(size_bytes), SEVENTEEN_BIT_VALUE_SIZE_BITS)
        }
    };
}
