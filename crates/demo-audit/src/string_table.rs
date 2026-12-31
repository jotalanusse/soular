#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use soular_demo::ids::{RowIndex, TableId};
use soular_demo::tables::{
    StringTableBitSpan, StringTableBufferId, StringTableKeySource, StringTableMessage,
    StringTableObservation, StringTableObserver, StringTableOperation, StringTableRowId,
    StringTableSnapshot, StringTableSpanKind, StringTableValueSource, StringTables,
};

use super::wire::{ByteField, bits, derived_buffer, to_u64};
use super::{
    AuditBufferId, AuditBufferKind, AuditCheckpoint, AuditDiagnostic, AuditDiagnosticKind,
    AuditError, AuditLedger, AuditLimitKind, AuditReference, AuditReferenceKind, AuditRegion,
    AuditRegionKind, AuditSourceLink, AuditSourceRange, AuditStatus, AuditTransform,
    AuditUnqualifiedReason, InvalidObservationKind,
};

const KEY_TERMINATOR_SIZE_BITS: u64 = 8;

#[derive(Clone, Default)]
pub(super) struct RowOrigins {
    pub key: Option<AuditSourceRange>,
    pub value: Option<AuditSourceRange>,
}

#[derive(Clone, Default)]
pub(super) struct TableOrigins {
    pub rows: BTreeMap<(TableId, RowIndex), RowOrigins>,
}

#[derive(Default)]
pub(super) struct SnapshotSources {
    pub rows: BTreeMap<(usize, RowIndex), RowOrigins>,
}

pub(super) struct StringTableAudit<'audit> {
    pub ledger: &'audit mut AuditLedger,
    pub root: AuditBufferId,
    pub bytes_fields: &'audit [ByteField],
    pub origins: &'audit mut TableOrigins,
}

impl StringTableAudit<'_> {
    pub(super) fn apply(
        self,
        tables: &mut StringTables,
        message: StringTableMessage,
        body: &[u8],
    ) -> Result<bool, AuditError> {
        let mut adapter = Adapter::new(self, None);
        let result = tables.apply_with_observer(message, body, &mut adapter);
        adapter.finish(result.as_ref().copied())
    }

    pub(super) fn restore(
        self,
        tables: &mut StringTables,
        snapshot: &StringTableSnapshot,
        sources: &SnapshotSources,
    ) -> Result<bool, AuditError> {
        let mut adapter = Adapter::new(self, Some(sources));
        let result = tables.restore_with_observer(snapshot, &mut adapter);
        adapter.finish(result.as_ref().copied())
    }
}

struct PendingRow {
    row: StringTableRowId,
    checkpoint: AuditCheckpoint,
    origins: RowOrigins,
    key_suffix: Option<AuditSourceRange>,
}

struct Adapter<'audit, 'snapshot> {
    audit: StringTableAudit<'audit>,
    snapshot: Option<&'snapshot SnapshotSources>,
    buffers: BTreeMap<StringTableBufferId, AuditBufferId>,
    pending_buffer: Option<(usize, Option<Range<usize>>)>,
    table_id: Option<TableId>,
    active: Option<PendingRow>,
    staged: BTreeMap<(TableId, RowIndex), RowOrigins>,
    replaced_tables: BTreeSet<TableId>,
    entry_keys: BTreeMap<usize, Option<AuditSourceRange>>,
    operation: Option<StringTableOperation>,
    error: Option<AuditError>,
}

impl<'audit, 'snapshot> Adapter<'audit, 'snapshot> {
    fn new(audit: StringTableAudit<'audit>, snapshot: Option<&'snapshot SnapshotSources>) -> Self {
        Self {
            audit,
            snapshot,
            buffers: BTreeMap::new(),
            pending_buffer: None,
            table_id: None,
            active: None,
            staged: BTreeMap::new(),
            replaced_tables: BTreeSet::new(),
            entry_keys: BTreeMap::new(),
            operation: None,
            error: None,
        }
    }

