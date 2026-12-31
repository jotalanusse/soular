use std::fs::File;
use std::path::Path;
use std::time::Instant;

use tempfile::TempDir;

use soular_corpus::{CorpusDemo, CorpusError, DemoStatus};
use soular_ids::Sha256;
use soular_jobs::{Pool, ResourceLimits};

use super::process;
use crate::error::{FileError, TestError, XtaskError};
use crate::files::{create_directory, write_standard_error_line};

pub(super) fn prepare(
    root: &Path,
    demos: &[CorpusDemo],
    limits: ResourceLimits,
) -> Result<Option<TempDir>, XtaskError> {
    let archives = demos
        .iter()
        .filter(|demo| soular_replay_file::is_archive(&demo.path))
        .count();
    if archives == 0 {
        return Ok(None);
    }
    let started = Instant::now();
    let parent = root.join("target/xtask/replays");
    create_directory(&parent)?;
    let unwritable = |source| FileError::FileUnwritable {
        path: parent.clone(),
        source,
    };
    let bytes = demos
        .iter()
        .map(|demo| demo.manifest_entry.size_bytes)
        .sum();
    let available = fs4::available_space(&parent).map_err(unwritable)?;
    check_space(&parent, bytes, available)?;
    let mut builder = tempfile::Builder::new();
    builder.prefix("run-");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        builder.permissions(std::fs::Permissions::from_mode(0o700));
    }
    let directory = builder.tempdir_in(&parent).map_err(unwritable)?;
    Pool::new(limits).try_map(
        demos,
        |_| soular_replay_file::DECODER_MEMORY_BYTES + Sha256::READ_BUFFER_SIZE_BYTES as u64,
        |demo| restore(demo, directory.path()),
    )?;
    write_standard_error_line(format_args!(
        "prepared {} replays ({archives} archives, {bytes} decoded bytes, SHA-256 verified) in {:.2?}",
        demos.len(),
        started.elapsed()
    ));
    Ok(Some(directory))
}

fn check_space(path: &Path, required_bytes: u64, available_bytes: u64) -> Result<(), TestError> {
    if available_bytes < required_bytes {
        return Err(TestError::ReplayScratchSpace {
            path: path.to_owned(),
            required_bytes,
            available_bytes,
        });
    }
    Ok(())
}

fn restore(demo: &CorpusDemo, directory: &Path) -> Result<(), XtaskError> {
    process::check_cancelled()?;
    let error = |source| TestError::PrepareReplay {
        path: demo.path.clone(),
        directory: directory.to_owned(),
        source,
    };
    let input = soular_replay_file::reader(&demo.path).map_err(error)?;
    let output = File::create_new(directory.join(demo.file_name())).map_err(error)?;
    let (found_sha256, actual_size_bytes) = Sha256::copy(input, output).map_err(error)?;
    let expected = &demo.manifest_entry;
    if actual_size_bytes != expected.size_bytes {
        return Err(CorpusError::MissingRequiredDemo {
            path: demo.path.clone(),
            status: DemoStatus::SizeMismatch { actual_size_bytes },
        }
        .into());
    }
    if found_sha256 != expected.sha256 {
        return Err(TestError::ReplayHashMismatch {
            path: demo.path.clone(),
            expected_sha256: expected.sha256,
            found_sha256,
        }
        .into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::io::{Read as _, Seek as _};
    use std::num::NonZeroUsize;

    use soular_corpus::{Corpus, Manifest, ManifestEntry};
    use soular_ids::{GameVersion, MatchId};
    use soular_test_support::TestResult;

    use super::*;

    const LIMITS: ResourceLimits = ResourceLimits {
        job_count: NonZeroUsize::MIN.saturating_add(2),
        memory_limit_bytes: None,
    };

    fn fixture(root: &Path) -> TestResult<Corpus> {
        let version = GameVersion(6711);
        let demos = vec![
            ManifestEntry::from_content(MatchId(1), version, b"first"),
            ManifestEntry::from_content(MatchId(2), version, b"second"),
            ManifestEntry::from_content(MatchId(3), version, b"excluded"),
        ];
        let archive = File::create_new(root.join("1.dem.zst"))?;
        soular_replay_file::compress(archive, &b"first"[..], 5)?;
        std::fs::write(root.join("2.dem"), b"second")?;
        std::fs::write(root.join("3.dem.zst"), b"invalid")?;
        Ok(Corpus::new(Manifest { demos }, root))
    }

    #[test]
    fn selected_replays_have_independent_readers_until_the_run_ends() -> TestResult {
        let root = tempfile::tempdir()?;
        let corpus = fixture(root.path())?;
        let selected = corpus.demos_matching(|entry| entry.match_id != MatchId(3))?;
        let run = prepare(root.path(), &selected, LIMITS)?.ok_or("no prepared replays")?;
        let path = run.path().to_owned();
        assert_eq!(path.read_dir()?.count(), 2);
        std::fs::remove_file(&selected[0].path)?;
        let prepared = Corpus::new(corpus.manifest().clone(), &path);
        let files = prepared.demos_matching(|entry| entry.match_id != MatchId(3))?;
        assert!(files.iter().all(|file| file.status == DemoStatus::Present));
        assert_eq!(std::fs::read(&files[1].path)?, b"second");
        {
            let mut a = File::open(&files[0].path)?;
            let mut b = File::open(&files[0].path)?;
            a.seek_relative(2)?;
            let mut data = Vec::new();
            b.read_to_end(&mut data)?;
            assert_eq!(data, b"first");
            assert_eq!(a.stream_position()?, 2);
        }
        drop(run);
        assert!(!path.exists());
        assert_eq!(std::fs::read(&selected[1].path)?, b"second");
        Ok(())
    }

    #[test]
    fn a_partial_or_invalid_replay_never_leaves_a_directory_for_reuse() -> TestResult {
        let root = tempfile::tempdir()?;
        let corpus = fixture(root.path())?;
        let mut selected = corpus.demos_matching(|entry| entry.match_id != MatchId(3))?;
        selected[0].manifest_entry.sha256 = Sha256::from_content(b"other");
        assert!(matches!(
            prepare(root.path(), &selected, LIMITS),
            Err(XtaskError::Test(TestError::ReplayHashMismatch { .. }))
        ));
        selected[0].manifest_entry.size_bytes += 1;
        assert!(matches!(
            prepare(root.path(), &selected, LIMITS),
            Err(XtaskError::Corpus(CorpusError::MissingRequiredDemo { .. }))
        ));
        let path = &selected[0].path;
        let size = path.metadata()?.len();
        File::options().write(true).open(path)?.set_len(size - 1)?;
        assert!(matches!(
            prepare(root.path(), &selected, LIMITS),
            Err(XtaskError::Test(TestError::PrepareReplay { .. }))
        ));
        assert_eq!(
            root.path().join("target/xtask/replays").read_dir()?.count(),
            0
        );
        Ok(())
    }

    #[test]
    fn raw_replays_need_no_scratch_space_and_a_shortfall_is_reported_before_writing() -> TestResult
    {
        let root = tempfile::tempdir()?;
        let selected =
            fixture(root.path())?.demos_matching(|entry| entry.match_id == MatchId(2))?;
        assert!(prepare(root.path(), &selected, LIMITS)?.is_none());
        assert!(!root.path().join("target").exists());
        check_space(root.path(), 10, 10)?;
        assert!(matches!(
            check_space(root.path(), 10, 9),
            Err(TestError::ReplayScratchSpace {
                required_bytes: 10,
                available_bytes: 9,
                ..
            })
        ));
        Ok(())
    }
}
