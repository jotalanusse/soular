mod observation;

use std::sync::Arc;

use soular_bitstream::{BITS_PER_BYTE, BitError, BitLimitKind, BitReader};
use soular_container::{SnappyError, SnappyLimitKind, decompress_snappy};

use soular_ids::RowIndex;

use crate::StringTableLimits;
use crate::error::{EntryProblem, StringTableLimitKind};
use crate::observer::{
    StringTableBitSpan, StringTableBufferId, StringTableHistoryReference, StringTableKeySource,
    StringTableObservation, StringTableObserver, StringTableRowId, StringTableSpanKind,
    StringTableValueSource,
};
use crate::table::{Row, RowChange, StringTable, ValueLayout, ValueSizeEncoding};

use observation::EntryObserver;

const HISTORY_KEY_COUNT: usize = 32;
const HISTORY_INDEX_BITS: usize = 5;
const HISTORY_PREFIX_SIZE_BITS: usize = 5;
const SEVENTEEN_BIT_VALUE_SIZE_BITS: usize = 17;

pub(crate) struct EntryFailure {
    pub(crate) row_index: Option<RowIndex>,
    pub(crate) problem: EntryProblem,
}

impl From<EntryProblem> for EntryFailure {
    fn from(problem: EntryProblem) -> Self {
        Self {
            row_index: None,
            problem,
        }
    }
}

impl From<BitError> for EntryFailure {
    fn from(error: BitError) -> Self {
        EntryProblem::Bits(error).into()
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct EntryBuffers {
    key: Vec<u8>,
    value: Vec<u8>,
    decompressed: Vec<u8>,
}

pub(crate) struct EntryApplication<'apply, Observer> {
    pub(crate) limits: &'apply StringTableLimits,
    pub(crate) buffers: &'apply mut EntryBuffers,
    pub(crate) changes: &'apply mut Vec<RowChange>,
    pub(crate) observer: &'apply mut Observer,
    pub(crate) buffer: StringTableBufferId,
}

struct KeyHistory {
    keys: [Option<Arc<str>>; HISTORY_KEY_COUNT],
    recorded_count: usize,
}

impl KeyHistory {
    fn new() -> Self {
        Self {
            keys: std::array::from_fn(|_| None),
            recorded_count: 0,
        }
    }

    fn push(&mut self, key: Option<Arc<str>>) {
        self.keys[self.recorded_count % HISTORY_KEY_COUNT] = key;
        self.recorded_count += 1;
    }

    fn get(&self, history_index: usize) -> Option<&str> {
        if history_index >= self.recorded_count.min(HISTORY_KEY_COUNT) {
            return None;
        }
        let ring_index = if self.recorded_count > HISTORY_KEY_COUNT {
            (self.recorded_count - HISTORY_KEY_COUNT + history_index) % HISTORY_KEY_COUNT
        } else {
            history_index
        };
        self.keys[ring_index].as_deref()
    }

