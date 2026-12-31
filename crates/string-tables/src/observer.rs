use std::fmt;
use std::ops::Range;

use soular_ids::{RowIndex, TableId};
use soular_protobuf::{WireFields, WireValue};
use soular_protos::MessageLayout;

use crate::{EntryProblem, Row, RowChange, StringTableError, StringTableMessage, ValueLayout};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum StringTableBufferId {
    Encoded,
    Entries,
    Value(RowIndex),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StringTableBitSpan {
    pub buffer: StringTableBufferId,
    pub start_bits: usize,
    pub end_bits: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct StringTableRowId {
    pub table_id: TableId,
    pub row_index: RowIndex,
    pub entry_index: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StringTableOperation {
    Message(StringTableMessage),
    Restore,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StringTableSpanKind {
    RowIndex,
    KeyHeader,
    KeySuffix,
    ValueHeader,
    ValueData,
    Compressed,
    DecodedValue,
    Residual,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StringTableHistoryReference {
    pub history_index: usize,
    pub source_entry_index: Option<usize>,
    pub requested_prefix_size_bytes: usize,
    pub used_prefix_size_bytes: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StringTableKeySource {
    Written {
        history: Option<StringTableHistoryReference>,
    },
    Inherited,
    Missing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StringTableValueSource {
    Written {
        span: StringTableBitSpan,
        decoded_buffer: Option<StringTableBufferId>,
    },
    Cleared,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StringTableSourceProblem {
    MissingFieldLayout,
    InvalidWire,
    BytesMismatch,
}

pub enum StringTableObservation<'value> {
    Begin {
        operation: StringTableOperation,
    },
    Table {
        table_id: TableId,
        name: &'value str,
        value_layout: ValueLayout,
    },
    Buffer {
        buffer: StringTableBufferId,
        bytes: &'value [u8],
        body_range_bytes: Option<Range<usize>>,
    },
    Decompressed {
        buffer: StringTableBufferId,
        bytes: &'value [u8],
        encoded: &'value [u8],
        source: StringTableBitSpan,
    },
    SourceUnavailable {
        problem: StringTableSourceProblem,
    },
    Span {
        span: StringTableBitSpan,
        row: Option<StringTableRowId>,
        kind: StringTableSpanKind,
    },
    BeginRow {
        row: StringTableRowId,
    },
    Key {
        row: StringTableRowId,
        source: StringTableKeySource,
        key: Option<&'value str>,
    },
    Value {
        row: StringTableRowId,
        source: StringTableValueSource,
        value: Option<&'value [u8]>,
    },
    WrittenRow {
        row: StringTableRowId,
        change: &'value RowChange,
    },
    CommitRow {
        row: StringTableRowId,
    },
    RollbackRow {
        row: StringTableRowId,
        problem: &'value EntryProblem,
    },
    RestoredTable {
        table_id: TableId,
        snapshot_table_index: usize,
        row_count: usize,
    },
    RestoredRow {
        table_id: TableId,
        snapshot_table_index: usize,
        row_index: RowIndex,
        row: &'value Row,
    },
    End {
        result: Result<(), &'value StringTableError>,
    },
}

impl fmt::Debug for StringTableObservation<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let kind = match self {
            Self::Begin { .. } => "Begin",
            Self::Table { .. } => "Table",
            Self::Buffer { .. } => "Buffer",
            Self::Decompressed { .. } => "Decompressed",
            Self::SourceUnavailable { .. } => "SourceUnavailable",
            Self::Span { .. } => "Span",
            Self::BeginRow { .. } => "BeginRow",
            Self::Key { .. } => "Key",
            Self::Value { .. } => "Value",
            Self::WrittenRow { .. } => "WrittenRow",
            Self::CommitRow { .. } => "CommitRow",
            Self::RollbackRow { .. } => "RollbackRow",
            Self::RestoredTable { .. } => "RestoredTable",
            Self::RestoredRow { .. } => "RestoredRow",
            Self::End { .. } => "End",
        };
        formatter.write_str(kind)
    }
}

/// IDs are scoped to one call. Row events are provisional until `CommitRow`,
/// and persistent origins are committed only after a successful `End`.
pub trait StringTableObserver {
    const IS_ENABLED: bool = true;

    fn observe(&mut self, observation: StringTableObservation<'_>);
}

pub(crate) struct Unobserved;

impl StringTableObserver for Unobserved {
    const IS_ENABLED: bool = false;

    fn observe(&mut self, _observation: StringTableObservation<'_>) {}
}

pub(crate) fn encoded_buffer<Observer: StringTableObserver>(
    observer: &mut Observer,
    layout: &MessageLayout,
    body: &[u8],
    encoded: &[u8],
) {
    if !Observer::IS_ENABLED {
        return;
    }
    let range = source_range(layout, body, encoded);
    let body_range_bytes = match range {
        Ok(range) => range,
        Err(problem) => {
            observer.observe(StringTableObservation::SourceUnavailable { problem });
            None
        }
    };
    observer.observe(StringTableObservation::Buffer {
        buffer: StringTableBufferId::Encoded,
        bytes: encoded,
        body_range_bytes,
    });
}

fn source_range(
    layout: &MessageLayout,
    body: &[u8],
    encoded: &[u8],
) -> Result<Option<Range<usize>>, StringTableSourceProblem> {
    let number = layout
        .fields
        .iter()
        .find(|field| field.name == "string_data")
        .ok_or(StringTableSourceProblem::MissingFieldLayout)?
        .number;
    let mut selected = None;
    for wire in WireFields::new(body) {
        let wire = wire.map_err(|_| StringTableSourceProblem::InvalidWire)?;
        if wire.number == number
            && let WireValue::LengthDelimited(range) = wire.value
        {
            selected = Some(range);
        }
    }
    if selected
        .as_ref()
        .is_some_and(|range| &body[range.clone()] != encoded)
        || (selected.is_none() && !encoded.is_empty())
    {
        return Err(StringTableSourceProblem::BytesMismatch);
    }
    Ok(selected)
}
