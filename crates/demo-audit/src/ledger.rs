#[cfg(test)]
mod tests;
mod validation;

use std::ops::Range;

use soular_bitstream::BITS_PER_BYTE;

use crate::{
    AuditBuffer, AuditBufferId, AuditBufferKey, AuditBufferKind, AuditDiagnostic, AuditError,
    AuditLimitKind, AuditLimits, AuditPhysicalSource, AuditReference, AuditRegion, AuditRegionKind,
    AuditSourceLink, AuditSourceRange, AuditStatus, AuditTransform, AuditUnqualifiedReason,
};
use validation::{check_range, resolve_delegations, validate_partitions, validate_sources};

/// Stores ranges and source identities without retaining payload bytes or decoded values.
#[derive(Debug)]
pub struct AuditLedger {
    batch_id: u64,
    limits: AuditLimits,
    buffers: Vec<AuditBuffer>,
    regions: Vec<AuditRegion>,
    source_links: Vec<AuditSourceLink>,
    references: Vec<AuditReference>,
    diagnostics: Vec<AuditDiagnostic>,
    next_revision: u64,
    journal: Vec<u64>,
}

impl AuditLedger {
    pub fn new(batch_id: u64, limits: AuditLimits) -> Self {
        Self {
            batch_id,
            limits,
            buffers: Vec::new(),
            regions: Vec::new(),
            source_links: Vec::new(),
            references: Vec::new(),
            diagnostics: Vec::new(),
            next_revision: 1,
            journal: Vec::new(),
        }
    }

    pub fn buffers(&self) -> &[AuditBuffer] {
        &self.buffers
    }
    pub fn regions(&self) -> &[AuditRegion] {
        &self.regions
    }

    pub fn limits(&self) -> AuditLimits {
        self.limits
    }

    pub(crate) fn source_range(
        &self,
        buffer: AuditBufferId,
        range_bits: Range<u64>,
    ) -> Result<AuditSourceRange, AuditError> {
        let buffer = self.buffer(buffer)?;
        check_range(buffer.key.buffer, &range_bits, buffer.size_bits)?;
        Ok(AuditSourceRange {
            buffer: buffer.key,
            buffer_size_bits: buffer.size_bits,
            range_bits,
        })
    }

    pub(crate) fn checkpoint(&self) -> AuditCheckpoint {
        AuditCheckpoint {
            batch_id: self.batch_id,
            journal_len: self.journal.len(),
            tail_revision: self.journal.last().copied(),
            buffers: self.buffers.len(),
            regions: self.regions.len(),
            sources: self.source_links.len(),
            references: self.references.len(),
            diagnostics: self.diagnostics.len(),
        }
    }

    pub fn add_buffer(
        &mut self,
        kind: AuditBufferKind,
        size_bits: u64,
        physical_source: Option<AuditPhysicalSource>,
    ) -> Result<AuditBufferId, AuditError> {
        check_count(
            AuditLimitKind::Buffers,
            self.buffers.len(),
            self.limits.max_buffers,
        )?;
        let id = AuditBufferId(self.buffers.len());
        if let Some(source) = physical_source
            && (source.size_bytes.checked_mul(BITS_PER_BYTE as u64) != Some(size_bits)
                || source.offset_bytes.checked_add(source.size_bytes).is_none())
        {
            return Err(AuditError::SourceSizeMismatch { buffer: id });
        }
        let revision = self.record_revision()?;
        self.buffers.push(AuditBuffer {
            key: AuditBufferKey {
                batch_id: self.batch_id,
                buffer: id,
                revision,
            },
            kind,
            size_bits,
            physical_source,
        });
        Ok(id)
    }

    pub fn add_region(&mut self, region: AuditRegion) -> Result<(), AuditError> {
        check_count(
            AuditLimitKind::Regions,
            self.regions.len(),
            self.limits.max_regions,
        )?;
        check_range(
            region.buffer,
            &region.range_bits,
            self.buffer(region.buffer)?.size_bits,
        )?;
        self.record_revision()?;
        self.regions.push(region);
        Ok(())
    }

