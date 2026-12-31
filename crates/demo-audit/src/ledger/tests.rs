use std::collections::BTreeMap;

use soular_demo::ids::{RowIndex, TableId};
use soular_test_support::TestResult;

use super::*;
use crate::{AuditDiagnosticKind, AuditReferenceKind};

impl AuditBatch {
    pub(crate) fn physical_size_bits(&self) -> Result<u64, AuditError> {
        self.buffers
            .iter()
            .filter(|buffer| buffer.physical_source.is_some())
            .try_fold(0_u64, |total, buffer| {
                total
                    .checked_add(buffer.size_bits)
                    .ok_or(AuditError::CounterOverflow)
            })
    }

    pub(crate) fn logical_region_bits_by_status(
        &self,
    ) -> Result<BTreeMap<AuditStatus, u64>, AuditError> {
        let mut counts = BTreeMap::new();
        for region in &self.regions {
            let classified_bits = counts.entry(region.status).or_insert(0_u64);
            *classified_bits = classified_bits
                .checked_add(region.range_bits.end - region.range_bits.start)
                .ok_or(AuditError::CounterOverflow)?;
        }
        Ok(counts)
    }
}

fn physical(ledger: &mut AuditLedger, size_bytes: u64) -> Result<AuditBufferId, AuditError> {
    ledger.add_buffer(
        AuditBufferKind::FileFragment,
        size_bytes * BITS_PER_BYTE as u64,
        Some(AuditPhysicalSource {
            offset_bytes: 16,
            size_bytes,
        }),
    )
}

fn region(buffer: AuditBufferId, range_bits: Range<u64>, status: AuditStatus) -> AuditRegion {
    AuditRegion {
        buffer,
        range_bits,
        kind: AuditRegionKind::Payload,
        status,
    }
}

fn link_range(
    ledger: &mut AuditLedger,
    source: AuditBufferId,
    target: AuditBufferId,
    range_bits: Range<u64>,
) -> Result<(), AuditError> {
    ledger.add_source_link(AuditSourceLink {
        buffer: target,
        source: ledger.source_range(source, range_bits.clone())?,
        target_range_bits: range_bits,
        transform: AuditTransform::Direct,
    })
}

#[test]
fn complete_partitions_keep_physical_and_logical_counts_separate() -> TestResult {
    let mut ledger = AuditLedger::new(16, AuditLimits::default());
    let source = physical(&mut ledger, 2)?;
    ledger.add_region(region(source, 0..8, AuditStatus::Interpreted))?;
    ledger.add_region(region(source, 8..16, AuditStatus::Delegated))?;
    let child = ledger.add_buffer(AuditBufferKind::Opaque, 8, None)?;
    ledger.add_source_link(AuditSourceLink {
        buffer: child,
        target_range_bits: 0..8,
        source: ledger.source_range(source, 8..16)?,
        transform: AuditTransform::Direct,
    })?;
    ledger.add_region(region(child, 0..8, AuditStatus::Opaque))?;
    let batch = ledger.finish()?;
    assert_eq!(batch.physical_size_bits()?, 16);
    assert_eq!(
        batch.logical_region_bits_by_status()?,
        BTreeMap::from([
            (AuditStatus::Interpreted, 8),
            (AuditStatus::Delegated, 8),
            (AuditStatus::Opaque, 8)
        ])
    );
    assert_eq!(batch.source_links()[0].source.range_bits, 8..16);
    Ok(())
}

#[test]
fn out_of_order_links_delegate_only_opaque_regions_and_keep_their_original_order() -> TestResult {
    let mut ledger = AuditLedger::new(16, AuditLimits::default());
    let source = physical(&mut ledger, 2)?;
    ledger.add_region(region(source, 0..8, AuditStatus::Opaque))?;
    ledger.add_region(region(source, 8..16, AuditStatus::Interpreted))?;
    let child = ledger.add_buffer(AuditBufferKind::Opaque, 16, None)?;
    ledger.add_region(region(child, 0..16, AuditStatus::Opaque))?;
    for range in [8..16, 0..8] {
        link_range(&mut ledger, source, child, range)?;
    }
    let batch = ledger.finish()?;
    assert_eq!(batch.regions()[0].status, AuditStatus::Delegated);
    assert_eq!(batch.regions()[1].status, AuditStatus::Interpreted);
    assert_eq!(batch.regions()[2].status, AuditStatus::Opaque);
    assert_eq!(batch.source_links()[0].target_range_bits, 8..16);
    assert_eq!(batch.source_links()[1].target_range_bits, 0..8);
    Ok(())
}