    fn source_entry_index(&self, history_index: usize) -> Option<usize> {
        (history_index < self.recorded_count.min(HISTORY_KEY_COUNT))
            .then(|| self.recorded_count.saturating_sub(HISTORY_KEY_COUNT) + history_index)
    }
}

pub(crate) fn apply_entries<Observer: StringTableObserver>(
    table: &mut StringTable,
    entry_data: &[u8],
    entry_count: u32,
    application: EntryApplication<'_, Observer>,
) -> Result<(), EntryFailure> {
    let EntryApplication {
        limits,
        buffers,
        changes,
        observer,
        buffer,
    } = application;
    let mut reader = BitReader::new(entry_data);
    let mut history = KeyHistory::new();
    let mut next_position = 0;
    for entry_index in 0..entry_count {
        let start_bits = reader.position_bits();
        let position = if reader.read_bit()? {
            next_position
        } else {
            next_position + reader.read_uvarint32()? as usize + 1
        };
        next_position = position + 1;
        let row_index = checked_row_index(position, table.rows.len(), limits)?;
        let row_failure = |problem| EntryFailure {
            row_index: Some(row_index),
            problem,
        };
        let row = StringTableRowId {
            table_id: table.table_id,
            row_index,
            entry_index: entry_index as usize,
        };
        let mut trace = EntryObserver {
            observer,
            row,
            buffer,
        };
        if Observer::IS_ENABLED {
            trace
                .observer
                .observe(StringTableObservation::BeginRow { row });
        }
        trace.span(
            start_bits..reader.position_bits(),
            StringTableSpanKind::RowIndex,
        );
        let result = (|| {
            let existing = table.rows.get(position);
            let key = read_key(
                &mut reader,
                &history,
                existing,
                limits,
                &mut buffers.key,
                &mut trace,
            )?;
            let key = key.or_else(|| existing.and_then(|row| row.key.clone()));
            history.push(key.clone());
            let value = read_value(&mut reader, table.value_layout, limits, buffers, &mut trace)?;
            changes.push(write_row(table, position, row_index, key, value));
            if Observer::IS_ENABLED
                && let Some(change) = changes.last()
            {
                trace
                    .observer
                    .observe(StringTableObservation::WrittenRow { row, change });
            }
            Ok(())
        })();
        if Observer::IS_ENABLED {
            trace.observer.observe(match &result {
                Ok(()) => StringTableObservation::CommitRow { row },
                Err(problem) => StringTableObservation::RollbackRow { row, problem },
            });
        }
        result.map_err(row_failure)?;
    }
    if Observer::IS_ENABLED && reader.remaining_bits() != 0 {
        observer.observe(StringTableObservation::Span {
            span: StringTableBitSpan {
                buffer,
                start_bits: reader.position_bits(),
                end_bits: entry_data.len() * BITS_PER_BYTE,
            },
            row: None,
            kind: StringTableSpanKind::Residual,
        });
    }
    Ok(())
}

pub(crate) fn decompress<'decompressed>(
    compressed: &[u8],
    max_size_bytes: usize,
    kind: StringTableLimitKind,
    decompressed: &'decompressed mut Vec<u8>,
) -> Result<&'decompressed [u8], EntryProblem> {
    decompress_snappy(compressed, max_size_bytes, decompressed).map_err(|error| match error {
        SnappyError::LimitExceeded {
            kind: SnappyLimitKind::DecompressedSize,
            value,
            limit,
        } => EntryProblem::LimitExceeded { kind, value, limit },
        SnappyError::Decompression(source) => EntryProblem::Decompression { source },
    })
}

pub(crate) fn fixed_value_size_bytes(size_bits: u32) -> usize {
    (size_bits as usize).div_ceil(BITS_PER_BYTE)
}

fn checked_row_index(
    position: usize,
    row_count: usize,
    limits: &StringTableLimits,
) -> Result<RowIndex, EntryFailure> {
    if position > row_count {
        return Err(EntryProblem::RowIndexPastEnd {
            row_index: position,
            row_count,
        }
        .into());
    }
    let row_index =
        RowIndex::from_position(position).ok_or_else(|| EntryProblem::LimitExceeded {
            kind: StringTableLimitKind::RowsPerTable,
            value: position + 1,
            limit: RowIndex::COUNT,
        })?;
    if position >= limits.max_rows_per_table {
        return Err(EntryFailure {
            row_index: Some(row_index),
            problem: EntryProblem::LimitExceeded {
                kind: StringTableLimitKind::RowsPerTable,
                value: position + 1,
                limit: limits.max_rows_per_table,
            },
        });
    }
    Ok(row_index)
}