    pub(crate) fn add_source_link(&mut self, link: AuditSourceLink) -> Result<(), AuditError> {
        check_count(
            AuditLimitKind::SourceLinks,
            self.source_links.len(),
            self.limits.max_source_links,
        )?;
        let child = self.buffer(link.buffer)?;
        check_range(link.buffer, &link.target_range_bits, child.size_bits)?;
        self.validate_source(&link.source)?;
        if link.source.buffer.batch_id == self.batch_id
            && link.source.buffer.buffer >= child.key.buffer
        {
            return Err(AuditError::SourceCycle {
                buffer: child.key.buffer,
            });
        }
        if matches!(
            link.transform,
            AuditTransform::Direct
                | AuditTransform::BitCopy
                | AuditTransform::PriorState
                | AuditTransform::Dictionary
        ) && link.target_range_bits.end - link.target_range_bits.start
            != link.source.range_bits.end - link.source.range_bits.start
        {
            return Err(AuditError::SourceSizeMismatch {
                buffer: child.key.buffer,
            });
        }
        if link.transform == AuditTransform::BitPacking {
            let input_bits = link.source.range_bits.end - link.source.range_bits.start;
            let output_bits = link.target_range_bits.end - link.target_range_bits.start;
            if input_bits
                .div_ceil(BITS_PER_BYTE as u64)
                .checked_mul(BITS_PER_BYTE as u64)
                != Some(output_bits)
            {
                return Err(AuditError::SourceSizeMismatch {
                    buffer: child.key.buffer,
                });
            }
        }
        self.record_revision()?;
        self.source_links.push(link);
        Ok(())
    }

    pub(crate) fn add_reference(&mut self, reference: AuditReference) -> Result<(), AuditError> {
        check_count(
            AuditLimitKind::References,
            self.references.len(),
            self.limits.max_references,
        )?;
        self.buffer(reference.consumer)?;
        if let Some(source) = &reference.source {
            self.validate_source(source)?;
        }
        self.record_revision()?;
        self.references.push(reference);
        Ok(())
    }

    pub(crate) fn add_diagnostic(&mut self, diagnostic: AuditDiagnostic) -> Result<(), AuditError> {
        check_count(
            AuditLimitKind::Diagnostics,
            self.diagnostics.len(),
            self.limits.max_diagnostics,
        )?;
        self.buffer(diagnostic.buffer)?;
        self.record_revision()?;
        self.diagnostics.push(diagnostic);
        Ok(())
    }

    pub(crate) fn rollback(&mut self, checkpoint: AuditCheckpoint) -> Result<(), AuditError> {
        if checkpoint.batch_id != self.batch_id
            || checkpoint.journal_len > self.journal.len()
            || checkpoint.tail_revision
                != checkpoint
                    .journal_len
                    .checked_sub(1)
                    .and_then(|index| self.journal.get(index))
                    .copied()
            || checkpoint.buffers > self.buffers.len()
            || checkpoint.regions > self.regions.len()
            || checkpoint.sources > self.source_links.len()
            || checkpoint.references > self.references.len()
            || checkpoint.diagnostics > self.diagnostics.len()
        {
            return Err(AuditError::InvalidCheckpoint);
        }
        self.journal.truncate(checkpoint.journal_len);
        self.buffers.truncate(checkpoint.buffers);
        self.regions.truncate(checkpoint.regions);
        self.source_links.truncate(checkpoint.sources);
        self.references.truncate(checkpoint.references);
        self.diagnostics.truncate(checkpoint.diagnostics);
        Ok(())
    }