#[test]
fn a_partial_child_cannot_satisfy_an_explicit_delegation() -> TestResult {
    let mut ledger = AuditLedger::new(16, AuditLimits::default());
    let source = physical(&mut ledger, 1)?;
    ledger.add_region(region(source, 0..8, AuditStatus::Delegated))?;
    let child = ledger.add_buffer(AuditBufferKind::Opaque, 7, None)?;
    ledger.add_region(region(child, 0..7, AuditStatus::Opaque))?;
    link_range(&mut ledger, source, child, 0..7)?;
    assert_eq!(
        ledger.finish().err().ok_or("expected rejection")?,
        AuditError::MissingDelegation {
            buffer: source,
            start_bits: 0,
            end_bits: 8,
        }
    );
    Ok(())
}

#[test]
fn a_source_unavailable_diagnostic_covers_gaps_without_hiding_overlapping_links() -> TestResult {
    let child = AuditBufferId(1);
    for (kind, end_bits, expected) in [
        (
            AuditDiagnosticKind::MissingLayout,
            3,
            Err(AuditError::SourceSizeMismatch { buffer: child }),
        ),
        (AuditDiagnosticKind::SourceUnavailable, 3, Ok(())),
        (
            AuditDiagnosticKind::SourceUnavailable,
            5,
            Err(AuditError::OverlappingRanges {
                buffer: child,
                position_bits: 4,
            }),
        ),
    ] {
        let mut ledger = AuditLedger::new(16, AuditLimits::default());
        let source = physical(&mut ledger, 1)?;
        ledger.add_region(region(source, 0..8, AuditStatus::Interpreted))?;
        let target = ledger.add_buffer(AuditBufferKind::Opaque, 8, None)?;
        ledger.add_region(region(target, 0..8, AuditStatus::Opaque))?;
        for range in [4..8, 0..end_bits] {
            link_range(&mut ledger, source, target, range)?;
        }
        ledger.add_diagnostic(AuditDiagnostic {
            buffer: target,
            kind,
        })?;
        assert_eq!(
            ledger.finish().map(|_| ()),
            expected,
            "{kind:?} at {end_bits}"
        );
    }
    Ok(())
}

#[test]
fn missing_overlapping_and_out_of_bounds_regions_are_rejected() -> TestResult {
    for (first, second, expected) in [
        (
            0..8,
            12..16,
            AuditError::MissingRegion {
                buffer: AuditBufferId(0),
                start_bits: 8,
                end_bits: 12,
            },
        ),
        (
            0..12,
            8..16,
            AuditError::OverlappingRanges {
                buffer: AuditBufferId(0),
                position_bits: 8,
            },
        ),
    ] {
        let mut ledger = AuditLedger::new(16, AuditLimits::default());
        let buffer = physical(&mut ledger, 2)?;
        ledger.add_region(region(buffer, first, AuditStatus::Interpreted))?;
        ledger.add_region(region(buffer, second, AuditStatus::Interpreted))?;
        assert_eq!(ledger.finish().err().ok_or("expected rejection")?, expected);
    }
    let mut ledger = AuditLedger::new(16, AuditLimits::default());
    let buffer = physical(&mut ledger, 2)?;
    assert!(matches!(
        ledger.add_region(region(buffer, 0..17, AuditStatus::Opaque)),
        Err(AuditError::InvalidRange { .. })
    ));
    assert!(matches!(
        ledger.add_region(region(AuditBufferId(99), 0..1, AuditStatus::Opaque)),
        Err(AuditError::UnknownBuffer { .. })
    ));
    Ok(())
}

