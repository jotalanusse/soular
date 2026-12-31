use std::fs;

use clap::Parser;

use soular_container::{COMPRESSED_FLAG, CommandKind};
use soular_corpus::ManifestEntry;
use soular_ids::{GameVersion, MatchId, Sha256};
use soular_test_support::{DemoWriter, TestResult};

use super::{ReplayError, download, run, store};
use crate::cli::{Cli, Subcommand};
use crate::error::XtaskError;

const MATCH: MatchId = MatchId(42);

fn header() -> DemoWriter {
    let mut writer = DemoWriter::new();
    writer.frame(CommandKind::FileHeader.id(), 0, b"\x0a\x07PBDEMS2");
    writer
}

fn demo() -> Vec<u8> {
    let mut writer = header();
    writer
        .frame(CommandKind::Packet.id(), 1, b"packet")
        .frame(CommandKind::Stop.id(), 2, b"")
        .frame(CommandKind::FileInfo.id(), 2, b"info");
    writer.into_bytes()
}

#[test]
fn import_recompresses_valve_streams_and_refuses_to_replace_existing_archives() -> TestResult {
    let directory = tempfile::tempdir()?;
    let source = directory.path().join("download.dem.bz2");
    let destination = directory.path().join("corpus");
    let bytes = demo();
    let downloaded = zstd::stream::encode_all(&bytes[..], 1)?;
    fs::write(&source, &downloaded)?;
    let parsed = Cli::try_parse_from([
        "xtask".as_ref(),
        "replay".as_ref(),
        "import".as_ref(),
        source.as_os_str(),
        "--match-id".as_ref(),
        "42".as_ref(),
        "--directory".as_ref(),
        destination.as_os_str(),
    ])?;
    let Subcommand::Replay(command) = parsed.subcommand else {
        return Err("expected replay command".into());
    };
    let mut report = Vec::new();
    run(&command, &mut report)?;
    let archive = destination.join("42.dem.zst");
    assert_eq!(soular_replay_file::read(&archive)?, bytes);
    assert_eq!(fs::read(&source)?, downloaded);
    assert_eq!(
        String::from_utf8(report)?,
        format!(
            "match_id = 42\nsize_bytes = {}\nsha256 = \"{}\"\n",
            bytes.len(),
            Sha256::from_content(&bytes)
        )
    );
    assert!(matches!(
        run(&command, &mut Vec::new()),
        Err(XtaskError::Replay(ReplayError::AlreadyExists { .. }))
    ));
    assert_eq!(destination.read_dir()?.count(), 1);
    Ok(())
}

#[test]
fn a_raw_test_fixture_matches_the_valve_stream_and_cannot_be_shadowed_or_replaced() -> TestResult {
    let directory = tempfile::tempdir()?;
    let source = directory.path().join("download.dem.bz2");
    let destination = directory.path().join("42.dem");
    let archive = directory.path().join("42.dem.zst");
    let bytes = demo();
    let downloaded = zstd::stream::encode_all(&bytes[..], 1)?;
    fs::write(&source, &downloaded)?;
    let parsed = Cli::try_parse_from([
        "xtask".as_ref(),
        "replay".as_ref(),
        "import".as_ref(),
        source.as_os_str(),
        "--match-id".as_ref(),
        "42".as_ref(),
        "--directory".as_ref(),
        directory.path().as_os_str(),
        "--raw".as_ref(),
    ])?;
    let Subcommand::Replay(command) = parsed.subcommand else {
        return Err("expected replay command".into());
    };
    fs::write(&archive, &downloaded)?;
    assert!(matches!(
        run(&command, &mut Vec::new()),
        Err(XtaskError::Replay(ReplayError::AlreadyExists { path })) if path == archive
    ));
    assert!(!destination.exists());
    fs::remove_file(&archive)?;
    let mut report = Vec::new();
    run(&command, &mut report)?;
    assert_eq!(fs::read(&destination)?, bytes);
    assert!(!archive.exists());
    assert_eq!(fs::read(&source)?, downloaded);
    assert!(String::from_utf8(report)?.contains(&Sha256::from_content(&bytes).to_string()));
    assert!(matches!(
        run(&command, &mut Vec::new()),
        Err(XtaskError::Replay(ReplayError::AlreadyExists { path })) if path == destination
    ));
    Ok(())
}