    fn finish(
        self,
        result: Result<(), &soular_demo::tables::StringTableError>,
    ) -> Result<bool, AuditError> {
        if let Some(error) = self.error {
            return Err(error);
        }
        let was_applied = result.is_ok();
        if was_applied {
            let is_cleared =
                self.operation == Some(StringTableOperation::Message(StringTableMessage::ClearAll));
            let retained_rows = self
                .audit
                .origins
                .rows
                .keys()
                .filter(|row| {
                    !is_cleared
                        && !self.replaced_tables.contains(&row.0)
                        && !self.staged.contains_key(row)
                })
                .count();
            let row_count = retained_rows
                .checked_add(self.staged.len())
                .ok_or(AuditError::CounterOverflow)?;
            if row_count > self.audit.ledger.limits().max_row_origins {
                return Err(AuditError::LimitExceeded {
                    kind: AuditLimitKind::RowOrigins,
                    value: row_count,
                    limit: self.audit.ledger.limits().max_row_origins,
                });
            }
            if is_cleared {
                self.audit.origins.rows.clear();
            }
            self.audit
                .origins
                .rows
                .retain(|(table_id, _), _| !self.replaced_tables.contains(table_id));
            for (row, origin) in self.staged {
                self.audit.origins.rows.insert(row, origin);
            }
        } else {
            self.audit.ledger.add_diagnostic(AuditDiagnostic {
                buffer: self.audit.root,
                kind: AuditDiagnosticKind::StringTableRejected,
            })?;
            for &buffer in self.buffers.values() {
                self.audit.ledger.classify_uncovered(buffer)?;
            }
        }
        Ok(was_applied)
    }

    fn apply(&mut self, observation: StringTableObservation<'_>) -> Result<(), AuditError> {
        match observation {
            StringTableObservation::Begin { operation } => self.operation = Some(operation),
            StringTableObservation::Table { table_id, .. } => {
                self.table_id = Some(table_id);
                self.encoded_buffer()?;
            }
            StringTableObservation::Buffer {
                buffer: StringTableBufferId::Encoded,
                bytes,
                body_range_bytes,
            } => {
                self.pending_buffer = Some((bytes.len(), body_range_bytes));
            }
            StringTableObservation::Decompressed {
                buffer,
                bytes,
                source,
                ..
            } => self.decompressed(buffer, bytes.len(), source)?,
            StringTableObservation::SourceUnavailable { .. } => {
                self.audit.ledger.add_diagnostic(AuditDiagnostic {
                    buffer: self.audit.root,
                    kind: AuditDiagnosticKind::SourceUnavailable,
                })?;
            }
            StringTableObservation::Span { span, row, kind } => self.span(span, row, kind)?,
            StringTableObservation::BeginRow { row } => {
                self.active = Some(PendingRow {
                    row,
                    checkpoint: self.audit.ledger.checkpoint(),
                    origins: RowOrigins::default(),
                    key_suffix: None,
                });
            }
            StringTableObservation::Key { row, source, key } => {
                self.key(row, source, key.map(str::len))?;
            }
            StringTableObservation::Value { row, source, value } => {
                self.value(row, source, value.map(<[u8]>::len))?;
            }
            StringTableObservation::CommitRow { row } => self.commit(row)?,
            StringTableObservation::RollbackRow { row, .. } => {
                if let Some(pending) = self.active.take() {
                    self.audit.ledger.rollback(pending.checkpoint)?;
                }
                self.buffers
                    .remove(&StringTableBufferId::Value(row.row_index));
            }
            StringTableObservation::RestoredTable { table_id, .. } => {
                self.replaced_tables.insert(table_id);
            }
            StringTableObservation::RestoredRow {
                table_id,
                snapshot_table_index,
                row_index,
                row,
            } => {
                let source = self
                    .snapshot
                    .and_then(|snapshot| snapshot.rows.get(&(snapshot_table_index, row_index)))
                    .cloned()
                    .unwrap_or_default();
                let key = self.restored_value(
                    table_id,
                    row_index,
                    row.key().map(str::len),
                    source.key,
                    AuditBufferKind::StringTableKey {
                        table_id,
                        row_index,
                    },
                )?;
                let value = self.restored_value(
                    table_id,
                    row_index,
                    row.value().map(<[u8]>::len),
                    source.value,
                    AuditBufferKind::StringTableValue {
                        table_id,
                        row_index,
                    },
                )?;
                self.staged
                    .insert((table_id, row_index), RowOrigins { key, value });
            }
            StringTableObservation::Buffer { .. }
            | StringTableObservation::WrittenRow { .. }
            | StringTableObservation::End { .. } => {}
        }
        Ok(())
    }

