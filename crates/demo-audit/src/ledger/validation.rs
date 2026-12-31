use std::ops::Range;

use crate::{
    AuditBuffer, AuditBufferId, AuditDiagnostic, AuditDiagnosticKind, AuditError, AuditRegion,
    AuditSourceLink, AuditStatus, AuditUnqualifiedReason,
};

struct TargetRange {
    buffer: AuditBufferId,
    range_bits: Range<u64>,
    origin: Origin,
}

enum Origin {
    Linked,
    Missing,
}

pub(super) fn resolve_delegations(
    batch_id: u64,
    regions: &mut [AuditRegion],
    links: &[AuditSourceLink],
) -> Result<(), AuditError> {
    let mut sources: Vec<_> = links
        .iter()
        .filter(|link| link.source.buffer.batch_id == batch_id)
        .map(|link| {
            (
                link.source.buffer.buffer,
                link.source.range_bits.start,
                link.source.range_bits.end,
            )
        })
        .collect();
    sources.sort_unstable();
    for region in regions {
        if !matches!(region.status, AuditStatus::Opaque | AuditStatus::Delegated) {
            continue;
        }
        let key = (
            region.buffer,
            region.range_bits.start,
            region.range_bits.end,
        );
        if sources.binary_search(&key).is_ok() {
            region.status = AuditStatus::Delegated;
        } else if region.status == AuditStatus::Delegated {
            return Err(AuditError::MissingDelegation {
                buffer: region.buffer,
                start_bits: region.range_bits.start,
                end_bits: region.range_bits.end,
            });
        }
    }
    Ok(())
}

pub(super) fn check_range(
    buffer: AuditBufferId,
    range: &Range<u64>,
    size_bits: u64,
) -> Result<(), AuditError> {
    if range.start > range.end || range.end > size_bits {
        return Err(AuditError::InvalidRange {
            buffer,
            start_bits: range.start,
            end_bits: range.end,
            size_bits,
        });
    }
    Ok(())
}

pub(super) fn validate_partitions(
    buffers: &[AuditBuffer],
    regions: &[AuditRegion],
) -> Result<(), AuditError> {
    let mut cursor = 0;
    for buffer in buffers {
        let mut position_bits = 0;
        while let Some(region) = regions
            .get(cursor)
            .filter(|region| region.buffer == buffer.key.buffer)
        {
            cursor += 1;
            if region.range_bits.is_empty() {
                continue;
            }
            if region.range_bits.start < position_bits {
                return Err(AuditError::OverlappingRanges {
                    buffer: buffer.key.buffer,
                    position_bits: region.range_bits.start,
                });
            }
            if region.range_bits.start > position_bits {
                return Err(AuditError::MissingRegion {
                    buffer: buffer.key.buffer,
                    start_bits: position_bits,
                    end_bits: region.range_bits.start,
                });
            }
            position_bits = region.range_bits.end;
        }
        if position_bits != buffer.size_bits {
            return Err(AuditError::MissingRegion {
                buffer: buffer.key.buffer,
                start_bits: position_bits,
                end_bits: buffer.size_bits,
            });
        }
    }
    Ok(())
}

pub(super) fn validate_sources(
    buffers: &[AuditBuffer],
    regions: &[AuditRegion],
    links: &[AuditSourceLink],
    diagnostics: &[AuditDiagnostic],
) -> Result<(), AuditError> {
    let mut physical = Vec::new();
    let mut targets = target_ranges(buffers, regions, links, diagnostics)
        .into_iter()
        .peekable();
    for buffer in buffers {
        let buffer_id = buffer.key.buffer;
        let mut linked_end = 0;
        let mut covered_end = 0;
        let mut has_gap = false;
        let mut has_target = false;
        while let Some(target) = targets.next_if(|target| target.buffer == buffer_id) {
            has_target = true;
            let range = target.range_bits;
            if range.is_empty() {
                continue;
            }
            if matches!(target.origin, Origin::Linked) {
                if range.start < linked_end {
                    return Err(AuditError::OverlappingRanges {
                        buffer: buffer_id,
                        position_bits: range.start,
                    });
                }
                linked_end = range.end;
            }
            has_gap |= range.start > covered_end;
            covered_end = covered_end.max(range.end);
        }
        if let Some(source) = buffer.physical_source {
            physical.push(source);
            continue;
        }
        if buffer.size_bits != 0 && !has_target {
            return Err(AuditError::MissingSource { buffer: buffer_id });
        }
        if has_gap || covered_end != buffer.size_bits {
            return Err(AuditError::SourceSizeMismatch { buffer: buffer_id });
        }
    }
    physical.sort_by_key(|source| source.offset_bytes);
    let mut end_bytes = 0;
    for source in physical {
        if source.offset_bytes < end_bytes {
            return Err(AuditError::OverlappingFragments {
                offset_bytes: source.offset_bytes,
            });
        }
        end_bytes = source.offset_bytes + source.size_bytes;
    }
    Ok(())
}

fn target_ranges(
    buffers: &[AuditBuffer],
    regions: &[AuditRegion],
    links: &[AuditSourceLink],
    diagnostics: &[AuditDiagnostic],
) -> Vec<TargetRange> {
    let mut targets: Vec<_> = links
        .iter()
        .map(|link| TargetRange {
            buffer: link.buffer,
            range_bits: link.target_range_bits.clone(),
            origin: Origin::Linked,
        })
        .collect();
    for region in regions {
        if region.status == AuditStatus::Unqualified(AuditUnqualifiedReason::MissingOrigin) {
            targets.push(TargetRange {
                buffer: region.buffer,
                range_bits: region.range_bits.clone(),
                origin: Origin::Missing,
            });
        }
    }
    for diagnostic in diagnostics {
        if diagnostic.kind == AuditDiagnosticKind::SourceUnavailable {
            targets.push(TargetRange {
                buffer: diagnostic.buffer,
                range_bits: 0..buffers[diagnostic.buffer.0].size_bits,
                origin: Origin::Missing,
            });
        }
    }
    targets.sort_unstable_by_key(|target| {
        (
            target.buffer,
            target.range_bits.start,
            target.range_bits.end,
        )
    });
    targets
}
