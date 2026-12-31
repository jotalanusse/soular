use std::fmt;

use soular_bitstream::BitError;
use soular_container::DecompressionError;
use soular_protos::DecodeError;

use soular_ids::{RowIndex, TableId};

use crate::StringTableMessage;

#[derive(Debug, thiserror::Error)]
pub enum StringTableError {
    #[error("an earlier message failed and may have left the tables partly changed")]
    AfterError,
    #[error("table {table_name} of the snapshot does not exist")]
    UnknownSnapshotTable { table_name: String },
    #[error("cannot decode {message}")]
    Decode {
        message: StringTableMessage,
        source: DecodeError,
    },
    #[error("the update names table id {table_id}, which does not exist")]
    UnknownTable { table_id: TableId },
    #[error("the update names the negative table id {raw_table_id}")]
    TableIdOutOfRange { raw_table_id: i32 },
    #[error("table {table_name} is created twice")]
    DuplicateTable { table_name: String },
    #[error("{kind} is {value}, over the limit of {limit}")]
    LimitExceeded {
        kind: StringTableLimitKind,
        value: usize,
        limit: usize,
    },
    #[error("cannot read {location}")]
    Entry {
        location: EntryLocation,
        /// The error that caused it.
        source: EntryProblem,
    },
    #[error("the value at {location} is not a valid {type_name}")]
    DecodeValue {
        location: EntryLocation,
        type_name: &'static str,
        source: DecodeError,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntryLocation {
    pub table_name: String,
    pub row_index: Option<RowIndex>,
}

impl fmt::Display for EntryLocation {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.row_index {
            Some(row_index) => write!(formatter, "table {}, row {row_index}", self.table_name),
            None => write!(formatter, "table {}", self.table_name),
        }
    }
}

#[derive(Debug, Clone, thiserror::Error)]
pub enum EntryProblem {
    #[error(transparent)]
    Bits(#[from] BitError),
    #[error("row index {row_index} is past the end of the table's {row_count} rows")]
    RowIndexPastEnd { row_index: usize, row_count: usize },
    #[error("the key is not valid UTF-8")]
    InvalidKeyText,
    #[error("{kind} is {value}, over the limit of {limit}")]
    LimitExceeded {
        kind: StringTableLimitKind,
        value: usize,
        limit: usize,
    },
    #[error("cannot decompress the Snappy data")]
    Decompression { source: DecompressionError },
    #[error("the entry count {entry_count} is negative")]
    InvalidEntryCount { entry_count: i32 },
    #[error("the fixed value size of {size_bits} bits is negative")]
    InvalidFixedValueSize { size_bits: i32 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StringTableLimitKind {
    Tables,
    RowsPerTable,
    KeySize,
    ValueSize,
    TableDataSize,
}

impl fmt::Display for StringTableLimitKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Tables => "the table count",
            Self::RowsPerTable => "the row count of one table",
            Self::KeySize => "the key size in bytes",
            Self::ValueSize => "the value size in bytes",
            Self::TableDataSize => "the table data size in bytes",
        })
    }
}