#[test]
fn a_raw_output_requires_a_complete_replay_and_the_expected_digest() -> TestResult {
    let directory = tempfile::tempdir()?;
    let source = directory.path().join("download");
    let destination = directory.path().join("42.dem");
    let mismatch = ManifestEntry::from_content(MATCH, GameVersion(6726), b"different");
    fs::write(&source, demo())?;
    assert!(matches!(
        store(&source, &destination, MATCH, Some(&mismatch)),
        Err(XtaskError::Replay(ReplayError::ManifestMismatch { .. }))
    ));
    fs::write(&source, header().into_bytes())?;
    assert!(matches!(
        store(&source, &destination, MATCH, None),
        Err(XtaskError::Replay(ReplayError::IncompleteDemo { .. }))
    ));
    let mut transfer = zstd::stream::encode_all(demo().as_slice(), 1)?;
    transfer.pop();
    fs::write(&source, transfer)?;
    assert!(store(&source, &destination, MATCH, None).is_err());
    assert_eq!(directory.path().read_dir()?.count(), 1);
    Ok(())
}

#[test]
fn raw_import_verifies_the_manifest_before_publishing() -> TestResult {
    let directory = tempfile::tempdir()?;
    let source = directory.path().join("original.dem");
    let destination = directory.path().join("42.dem.zst");
    let bytes = demo();
    let entry = ManifestEntry::from_content(MATCH, GameVersion(6726), &bytes);
    fs::write(&source, &bytes)?;
    for mismatch in [
        ManifestEntry {
            size_bytes: entry.size_bytes + 1,
            ..entry
        },
        ManifestEntry {
            sha256: Sha256::from_content(b"different"),
            ..entry
        },
    ] {
        assert!(matches!(
            store(&source, &destination, MATCH, Some(&mismatch)),
            Err(XtaskError::Replay(ReplayError::ManifestMismatch { .. }))
        ));
        assert!(!destination.exists());
    }
    assert_eq!(
        store(&source, &destination, MATCH, Some(&entry))?,
        (entry.sha256, entry.size_bytes)
    );
    assert_eq!(soular_replay_file::read(&destination)?, bytes);
    Ok(())
}

#[test]
fn incomplete_demos_and_partial_transfers_leave_no_output() -> TestResult {
    let directory = tempfile::tempdir()?;
    let source = directory.path().join("input");
    let destination = directory.path().join("42.dem.zst");
    let mut recovery = header();
    recovery
        .frame(CommandKind::Recovery.id(), 0, b"")
        .frame(CommandKind::Stop.id(), 1, b"");
    for bytes in [header().into_bytes(), recovery.into_bytes()] {
        fs::write(&source, bytes)?;
        assert!(matches!(
            store(&source, &destination, MATCH, None),
            Err(XtaskError::Replay(ReplayError::IncompleteDemo { .. }))
        ));
    }
    let mut transfer = zstd::stream::encode_all(demo().as_slice(), 1)?;
    transfer.pop();
    fs::write(&source, transfer)?;
    assert!(matches!(
        store(&source, &destination, MATCH, None),
        Err(XtaskError::Replay(ReplayError::InvalidDemo { .. }))
    ));
    assert_eq!(directory.path().read_dir()?.count(), 1);
    Ok(())
}

#[test]
fn a_stop_does_not_hide_a_missing_header_or_broken_snappy_body() {
    let mut missing = DemoWriter::new();
    missing.frame(CommandKind::Stop.id(), 1, b"");
    assert!(matches!(
        super::inspect(missing.into_bytes().as_slice(), MATCH),
        Err(ReplayError::MissingHeader { .. })
    ));
    let mut damaged = header();
    damaged
        .frame(CommandKind::Packet.id() | COMPRESSED_FLAG, 1, &[128])
        .frame(CommandKind::Stop.id(), 2, b"");
    assert!(matches!(
        super::inspect(damaged.into_bytes().as_slice(), MATCH),
        Err(ReplayError::InvalidDemo { .. })
    ));
}

#[test]
fn download_checks_the_digest_of_the_last_response_when_supplied() -> TestResult {
    let directory = tempfile::tempdir()?;
    let archive = directory.path().join("download");
    fs::write(&archive, b"abc")?;
    let headers =
        "HTTP/1.1 200 OK\r\nX-Goog-Hash: crc32c=abc, md5=kAFQmDzST7DWlj99KOF/cg==\r\n\r\n";
    download::verify(&archive, headers, MATCH)?;
    fs::write(&archive, b"bad")?;
    assert!(matches!(
        download::verify(&archive, headers, MATCH),
        Err(XtaskError::Replay(
            ReplayError::DownloadChecksumMismatch { .. }
        ))
    ));
    download::verify(&archive, &format!("{headers}HTTP/2 200\r\n\r\n"), MATCH)?;
    Ok(())
}
