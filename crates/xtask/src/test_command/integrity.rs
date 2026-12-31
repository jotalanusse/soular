use std::collections::BTreeSet;
use std::path::Path;

use soular_corpus::{CorpusDemo, HashCheck};
use soular_definitions::{GameData, GameDataStore};
use soular_jobs::{Pool, ResourceLimits};
use soular_store::Stores;

use super::TestArguments;
use crate::error::{CheckError, GameDataError, TestError, XtaskError};
use crate::files::{server_version, write_standard_error_line};
use crate::library_store::{LibraryIntegrity, LibraryStore};
use crate::paths::STEAM_INFO;

pub(super) fn required_libraries(root: &Path) -> Result<(), XtaskError> {
    let stores = Stores::in_workspace(root);
    let game_data = GameData::from_directory(stores.root())?;
    let libraries = LibraryStore::new(stores.root());
    for (version, entry) in game_data.versions.entries() {
        libraries.require_version(*version, entry.library_manifest_id)?;
    }
    Ok(())
}

pub(super) fn check(
    root: &Path,
    arguments: &TestArguments,
    limits: ResourceLimits,
    demos: &[CorpusDemo],
) -> Result<(), XtaskError> {
    let stores = Stores::in_workspace(root);
    let check = GameDataStore::new(stores.root()).check()?;
    if !check.problems.is_empty() {
        for problem in &check.problems {
            write_standard_error_line(format_args!("{problem}"));
        }
        return Err(CheckError::GameData {
            problem_count: check.problems.len(),
        }
        .into());
    }
    let libraries = LibraryStore::new(stores.root());
    let mode = if arguments.is_full {
        LibraryIntegrity::Hashes
    } else {
        LibraryIntegrity::Metadata
    };
    let (version_count, library_count) = libraries.check_integrity(mode, &Pool::new(limits))?;
    required_libraries(root)?;
    let installation = crate::paths::game_root();
    let version_path = installation.join(STEAM_INFO);
    let version_text = crate::files::read_text(&version_path)?;
    let installed_version = server_version(&version_text)
        .ok_or(GameDataError::InvalidInstalledVersion { path: version_path })?;
    libraries.check_installation(installed_version, &installation, mode)?;
    let versions: BTreeSet<_> = demos
        .iter()
        .map(|demo| demo.manifest_entry.game_version)
        .collect();
    let detail = if arguments.is_full {
        "hashes"
    } else {
        "file sizes"
    };
    write_standard_error_line(format_args!(
        "integrity ({detail}): {} game-data versions; {version_count} archived versions; {library_count} unique libraries; installed build {installed_version}; {} replays over {} versions",
        check.game_version_count,
        demos.len(),
        versions.len()
    ));
    Ok(())
}

pub(super) fn check_demo_hashes(
    limits: ResourceLimits,
    demos: &[CorpusDemo],
) -> Result<(), XtaskError> {
    let checks = soular_corpus::check_present_hashes(demos, limits)?;
    for (demo, check) in demos.iter().zip(checks) {
        if let Some(HashCheck::Mismatch { actual_sha256 }) = check {
            return Err(TestError::ReplayHashMismatch {
                path: demo.path.clone(),
                expected_sha256: demo.manifest_entry.sha256,
                found_sha256: actual_sha256,
            }
            .into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use soular_corpus::{DemoStatus, ManifestEntry};
    use soular_ids::{GameVersion, MatchId};
    use soular_test_support::{TemporaryDirectory, TestResult};

    #[test]
    fn replay_hashes_match_their_manifest_and_same_size_corruption_is_found() -> TestResult {
        let directory = TemporaryDirectory::new("test-replay-hash")?;
        let demos: Vec<_> = [1, 2]
            .map(|match_id| CorpusDemo {
                path: directory.path().join(format!("{match_id}.dem.zst")),
                status: DemoStatus::Present,
                manifest_entry: ManifestEntry::from_content(
                    MatchId(match_id),
                    GameVersion(6711),
                    b"abc",
                ),
            })
            .to_vec();
        let limits = ResourceLimits {
            job_count: std::num::NonZeroUsize::MIN.saturating_add(1),
            memory_limit_bytes: None,
        };
        for demo in &demos {
            soular_replay_file::compress(std::fs::File::create(&demo.path)?, &b"abc"[..], 3)?;
        }
        check_demo_hashes(limits, &demos)?;
        soular_replay_file::compress(std::fs::File::create(&demos[1].path)?, &b"abd"[..], 3)?;
        let result = check_demo_hashes(limits, &demos);
        assert!(
            matches!(&result, Err(XtaskError::Test(TestError::ReplayHashMismatch { path, .. })) if *path == demos[1].path),
            "{result:?}"
        );
        std::fs::remove_file(&demos[1].path)?;
        assert!(check_demo_hashes(limits, &demos).is_err());
        Ok(())
    }

    #[test]
    fn installed_build_identification_requires_one_positive_server_version() {
        assert_eq!(
            server_version("ClientVersion=9999\nServerVersion=6711\n"),
            Some(GameVersion(6711))
        );
        for text in [
            "",
            "ClientVersion=6711",
            "ServerVersion=bad",
            "ServerVersion=0",
            "ServerVersion=6711\nServerVersion=6712",
        ] {
            assert_eq!(server_version(text), None, "{text}");
        }
    }
}