    fn encoded_buffer(&mut self) -> Result<(), AuditError> {
        let Some((size_bytes, body_range)) = self.pending_buffer.take() else {
            return Ok(());
        };
        let table_id = self
            .table_id
            .ok_or_else(|| self.invalid(InvalidObservationKind::TableBufferBeforeTableId))?;
        let source = body_range.and_then(|range| {
            self.audit
                .bytes_fields
                .iter()
                .find(|field| field.root_range_bytes == range)
                .map(|field| field.source.clone())
        });
        let buffer = self.input_buffer(
            AuditBufferKind::StringTableEntries { table_id },
            size_bytes,
            source,
            AuditTransform::Direct,
        )?;
        self.buffers.insert(StringTableBufferId::Encoded, buffer);
        Ok(())
    }

    fn decompressed(
        &mut self,
        local: StringTableBufferId,
        size_bytes: usize,
        span: StringTableBitSpan,
    ) -> Result<(), AuditError> {
        let table_id = self
            .table_id
            .ok_or_else(|| self.invalid(InvalidObservationKind::TableBufferBeforeTableId))?;
        let kind = match local {
            StringTableBufferId::Encoded | StringTableBufferId::Entries => {
                AuditBufferKind::StringTableEntries { table_id }
            }
            StringTableBufferId::Value(row_index) => AuditBufferKind::StringTableValue {
                table_id,
                row_index,
            },
        };
        let source = self.source(span)?;
        let buffer = self.input_buffer(kind, size_bytes, Some(source), AuditTransform::Snappy)?;
        self.buffers.insert(local, buffer);
        Ok(())
    }

    fn input_buffer(
        &mut self,
        kind: AuditBufferKind,
        size_bytes: usize,
        source: Option<AuditSourceRange>,
        transform: AuditTransform,
    ) -> Result<AuditBufferId, AuditError> {
        if let Some(source) = source {
            return derived_buffer(
                self.audit.ledger,
                kind,
                bits(size_bytes)?,
                source,
                transform,
            );
        }
        let buffer = self
            .audit
            .ledger
            .add_buffer(kind, bits(size_bytes)?, None)?;
        if size_bytes != 0 {
            self.audit.ledger.add_diagnostic(AuditDiagnostic {
                buffer,
                kind: AuditDiagnosticKind::SourceUnavailable,
            })?;
        }
        Ok(buffer)
    }

    fn mapped(&self, local: StringTableBufferId) -> Result<AuditBufferId, AuditError> {
        self.buffers
            .get(&local)
            .copied()
            .ok_or_else(|| self.invalid(InvalidObservationKind::UnannouncedTableBuffer))
    }

    fn invalid(&self, kind: InvalidObservationKind) -> AuditError {
        AuditError::InvalidObservation {
            buffer: self.audit.root,
            kind,
        }
    }

    fn source(&self, span: StringTableBitSpan) -> Result<AuditSourceRange, AuditError> {
        self.audit.ledger.source_range(
            self.mapped(span.buffer)?,
            to_u64(span.start_bits)?..to_u64(span.end_bits)?,
        )
    }

    fn span(
        &mut self,
        span: StringTableBitSpan,
        row: Option<StringTableRowId>,
        kind: StringTableSpanKind,
    ) -> Result<(), AuditError> {
        let source = self.source(span)?;
        let region_kind = match (kind, row) {
            (
                StringTableSpanKind::RowIndex
                | StringTableSpanKind::KeyHeader
                | StringTableSpanKind::ValueHeader,
                Some(row),
            ) => AuditRegionKind::StringTableHeader {
                table_id: row.table_id,
                row_index: row.row_index,
            },
            (StringTableSpanKind::KeySuffix, Some(row)) => AuditRegionKind::StringTableKey {
                table_id: row.table_id,
                row_index: row.row_index,
            },
            (StringTableSpanKind::ValueData | StringTableSpanKind::DecodedValue, Some(row)) => {
                AuditRegionKind::StringTableValue {
                    table_id: row.table_id,
                    row_index: row.row_index,
                }
            }
            (StringTableSpanKind::Residual, _) => AuditRegionKind::Residual,
            (StringTableSpanKind::Compressed, _)
            | (
                StringTableSpanKind::RowIndex
                | StringTableSpanKind::KeyHeader
                | StringTableSpanKind::KeySuffix
                | StringTableSpanKind::ValueHeader
                | StringTableSpanKind::ValueData
                | StringTableSpanKind::DecodedValue,
                None,
            ) => AuditRegionKind::Payload,
        };
        let status = match kind {
            StringTableSpanKind::Residual => {
                AuditStatus::Unqualified(AuditUnqualifiedReason::Residual)
            }
            StringTableSpanKind::ValueData
            | StringTableSpanKind::DecodedValue
            | StringTableSpanKind::Compressed => AuditStatus::Opaque,
            StringTableSpanKind::RowIndex
            | StringTableSpanKind::KeyHeader
            | StringTableSpanKind::KeySuffix
            | StringTableSpanKind::ValueHeader => AuditStatus::Interpreted,
        };
        self.audit.ledger.add_region(AuditRegion {
            buffer: source.buffer.buffer,
            range_bits: source.range_bits.clone(),
            kind: region_kind,
            status,
        })?;
        if kind == StringTableSpanKind::KeySuffix
            && let Some(pending) = &mut self.active
        {
            pending.key_suffix = Some(source);
        }
        Ok(())
    }