#[test]
fn rollback_discards_all_provisional_records_and_invalidates_old_checkpoints() -> TestResult {
    let mut ledger = AuditLedger::new(16, AuditLimits::default());
    let buffer = physical(&mut ledger, 2)?;
    let checkpoint = ledger.checkpoint();
    ledger.add_region(region(buffer, 0..8, AuditStatus::Interpreted))?;
    let child = ledger.add_buffer(AuditBufferKind::Opaque, 8, None)?;
    ledger.add_source_link(AuditSourceLink {
        buffer: child,
        target_range_bits: 0..8,
        source: ledger.source_range(buffer, 0..8)?,
        transform: AuditTransform::Direct,
    })?;
    ledger.add_region(region(child, 0..8, AuditStatus::Opaque))?;
    ledger.add_reference(AuditReference {
        consumer: buffer,
        kind: AuditReferenceKind::StringTableValue {
            table_id: TableId(0),
            row_index: RowIndex(0),
        },
        source: Some(ledger.source_range(buffer, 0..8)?),
    })?;
    let discarded = ledger.checkpoint();
    ledger.rollback(checkpoint)?;
    assert_eq!(ledger.buffers().len(), 1);
    assert_eq!(ledger.regions(), []);
    assert_eq!(
        ledger.rollback(discarded),
        Err(AuditError::InvalidCheckpoint)
    );
    ledger.add_region(region(
        buffer,
        0..16,
        AuditStatus::Unqualified(AuditUnqualifiedReason::DecoderError),
    ))?;
    let batch = ledger.finish()?;
    assert_eq!(batch.source_links(), []);
    assert_eq!(batch.references(), []);
    Ok(())
}

#[test]
fn source_links_validate_copy_width_order_and_prior_bounds() -> TestResult {
    let mut ledger = AuditLedger::new(16, AuditLimits::default());
    let source = physical(&mut ledger, 2)?;
    let child = ledger.add_buffer(AuditBufferKind::Opaque, 8, None)?;
    assert!(matches!(
        ledger.add_source_link(AuditSourceLink {
            buffer: child,
            target_range_bits: 0..8,
            source: ledger.source_range(source, 0..4)?,
            transform: AuditTransform::BitCopy
        }),
        Err(AuditError::SourceSizeMismatch { .. })
    ));
    assert!(matches!(
        ledger.add_source_link(AuditSourceLink {
            buffer: child,
            target_range_bits: 0..8,
            source: ledger.source_range(child, 0..8)?,
            transform: AuditTransform::Direct
        }),
        Err(AuditError::SourceCycle { .. })
    ));
    assert!(matches!(
        ledger.add_source_link(AuditSourceLink {
            buffer: child,
            target_range_bits: 0..8,
            source: AuditSourceRange {
                buffer: AuditBufferKey {
                    batch_id: 1,
                    buffer: AuditBufferId(20),
                    revision: 1
                },
                buffer_size_bits: 8,
                range_bits: 0..16
            },
            transform: AuditTransform::PriorState
        }),
        Err(AuditError::InvalidRange { .. })
    ));
    Ok(())
}

#[test]
fn missing_origin_and_physical_overlap_stay_explicit() -> TestResult {
    let mut ledger = AuditLedger::new(16, AuditLimits::default());
    let child = ledger.add_buffer(AuditBufferKind::Opaque, 8, None)?;
    ledger.add_region(region(child, 0..8, AuditStatus::Opaque))?;
    assert_eq!(
        ledger.finish().err().ok_or("expected rejection")?,
        AuditError::MissingSource { buffer: child }
    );
    let mut ledger = AuditLedger::new(16, AuditLimits::default());
    let child = ledger.add_buffer(AuditBufferKind::Opaque, 8, None)?;
    ledger.add_region(region(
        child,
        0..8,
        AuditStatus::Unqualified(AuditUnqualifiedReason::MissingOrigin),
    ))?;
    assert_eq!(ledger.finish()?.physical_size_bits()?, 0);
    let mut ledger = AuditLedger::new(16, AuditLimits::default());
    for _ in 0..2 {
        let buffer = physical(&mut ledger, 1)?;
        ledger.add_region(region(buffer, 0..8, AuditStatus::Interpreted))?;
    }
    assert!(matches!(
        ledger.finish(),
        Err(AuditError::OverlappingFragments { offset_bytes: 16 })
    ));
    Ok(())
}

