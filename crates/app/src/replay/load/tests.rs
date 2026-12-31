use std::cell::Cell;
use std::fs::File;
use std::ops::ControlFlow;
use std::sync::atomic::AtomicBool;

use soular_analysis::AnalysisError;
use soular_corpus::Corpus;
use soular_test_support::TestResult;

use super::{FailureReason, LoadLog, LoadMode, LoadStage, OpenedReplay, import_record};

#[test]
fn watched_directory_import_matches_the_whole_record_saved_on_open() -> TestResult {
    let Some(recording) = Corpus::open_workspace()?.regression_demo()? else {
        return Ok(());
    };
    let expected = OpenedReplay::read(
        &recording.path,
        LoadLog::start().id,
        LoadMode::RecordHistory,
        |_| {},
        || ControlFlow::Continue(()),
    )?
    .record
    .ok_or("missing history after opening the replay")?;
    let imported = import_record(&recording.path, &AtomicBool::new(false))
        .ok_or("missing history after background import")?;
    assert!(imported == *expected);
    assert!(imported.players.iter().all(|player| {
        player
            .samples
            .iter()
            .any(|sample| sample.values.is_alive == Some(true) && sample.values.position.is_some())
    }));
    assert!(imported.players.iter().any(|player| {
        player
            .samples
            .iter()
            .any(|sample| sample.values.is_alive == Some(false) && sample.values.position.is_some())
    }));
    assert!(
        imported
            .players
            .iter()
            .any(|player| player.values.position.is_some())
    );
    Ok(())
}

#[test]
fn canceled_imports_and_incomplete_downloads_produce_no_history() -> TestResult {
    let Some(recording) = Corpus::open_workspace()?.regression_demo()? else {
        return Ok(());
    };
    assert!(import_record(&recording.path, &AtomicBool::new(true)).is_none());
    let directory = tempfile::tempdir()?;
    let partial = directory.path().join("partial.dem");
    std::fs::write(&partial, b"PBDEMS2\0")?;
    assert!(import_record(&partial, &AtomicBool::new(false)).is_none());
    Ok(())
}

#[test]
fn canceling_archive_preparation_skips_the_demo_header_and_match_scan() -> TestResult {
    let directory = tempfile::tempdir()?;
    let archive = directory.path().join("fixture.dem.zst");
    let bytes = b"not a demo";
    soular_replay_file::compress(File::create(&archive)?, &bytes[..], bytes.len() as u64)?;
    let mut stages = Vec::new();
    let canceled = Cell::new(false);
    let result = OpenedReplay::read(
        &archive,
        LoadLog::start().id,
        LoadMode::ViewOnly,
        |stage| {
            stages.push(stage);
            canceled.set(true);
        },
        || {
            if canceled.get() {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        },
    );
    assert!(matches!(
        result,
        Err(FailureReason::Analysis(AnalysisError::Canceled))
    ));
    assert_eq!(
        stages,
        [LoadStage::Decompressing {
            read_bytes: 0,
            file_bytes: Some(bytes.len() as u64),
        }]
    );
    assert_eq!(stages[0].progress(), Some(0.));
    Ok(())
}

#[test]
fn a_verified_file_changed_before_play_is_rejected_before_analysis() -> TestResult {
    use super::ReplaySource;
    use crate::library::model::ReplayFile;

    let root = tempfile::tempdir()?;
    let path = root.path().join("selected.dem");
    std::fs::write(&path, b"original")?;
    let cancel = AtomicBool::new(false);
    let file = ReplayFile::for_opening(&path)
        .ok_or("missing replay")?
        .hashed(&cancel)?
        .ok_or("missing digest")?;
    std::fs::write(&path, b"replacement")?;
    let result = ReplaySource::Verified(file).read(LoadMode::RecordHistory, &cancel, |_| {
        panic!("a stale selection must never start the decoder")
    });
    assert!(matches!(
        result,
        Err(FailureReason::Open(
            soular_demo::DemoError::DemoUnreadable { .. }
        ))
    ));
    Ok(())
}