    fn key(
        &mut self,
        row: StringTableRowId,
        source: StringTableKeySource,
        size_bytes: Option<usize>,
    ) -> Result<(), AuditError> {
        let Some(size_bytes) = size_bytes else {
            return Ok(());
        };
        let origin = match source {
            StringTableKeySource::Missing => None,
            StringTableKeySource::Inherited => {
                let source = self
                    .audit
                    .origins
                    .rows
                    .get(&(row.table_id, row.row_index))
                    .and_then(|origin| origin.key.clone());
                self.audit.ledger.add_reference(AuditReference {
                    consumer: self.audit.root,
                    kind: AuditReferenceKind::StringTableKey {
                        table_id: row.table_id,
                        row_index: row.row_index,
                    },
                    source: source.clone(),
                })?;
                source
            }
            StringTableKeySource::Written { history } => {
                let buffer = self.audit.ledger.add_buffer(
                    AuditBufferKind::StringTableKey {
                        table_id: row.table_id,
                        row_index: row.row_index,
                    },
                    bits(size_bytes)?,
                    None,
                )?;
                let prefix_bytes = history.map_or(0, |history| history.used_prefix_size_bytes);
                if let Some(history) = history {
                    self.key_history(row, buffer, history)?;
                }
                let suffix = self
                    .active
                    .as_ref()
                    .and_then(|pending| pending.key_suffix.clone())
                    .ok_or(AuditError::InvalidObservation {
                        buffer,
                        kind: InvalidObservationKind::KeyWithoutSuffix,
                    })?;
                let suffix_end = suffix
                    .range_bits
                    .end
                    .checked_sub(KEY_TERMINATOR_SIZE_BITS)
                    .ok_or(AuditError::SourceSizeMismatch { buffer })?;
                self.audit.ledger.add_source_link(AuditSourceLink {
                    buffer,
                    target_range_bits: bits(prefix_bytes)?..bits(size_bytes)?,
                    source: AuditSourceRange {
                        range_bits: suffix.range_bits.start..suffix_end,
                        ..suffix
                    },
                    transform: AuditTransform::Dictionary,
                })?;
                self.audit.ledger.add_region(AuditRegion {
                    buffer,
                    range_bits: 0..bits(size_bytes)?,
                    kind: AuditRegionKind::Payload,
                    status: AuditStatus::Interpreted,
                })?;
                Some(
                    self.audit
                        .ledger
                        .source_range(buffer, 0..bits(size_bytes)?)?,
                )
            }
        };
        if let Some(pending) = &mut self.active {
            pending.origins.key = origin;
        }
        Ok(())
    }