#[test]
fn limits_stop_growth_before_records_are_appended() -> TestResult {
    let mut ledger = AuditLedger::new(
        16,
        AuditLimits {
            max_buffers: 1,
            max_regions: 0,
            max_source_links: 0,
            max_references: 0,
            max_diagnostics: 1,
            max_row_origins: 0,
            max_depth: 100,
        },
    );
    let buffer = physical(&mut ledger, 1)?;
    assert!(matches!(
        physical(&mut ledger, 1),
        Err(AuditError::LimitExceeded {
            kind: AuditLimitKind::Buffers,
            value: 2,
            limit: 1
        })
    ));
    assert!(matches!(
        ledger.add_region(region(buffer, 0..8, AuditStatus::Opaque)),
        Err(AuditError::LimitExceeded {
            kind: AuditLimitKind::Regions,
            value: 1,
            limit: 0
        })
    ));
    assert!(matches!(
        ledger.add_reference(AuditReference {
            consumer: buffer,
            kind: AuditReferenceKind::StringTableValue {
                table_id: TableId(0),
                row_index: RowIndex(0),
            },
            source: None,
        }),
        Err(AuditError::LimitExceeded {
            kind: AuditLimitKind::References,
            value: 1,
            limit: 0
        })
    ));
    ledger.add_diagnostic(AuditDiagnostic {
        buffer,
        kind: AuditDiagnosticKind::UnknownFrame,
    })?;
    assert!(matches!(
        ledger.add_diagnostic(AuditDiagnostic {
            buffer,
            kind: AuditDiagnosticKind::UnknownFrame,
        }),
        Err(AuditError::LimitExceeded {
            kind: AuditLimitKind::Diagnostics,
            value: 2,
            limit: 1
        })
    ));
    assert_eq!(ledger.buffers().len(), 1);
    assert_eq!(ledger.regions(), []);
    Ok(())
}

#[test]
fn ancestor_checkpoints_survive_inner_rollback_but_discarded_branches_do_not() -> TestResult {
    let mut ledger = AuditLedger::new(16, AuditLimits::default());
    let buffer = physical(&mut ledger, 2)?;
    let outer = ledger.checkpoint();
    ledger.add_region(region(buffer, 0..8, AuditStatus::Interpreted))?;
    let inner = ledger.checkpoint();
    ledger.add_region(region(buffer, 8..16, AuditStatus::Opaque))?;
    let discarded = ledger.checkpoint();
    ledger.rollback(inner)?;
    ledger.add_region(region(buffer, 8..16, AuditStatus::Unknown))?;
    assert_eq!(
        ledger.rollback(discarded),
        Err(AuditError::InvalidCheckpoint)
    );
    ledger.rollback(outer)?;
    assert_eq!(ledger.regions(), []);
    Ok(())
}

#[test]
fn references_check_current_identity_size_and_prior_batch_direction() -> TestResult {
    let mut ledger = AuditLedger::new(16, AuditLimits::default());
    let buffer = physical(&mut ledger, 2)?;
    let source = ledger.source_range(buffer, 0..8)?;
    let reference = |source| AuditReference {
        consumer: buffer,
        kind: AuditReferenceKind::StringTableValue {
            table_id: TableId(0),
            row_index: RowIndex(0),
        },
        source: Some(source),
    };
    let mut forged = source.clone();
    forged.buffer.buffer = AuditBufferId(99);
    assert!(matches!(
        ledger.add_reference(reference(forged)),
        Err(AuditError::UnknownBuffer { .. })
    ));
    let mut forged = source.clone();
    forged.buffer_size_bits += 8;
    assert!(matches!(
        ledger.add_reference(reference(forged)),
        Err(AuditError::SourceSizeMismatch { .. })
    ));
    let mut forged = source.clone();
    forged.buffer.revision += 1;
    assert!(matches!(
        ledger.add_reference(reference(forged)),
        Err(AuditError::SourceIdentityMismatch { .. })
    ));
    let mut forged = source;
    forged.buffer.batch_id = 17;
    assert!(matches!(
        ledger.add_reference(reference(forged)),
        Err(AuditError::FutureSourceBatch { .. })
    ));
    Ok(())
}