    pub(crate) fn classify_uncovered(&mut self, buffer: AuditBufferId) -> Result<(), AuditError> {
        let size_bits = self.buffer(buffer)?.size_bits;
        let mut ranges: Vec<_> = self
            .regions
            .iter()
            .filter(|region| region.buffer == buffer && !region.range_bits.is_empty())
            .map(|region| region.range_bits.clone())
            .collect();
        ranges.sort_by_key(|range| (range.start, range.end));
        let mut position_bits = 0;
        for range in ranges {
            if range.start < position_bits {
                return Err(AuditError::OverlappingRanges {
                    buffer,
                    position_bits: range.start,
                });
            }
            if range.start > position_bits {
                self.add_region(AuditRegion {
                    buffer,
                    range_bits: position_bits..range.start,
                    kind: AuditRegionKind::Residual,
                    status: AuditStatus::Unqualified(AuditUnqualifiedReason::DecoderError),
                })?;
            }
            position_bits = range.end;
        }
        if position_bits < size_bits {
            self.add_region(AuditRegion {
                buffer,
                range_bits: position_bits..size_bits,
                kind: AuditRegionKind::Residual,
                status: AuditStatus::Unqualified(AuditUnqualifiedReason::DecoderError),
            })?;
        }
        Ok(())
    }

    pub fn finish(mut self) -> Result<AuditBatch, AuditError> {
        resolve_delegations(self.batch_id, &mut self.regions, &self.source_links)?;
        self.regions.sort_by_key(|region| {
            (
                region.buffer,
                region.range_bits.start,
                region.range_bits.end,
            )
        });
        validate_partitions(&self.buffers, &self.regions)?;
        validate_sources(
            &self.buffers,
            &self.regions,
            &self.source_links,
            &self.diagnostics,
        )?;
        Ok(AuditBatch {
            batch_id: self.batch_id,
            buffers: self.buffers,
            regions: self.regions,
            source_links: self.source_links,
            references: self.references,
            diagnostics: self.diagnostics,
        })
    }

    fn buffer(&self, buffer: AuditBufferId) -> Result<&AuditBuffer, AuditError> {
        self.buffers
            .get(buffer.0)
            .ok_or(AuditError::UnknownBuffer { buffer })
    }
    fn record_revision(&mut self) -> Result<u64, AuditError> {
        let revision = self.next_revision;
        self.next_revision = self
            .next_revision
            .checked_add(1)
            .ok_or(AuditError::CounterOverflow)?;
        self.journal.push(revision);
        Ok(revision)
    }

    fn validate_source(&self, source: &AuditSourceRange) -> Result<(), AuditError> {
        check_range(
            source.buffer.buffer,
            &source.range_bits,
            source.buffer_size_bits,
        )?;
        if source.buffer.batch_id > self.batch_id {
            return Err(AuditError::FutureSourceBatch {
                source_batch_id: source.buffer.batch_id,
                batch_id: self.batch_id,
            });
        }
        if source.buffer.batch_id == self.batch_id {
            let actual = self.buffer(source.buffer.buffer)?;
            if actual.key != source.buffer {
                return Err(AuditError::SourceIdentityMismatch {
                    buffer: source.buffer.buffer,
                });
            }
            if actual.size_bits != source.buffer_size_bits {
                return Err(AuditError::SourceSizeMismatch {
                    buffer: source.buffer.buffer,
                });
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub struct AuditBatch {
    batch_id: u64,
    buffers: Vec<AuditBuffer>,
    regions: Vec<AuditRegion>,
    source_links: Vec<AuditSourceLink>,
    references: Vec<AuditReference>,
    diagnostics: Vec<AuditDiagnostic>,
}

impl AuditBatch {
    pub fn batch_id(&self) -> u64 {
        self.batch_id
    }
    pub fn buffers(&self) -> &[AuditBuffer] {
        &self.buffers
    }
    pub fn regions(&self) -> &[AuditRegion] {
        &self.regions
    }
    pub fn source_links(&self) -> &[AuditSourceLink] {
        &self.source_links
    }
    pub fn references(&self) -> &[AuditReference] {
        &self.references
    }

    pub fn diagnostics(&self) -> &[AuditDiagnostic] {
        &self.diagnostics
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct AuditCheckpoint {
    batch_id: u64,
    journal_len: usize,
    tail_revision: Option<u64>,
    buffers: usize,
    regions: usize,
    sources: usize,
    references: usize,
    diagnostics: usize,
}

fn check_count(kind: AuditLimitKind, current: usize, limit: usize) -> Result<(), AuditError> {
    if current >= limit {
        return Err(AuditError::LimitExceeded {
            kind,
            value: current.saturating_add(1),
            limit,
        });
    }
    Ok(())
}