    fn key_history(
        &mut self,
        row: StringTableRowId,
        buffer: AuditBufferId,
        history: soular_demo::tables::StringTableHistoryReference,
    ) -> Result<(), AuditError> {
        let source = history
            .source_entry_index
            .and_then(|entry| self.entry_keys.get(&entry))
            .cloned()
            .flatten();
        self.audit.ledger.add_reference(AuditReference {
            consumer: buffer,
            kind: AuditReferenceKind::DictionaryKey {
                table_id: row.table_id,
                row_index: row.row_index,
                source_entry_index: history.source_entry_index,
                requested_prefix_size_bytes: history.requested_prefix_size_bytes,
                used_prefix_size_bytes: history.used_prefix_size_bytes,
            },
            source: source.clone(),
        })?;
        if history.used_prefix_size_bytes != 0 {
            if let Some(source) = source {
                let end = source
                    .range_bits
                    .start
                    .checked_add(bits(history.used_prefix_size_bytes)?)
                    .ok_or(AuditError::CounterOverflow)?;
                self.audit.ledger.add_source_link(AuditSourceLink {
                    buffer,
                    target_range_bits: 0..bits(history.used_prefix_size_bytes)?,
                    source: AuditSourceRange {
                        range_bits: source.range_bits.start..end,
                        ..source
                    },
                    transform: AuditTransform::Dictionary,
                })?;
            } else {
                self.audit.ledger.add_diagnostic(AuditDiagnostic {
                    buffer,
                    kind: AuditDiagnosticKind::SourceUnavailable,
                })?;
            }
        }
        Ok(())
    }

    fn value(
        &mut self,
        row: StringTableRowId,
        source: StringTableValueSource,
        size_bytes: Option<usize>,
    ) -> Result<(), AuditError> {
        let origin = match (source, size_bytes) {
            (StringTableValueSource::Cleared, _) | (_, None) => None,
            (
                StringTableValueSource::Written {
                    span,
                    decoded_buffer,
                },
                Some(size_bytes),
            ) => {
                let buffer = if let Some(local) = decoded_buffer {
                    self.mapped(local)?
                } else {
                    let source = self.source(span)?;
                    let transform =
                        if source.range_bits.end - source.range_bits.start == bits(size_bytes)? {
                            AuditTransform::BitCopy
                        } else {
                            AuditTransform::BitPacking
                        };
                    let buffer = self.input_buffer(
                        AuditBufferKind::StringTableValue {
                            table_id: row.table_id,
                            row_index: row.row_index,
                        },
                        size_bytes,
                        Some(source),
                        transform,
                    )?;
                    self.audit.ledger.add_region(AuditRegion {
                        buffer,
                        range_bits: 0..bits(size_bytes)?,
                        kind: AuditRegionKind::Payload,
                        status: AuditStatus::Opaque,
                    })?;
                    buffer
                };
                Some(
                    self.audit
                        .ledger
                        .source_range(buffer, 0..bits(size_bytes)?)?,
                )
            }
        };
        if let Some(pending) = &mut self.active {
            pending.origins.value = origin;
        }
        Ok(())
    }

    fn commit(&mut self, row: StringTableRowId) -> Result<(), AuditError> {
        let pending = self
            .active
            .take()
            .ok_or_else(|| self.invalid(InvalidObservationKind::CommitWithoutRow))?;
        if pending.row != row {
            return Err(self.invalid(InvalidObservationKind::CommitForOtherRow));
        }
        self.entry_keys
            .insert(row.entry_index, pending.origins.key.clone());
        self.staged
            .insert((row.table_id, row.row_index), pending.origins);
        Ok(())
    }

    fn restored_value(
        &mut self,
        table_id: TableId,
        row_index: RowIndex,
        size_bytes: Option<usize>,
        source: Option<AuditSourceRange>,
        kind: AuditBufferKind,
    ) -> Result<Option<AuditSourceRange>, AuditError> {
        let Some(size_bytes) = size_bytes else {
            return Ok(None);
        };
        let buffer = self.input_buffer(kind, size_bytes, source, AuditTransform::Direct)?;
        self.audit.ledger.add_region(AuditRegion {
            buffer,
            range_bits: 0..bits(size_bytes)?,
            kind: if matches!(kind, AuditBufferKind::StringTableKey { .. }) {
                AuditRegionKind::StringTableKey {
                    table_id,
                    row_index,
                }
            } else {
                AuditRegionKind::StringTableValue {
                    table_id,
                    row_index,
                }
            },
            status: if matches!(kind, AuditBufferKind::StringTableKey { .. }) {
                AuditStatus::Interpreted
            } else {
                AuditStatus::Opaque
            },
        })?;
        Ok(Some(
            self.audit
                .ledger
                .source_range(buffer, 0..bits(size_bytes)?)?,
        ))
    }
}

impl StringTableObserver for Adapter<'_, '_> {
    fn observe(&mut self, observation: StringTableObservation<'_>) {
        if self.error.is_some() {
            return;
        }
        self.error = self.apply(observation).err();
    }
}