#[test]
fn unknown_origin_exemptions_cover_only_their_declared_ranges() -> TestResult {
    let mut ledger = AuditLedger::new(16, AuditLimits::default());
    let buffer = ledger.add_buffer(AuditBufferKind::Opaque, 8, None)?;
    ledger.add_region(region(
        buffer,
        0..1,
        AuditStatus::Unqualified(AuditUnqualifiedReason::MissingOrigin),
    ))?;
    ledger.add_region(region(buffer, 1..8, AuditStatus::Interpreted))?;
    assert!(matches!(
        ledger.finish(),
        Err(AuditError::SourceSizeMismatch { .. })
    ));
    let mut ledger = AuditLedger::new(16, AuditLimits::default());
    let source = physical(&mut ledger, 1)?;
    ledger.add_region(region(source, 0..8, AuditStatus::Interpreted))?;
    let child = ledger.add_buffer(AuditBufferKind::Opaque, 8, None)?;
    ledger.add_source_link(AuditSourceLink {
        buffer: child,
        target_range_bits: 1..8,
        source: ledger.source_range(source, 1..8)?,
        transform: AuditTransform::Direct,
    })?;
    ledger.add_region(region(
        child,
        0..1,
        AuditStatus::Unqualified(AuditUnqualifiedReason::MissingOrigin),
    ))?;
    ledger.add_region(region(child, 1..8, AuditStatus::Interpreted))?;
    ledger.finish()?;
    Ok(())
}

#[test]
fn fixed_bit_packing_rounds_exactly_to_the_next_byte() -> TestResult {
    let mut ledger = AuditLedger::new(16, AuditLimits::default());
    let source = physical(&mut ledger, 1)?;
    let child = ledger.add_buffer(AuditBufferKind::Opaque, 6, None)?;
    assert!(matches!(
        ledger.add_source_link(AuditSourceLink {
            buffer: child,
            target_range_bits: 0..6,
            source: ledger.source_range(source, 0..2)?,
            transform: AuditTransform::BitPacking
        }),
        Err(AuditError::SourceSizeMismatch { .. })
    ));
    let child = ledger.add_buffer(AuditBufferKind::Opaque, 8, None)?;
    ledger.add_source_link(AuditSourceLink {
        buffer: child,
        target_range_bits: 0..8,
        source: ledger.source_range(source, 0..2)?,
        transform: AuditTransform::BitPacking,
    })?;
    Ok(())
}

#[test]
fn reused_buffer_indices_cannot_authenticate_sources_discarded_by_rollback() -> TestResult {
    let mut ledger = AuditLedger::new(16, AuditLimits::default());
    let root = physical(&mut ledger, 2)?;
    ledger.add_region(region(root, 0..16, AuditStatus::Interpreted))?;
    let checkpoint = ledger.checkpoint();
    let discarded = ledger.add_buffer(AuditBufferKind::Opaque, 8, None)?;
    let stale = ledger.source_range(discarded, 0..8)?;
    ledger.rollback(checkpoint)?;
    let replacement = ledger.add_buffer(AuditBufferKind::Opaque, 8, None)?;
    assert_eq!(discarded, replacement);
    assert_ne!(stale.buffer, ledger.source_range(replacement, 0..8)?.buffer);
    let consumer = ledger.add_buffer(AuditBufferKind::Opaque, 8, None)?;
    assert_eq!(
        ledger.add_reference(AuditReference {
            consumer,
            kind: AuditReferenceKind::StringTableKey {
                table_id: TableId(0),
                row_index: RowIndex(0)
            },
            source: Some(stale),
        }),
        Err(AuditError::SourceIdentityMismatch { buffer: discarded })
    );
    Ok(())
}

#[test]
fn buffer_ids_and_limit_kinds_read_as_text() {
    assert_eq!(
        AuditError::LimitExceeded {
            kind: AuditLimitKind::Diagnostics,
            value: 2,
            limit: 1,
        }
        .to_string(),
        "the diagnostic count of one batch is 2, over the limit of 1"
    );
    assert_eq!(
        AuditError::UnknownBuffer {
            buffer: AuditBufferId(3),
        }
        .to_string(),
        "buffer 3 does not exist"
    );
}