fn write_row(
    table: &mut StringTable,
    position: usize,
    row_index: RowIndex,
    key: Option<Arc<str>>,
    value: Option<Arc<[u8]>>,
) -> RowChange {
    let row = Row { key, value };
    let previous = if let Some(existing) = table.rows.get_mut(position) {
        Some(std::mem::replace(existing, row.clone()))
    } else {
        table.rows.push(row.clone());
        None
    };
    RowChange {
        table_id: table.table_id,
        row_index,
        previous,
        current: row,
    }
}

fn read_key<Observer: StringTableObserver>(
    reader: &mut BitReader<'_>,
    history: &KeyHistory,
    existing: Option<&Row>,
    limits: &StringTableLimits,
    key_bytes: &mut Vec<u8>,
    trace: &mut EntryObserver<'_, Observer>,
) -> Result<Option<Arc<str>>, EntryProblem> {
    let header_start_bits = reader.position_bits();
    if !reader.read_bit()? {
        trace.span(
            header_start_bits..reader.position_bits(),
            StringTableSpanKind::KeyHeader,
        );
        let key = existing.and_then(Row::key);
        trace.key(
            if key.is_some() {
                StringTableKeySource::Inherited
            } else {
                StringTableKeySource::Missing
            },
            key,
        );
        return Ok(None);
    }
    key_bytes.clear();
    let mut history_reference = None;
    if reader.read_bit()? {
        let history_index = reader.read_bits_u32(HISTORY_INDEX_BITS)? as usize;
        let prefix_size_bytes = reader.read_bits_u32(HISTORY_PREFIX_SIZE_BITS)? as usize;
        if let Some(earlier_key) = history.get(history_index) {
            let earlier_key = earlier_key.as_bytes();
            key_bytes.extend_from_slice(&earlier_key[..prefix_size_bytes.min(earlier_key.len())]);
        }
        if Observer::IS_ENABLED {
            history_reference = Some(StringTableHistoryReference {
                history_index,
                source_entry_index: history.source_entry_index(history_index),
                requested_prefix_size_bytes: prefix_size_bytes,
                used_prefix_size_bytes: key_bytes.len(),
            });
        }
    }
    trace.span(
        header_start_bits..reader.position_bits(),
        StringTableSpanKind::KeyHeader,
    );
    let suffix_start_bits = reader.position_bits();
    read_key_bytes(limits.max_key_size_bytes, reader, key_bytes)?;
    trace.span(
        suffix_start_bits..reader.position_bits(),
        StringTableSpanKind::KeySuffix,
    );
    let source = StringTableKeySource::Written {
        history: history_reference,
    };
    if let Some(existing_key) = existing.and_then(|row| row.key.as_ref())
        && existing_key.as_bytes() == key_bytes.as_slice()
    {
        trace.key(source, Some(existing_key));
        return Ok(Some(Arc::clone(existing_key)));
    }
    let text = std::str::from_utf8(key_bytes).map_err(|_| EntryProblem::InvalidKeyText)?;
    trace.key(source, Some(text));
    Ok(Some(Arc::from(text)))
}

fn read_key_bytes(
    max_key_size_bytes: usize,
    reader: &mut BitReader<'_>,
    key_bytes: &mut Vec<u8>,
) -> Result<(), EntryProblem> {
    reader
        .append_string(max_key_size_bytes, key_bytes)
        .map_err(|error| match error {
            BitError::LimitExceeded {
                kind: BitLimitKind::StringSize,
                ..
            } => EntryProblem::LimitExceeded {
                kind: StringTableLimitKind::KeySize,
                value: max_key_size_bytes + 1,
                limit: max_key_size_bytes,
            },
            BitError::LimitExceeded {
                kind: BitLimitKind::ReadWidth,
                ..
            }
            | BitError::ReadPastEnd { .. }
            | BitError::SeekPastEnd { .. }
            | BitError::WidthOutOfRange { .. }
            | BitError::InvalidVarint { .. } => EntryProblem::Bits(error),
        })
}

