use std::fs;
use std::io;
use std::path::Path;

use clap::{CommandFactory, Parser};
use soular_corpus::{Corpus, CorpusDemo, Manifest, ManifestEntry};
use soular_ids::{GameVersion, MatchId};
use soular_test_support::TestResult;

use super::{Arguments, Selection, storage};

fn entry(bytes: &[u8]) -> ManifestEntry {
    ManifestEntry::from_content(MatchId(42), GameVersion(6726), bytes)
}

fn select(directory: &Path, demo: ManifestEntry) -> TestResult<CorpusDemo> {
    let corpus = Corpus::new(Manifest { demos: vec![demo] }, directory);
    let selection = Selection {
        match_ids: vec![demo.match_id.0],
        is_all: false,
    };
    selection
        .demos(&corpus)?
        .pop()
        .ok_or_else(|| "No demo selected".into())
}

#[test]
fn packing_requires_one_selection_and_fixes_the_archive_format() {
    Arguments::command().debug_assert();
    assert!(Arguments::try_parse_from(["tool", "pack", "output"]).is_err());
    assert!(
        Arguments::try_parse_from(["tool", "pack", "output", "--all", "--codec", "xz6"]).is_err()
    );
    assert!(
        Arguments::try_parse_from(["tool", "pack", "output", "--all", "--match-ids", "42"])
            .is_err()
    );
    assert!(Arguments::try_parse_from(["tool", "pack", "output", "--all"]).is_ok());
    assert!(Arguments::try_parse_from(["tool", "pack", "output", "--match-ids", "42,43"]).is_ok());
}

#[test]
fn a_verified_archive_restores_the_original_and_rejects_truncation() -> TestResult {
    let bytes = (0..=u16::MAX)
        .flat_map(u16::to_le_bytes)
        .collect::<Vec<_>>();
    let demo = entry(&bytes);
    let source = tempfile::tempdir()?;
    let output = tempfile::tempdir()?;
    fs::write(source.path().join(demo.file_name()), &bytes)?;
    storage::pack(&select(source.path(), demo)?, source.path())?;
    let archive = source.path().join("42.dem.zst");
    storage::restore(&archive, output.path(), &[demo])?;
    assert_eq!(fs::read(output.path().join(demo.file_name()))?, bytes);

    let truncated = tempfile::tempdir()?;
    fs::File::options()
        .write(true)
        .open(&archive)?
        .set_len(fs::metadata(&archive)?.len() - 1)?;
    assert!(storage::restore(&archive, truncated.path(), &[demo]).is_err());
    assert!(truncated.path().read_dir()?.next().is_none());
    Ok(())
}

#[test]
fn pack_accepts_a_compressed_only_corpus() -> TestResult {
    let bytes = b"replay";
    let demo = entry(bytes);
    let raw = tempfile::tempdir()?;
    let archives = tempfile::tempdir()?;
    fs::write(raw.path().join(demo.file_name()), bytes)?;
    let source = select(raw.path(), demo)?;
    storage::pack(&source, archives.path())?;
    raw.close()?;
    let compressed = select(archives.path(), demo)?;
    assert_eq!(compressed.path, archives.path().join("42.dem.zst"));
    let copy = tempfile::tempdir()?;
    storage::pack(&compressed, copy.path())?;
    assert_eq!(
        soular_replay_file::read(&copy.path().join("42.dem.zst"))?,
        bytes
    );
    assert!(!archives.path().join(demo.file_name()).exists());
    Ok(())
}

#[test]
fn invalid_content_cannot_be_published_as_an_archive_or_a_demo() -> TestResult {
    let source = tempfile::tempdir()?;
    let output = tempfile::tempdir()?;
    let demo = entry(b"correct");
    fs::write(source.path().join(demo.file_name()), b"changed")?;
    let changed = select(source.path(), demo)?;
    assert!(storage::pack(&changed, output.path()).is_err());
    let unsupported = source.path().join("42.dem.raw");
    fs::write(&unsupported, b"correct")?;
    assert!(storage::restore(&unsupported, output.path(), &[demo]).is_err());
    let archive = source.path().join("42.dem.zst");
    for bytes in [b"changed".as_slice(), b"short", b"oversized"] {
        soular_replay_file::compress(fs::File::create(&archive)?, bytes, bytes.len() as u64)?;
        assert!(storage::restore(&archive, output.path(), &[demo]).is_err());
    }
    assert!(output.path().read_dir()?.next().is_none());
    Ok(())
}

#[test]
fn existing_files_and_unknown_matches_are_protected() -> TestResult {
    let directory = tempfile::tempdir()?;
    let root = directory.path();
    let demo = entry(b"source");
    let path = root.join(demo.file_name());
    fs::write(&path, b"source")?;
    let source = select(root, demo)?;
    storage::pack(&source, root)?;
    let archive = root.join("42.dem.zst");
    let original = fs::read(&archive)?;
    assert!(storage::restore(&archive, root, &[]).is_err());
    let error = storage::restore(&archive, root, &[demo]).unwrap_err();
    assert_eq!(
        error.downcast::<io::Error>()?.kind(),
        io::ErrorKind::AlreadyExists
    );
    assert!(storage::pack(&source, root).is_err());
    assert_eq!(fs::read(&archive)?, original);
    assert_eq!(fs::read(&path)?, b"source");
    Ok(())
}
