use std::collections::BTreeMap;
use std::ops::Range;

use soular_bitstream::BITS_PER_BYTE;
use soular_ids::{RowIndex, TableId};
use soular_string_tables::{
    Row, RowChange, StringTableBitSpan, StringTableBufferId, StringTableKeySource,
    StringTableObservation, StringTableObserver, StringTableOperation, StringTableRowId,
    StringTableSourceProblem, StringTableSpanKind, StringTableValueSource,
};

#[derive(Default)]
pub(super) struct Recording {
    pub(super) operation: Option<StringTableOperation>,
    pub(super) buffers: BTreeMap<StringTableBufferId, Vec<u8>>,
    pub(super) body_ranges: BTreeMap<StringTableBufferId, Option<Range<usize>>>,
    pub(super) transforms: Vec<(StringTableBufferId, StringTableBitSpan, Vec<u8>)>,
    pub(super) spans: Vec<Span>,
    pub(super) keys: Vec<(StringTableRowId, StringTableKeySource, Option<String>)>,
    pub(super) values: Vec<(StringTableRowId, StringTableValueSource, Option<Vec<u8>>)>,
    pub(super) written_rows: Vec<(StringTableRowId, RowChange)>,
    pub(super) commits: Vec<StringTableRowId>,
    pub(super) rollbacks: Vec<(StringTableRowId, usize, usize)>,
    pub(super) restored_tables: Vec<(TableId, usize, usize)>,
    pub(super) restored_rows: Vec<(TableId, usize, RowIndex, Row)>,
    pub(super) unavailable: Vec<StringTableSourceProblem>,
    pub(super) result: Option<bool>,
    checkpoint: Option<Checkpoint>,
}

impl Recording {
    pub(super) fn ranges(&self, buffer: StringTableBufferId) -> Vec<Range<usize>> {
        let mut ranges = self
            .spans
            .iter()
            .filter(|(span, _, _)| span.buffer == buffer)
            .map(|(span, _, _)| span.start_bits..span.end_bits)
            .collect::<Vec<_>>();
        ranges.sort_by_key(|range| (range.start, range.end));
        ranges
    }

    pub(super) fn assert_partitions(&self, body: &[u8]) {
        assert_eq!(self.unavailable, []);
        for (buffer, bytes) in &self.buffers {
            if let Some(Some(range)) = self.body_ranges.get(buffer) {
                assert_eq!(&body[range.clone()], bytes);
            }
            let mut position_bits = 0;
            for range in self.ranges(*buffer) {
                assert_eq!(range.start, position_bits, "{buffer:?}: {range:?}");
                assert!(range.start <= range.end);
                position_bits = range.end;
            }
            assert_eq!(position_bits, bytes.len() * BITS_PER_BYTE, "{buffer:?}");
        }
    }
}

impl StringTableObserver for Recording {
    fn observe(&mut self, observation: StringTableObservation<'_>) {
        match observation {
            StringTableObservation::Begin { operation } => self.operation = Some(operation),
            StringTableObservation::Table { .. } => {}
            StringTableObservation::Buffer {
                buffer,
                bytes,
                body_range_bytes,
            } => {
                assert!(self.buffers.insert(buffer, bytes.to_vec()).is_none());
                self.body_ranges.insert(buffer, body_range_bytes);
            }
            StringTableObservation::Decompressed {
                buffer,
                bytes,
                encoded,
                source,
            } => {
                assert!(self.buffers.insert(buffer, bytes.to_vec()).is_none());
                self.transforms.push((buffer, source, encoded.to_vec()));
            }
            StringTableObservation::SourceUnavailable { problem } => self.unavailable.push(problem),
            StringTableObservation::Span { span, row, kind } => self.spans.push((span, row, kind)),
            StringTableObservation::BeginRow { row } => {
                assert!(
                    self.checkpoint
                        .replace(Checkpoint {
                            row,
                            span_count: self.spans.len(),
                            key_count: self.keys.len(),
                            value_count: self.values.len(),
                            written_row_count: self.written_rows.len(),
                        })
                        .is_none()
                );
            }
            StringTableObservation::Key { row, source, key } => {
                self.keys.push((row, source, key.map(str::to_owned)));
            }
            StringTableObservation::Value { row, source, value } => {
                self.values.push((row, source, value.map(<[u8]>::to_vec)));
            }
            StringTableObservation::WrittenRow { row, change } => {
                self.written_rows.push((row, change.clone()));
            }
            StringTableObservation::CommitRow { row } => {
                assert_eq!(
                    self.checkpoint.take().map(|checkpoint| checkpoint.row),
                    Some(row)
                );
                self.commits.push(row);
            }
            StringTableObservation::RollbackRow { row, .. } => {
                let Some(checkpoint) = self.checkpoint.take() else {
                    panic!("rollback has no active row");
                };
                assert_eq!(checkpoint.row, row);
                self.rollbacks.push((
                    row,
                    self.spans.len() - checkpoint.span_count,
                    self.keys.len() - checkpoint.key_count,
                ));
                self.spans.truncate(checkpoint.span_count);
                self.keys.truncate(checkpoint.key_count);
                self.values.truncate(checkpoint.value_count);
                self.written_rows.truncate(checkpoint.written_row_count);
            }
            StringTableObservation::RestoredTable {
                table_id,
                snapshot_table_index,
                row_count,
            } => self
                .restored_tables
                .push((table_id, snapshot_table_index, row_count)),
            StringTableObservation::RestoredRow {
                table_id,
                snapshot_table_index,
                row_index,
                row,
            } => self
                .restored_rows
                .push((table_id, snapshot_table_index, row_index, row.clone())),
            StringTableObservation::End { result } => {
                assert!(self.checkpoint.is_none());
                self.result = Some(result.is_ok());
            }
        }
    }
}

type Span = (
    StringTableBitSpan,
    Option<StringTableRowId>,
    StringTableSpanKind,
);

struct Checkpoint {
    row: StringTableRowId,
    span_count: usize,
    key_count: usize,
    value_count: usize,
    written_row_count: usize,
}