fn read_value<Observer: StringTableObserver>(
    reader: &mut BitReader<'_>,
    value_layout: ValueLayout,
    limits: &StringTableLimits,
    buffers: &mut EntryBuffers,
    trace: &mut EntryObserver<'_, Observer>,
) -> Result<Option<Arc<[u8]>>, EntryProblem> {
    let header_start_bits = reader.position_bits();
    if !reader.read_bit()? {
        trace.span(
            header_start_bits..reader.position_bits(),
            StringTableSpanKind::ValueHeader,
        );
        trace.value(StringTableValueSource::Cleared, None);
        return Ok(None);
    }
    match value_layout {
        ValueLayout::Fixed { size_bits } => {
            trace.span(
                header_start_bits..reader.position_bits(),
                StringTableSpanKind::ValueHeader,
            );
            let data_start_bits = reader.position_bits();
            let bytes = read_fixed_value(reader, size_bits, &mut buffers.value)?;
            let span = trace.bit_span(data_start_bits..reader.position_bits());
            trace.span(
                data_start_bits..reader.position_bits(),
                StringTableSpanKind::ValueData,
            );
            trace.value(
                StringTableValueSource::Written {
                    span,
                    decoded_buffer: None,
                },
                Some(bytes),
            );
            Ok(Some(bytes.into()))
        }
        ValueLayout::Variable {
            size_encoding,
            may_be_compressed,
        } => {
            let is_compressed = may_be_compressed && reader.read_bit()?;
            let size_bytes = match size_encoding {
                ValueSizeEncoding::Ubitvar => reader.read_ubitvar()? as usize,
                ValueSizeEncoding::SeventeenBits => {
                    reader.read_bits_u32(SEVENTEEN_BIT_VALUE_SIZE_BITS)? as usize
                }
            };
            check_value_size(size_bytes, limits)?;
            trace.span(
                header_start_bits..reader.position_bits(),
                StringTableSpanKind::ValueHeader,
            );
            let data_start_bits = reader.position_bits();
            let bytes = reader.read_bytes(size_bytes, &mut buffers.value)?;
            let span = trace.bit_span(data_start_bits..reader.position_bits());
            trace.span(
                data_start_bits..reader.position_bits(),
                StringTableSpanKind::ValueData,
            );
            if !is_compressed {
                trace.value(
                    StringTableValueSource::Written {
                        span,
                        decoded_buffer: None,
                    },
                    Some(bytes),
                );
                return Ok(Some(bytes.into()));
            }
            let decompressed = decompress(
                bytes,
                limits.max_value_size_bytes,
                StringTableLimitKind::ValueSize,
                &mut buffers.decompressed,
            )?;
            let decoded_buffer = trace.decompressed(bytes, decompressed, span);
            trace.value(
                StringTableValueSource::Written {
                    span,
                    decoded_buffer: Some(decoded_buffer),
                },
                Some(decompressed),
            );
            Ok(Some(decompressed.into()))
        }
    }
}

fn read_fixed_value<'value_bytes>(
    reader: &mut BitReader<'_>,
    size_bits: u32,
    value_bytes: &'value_bytes mut Vec<u8>,
) -> Result<&'value_bytes [u8], EntryProblem> {
    let mut remaining_bits = size_bits as usize;
    value_bytes.clear();
    while remaining_bits > 0 {
        let chunk_bits = remaining_bits.min(BITS_PER_BYTE);
        let [low_byte, ..] = reader.read_bits(chunk_bits)?.to_le_bytes();
        value_bytes.push(low_byte);
        remaining_bits -= chunk_bits;
    }
    Ok(value_bytes)
}

fn check_value_size(size_bytes: usize, limits: &StringTableLimits) -> Result<(), EntryProblem> {
    if size_bytes > limits.max_value_size_bytes {
        return Err(EntryProblem::LimitExceeded {
            kind: StringTableLimitKind::ValueSize,
            value: size_bytes,
            limit: limits.max_value_size_bytes,
        });
    }
    Ok(())
}
