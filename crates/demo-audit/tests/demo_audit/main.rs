mod aggregate;
mod commitment;
mod report;
mod robustness;

use soular_bitstream::BITS_PER_BYTE;
use soular_corpus::{Corpus, CorpusDemo, DemoSelection, try_in_parallel};
use soular_demo::Demo;
use soular_demo_audit::{AuditOptions, AuditReader};
use soular_test_support::{QUALIFICATION_DIRECTORY_VARIABLE, TestResult};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Evidence {
    Collect,
    Skip,
}

#[test]
fn demo_audit_partitions_all_source_and_logical_buffers() -> TestResult {
    let recordings = Corpus::open_workspace()?.present_demos(DemoSelection::All)?;
    let evidence = if std::env::var_os(QUALIFICATION_DIRECTORY_VARIABLE).is_some() {
        Evidence::Collect
    } else {
        Evidence::Skip
    };
    let mut reports = Vec::new();
    let checked = try_in_parallel(&recordings, |recording| check(recording, evidence))?;
    reports.extend(checked.into_iter().flatten());
    report::write(reports)?;
    Ok(())
}

fn check(recording: &CorpusDemo, evidence: Evidence) -> TestResult<Option<report::DemoEvidence>> {
    check_inner(recording, evidence)
        .map_err(|problem| format!("{}: {problem}", recording.file_name()).into())
}

#[expect(
    clippy::print_stderr,
    reason = "the audit test reports each demo's batch and region counts on the terminal"
)]
fn check_inner(
    recording: &CorpusDemo,
    evidence: Evidence,
) -> TestResult<Option<report::DemoEvidence>> {
    let mut reader = AuditReader::from_demo(Demo::open(&recording.path)?, AuditOptions::default())?;
    let mut evidence = (evidence == Evidence::Collect)
        .then(|| report::DemoEvidence::new(recording, reader.proto_set()));
    let mut position_bytes = 0;
    let mut batch_count = 0_u64;
    let mut region_count = 0_u64;
    while let Some(batch) = reader
        .next_batch()
        .map_err(|problem| format!("after source byte {position_bytes}: {problem}"))?
    {
        assert!(
            batch.diagnostics().is_empty(),
            "source batch {}: {:?}",
            batch.batch_id(),
            batch.diagnostics()
        );
        for buffer in batch.buffers() {
            if let Some(source) = buffer.physical_source {
                assert_eq!(source.offset_bytes, position_bytes);
                assert_eq!(buffer.size_bits, source.size_bytes * BITS_PER_BYTE as u64);
                position_bytes += source.size_bytes;
            }
        }
        if let Some(evidence) = &mut evidence {
            evidence.observe(&batch)?;
        }
        batch_count += 1;
        region_count += u64::try_from(batch.regions().len())?;
    }
    assert_eq!(position_bytes, recording.manifest_entry.size_bytes);
    assert!(batch_count > 1);
    assert!(region_count > batch_count);
    eprintln!(
        "audit {}: {batch_count} batches, {region_count} regions",
        recording.file_name()
    );
    Ok(evidence.map(report::DemoEvidence::finish))
}
