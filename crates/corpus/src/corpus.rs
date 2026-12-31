use std::collections::BTreeSet;
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

use soular_ids::{MatchId, Sha256};
use soular_jobs::{Permit, Pool, ResourceLimits};

use crate::{CorpusError, Manifest, ManifestEntry, SnapshotTracking};

pub const MANIFEST_PATH: &str = "corpus/manifest.toml";

pub const DEMOS_DIRECTORY_VARIABLE: &str = "SOULAR_DEMOS_DIRECTORY";
/// The environment variable naming the game installation that tests and tools read.
pub const GAME_ROOT_VARIABLE: &str = "SOULAR_GAME_ROOT";
/// The environment variable that, when set to `1`, lets the tests of a demo that is
/// not on disk pass without reading it. Unset, a missing demo fails them.
pub const SKIP_MISSING_DEMOS_VARIABLE: &str = "SOULAR_SKIP_MISSING_DEMOS";
/// The comma-separated game versions selected by replay tests; unset selects all.
pub const TEST_GAME_VERSIONS_VARIABLE: &str = "SOULAR_TEST_GAME_VERSIONS";
/// The comma-separated match ids selected by replay tests; unset selects all.
pub const TEST_MATCH_IDS_VARIABLE: &str = "SOULAR_TEST_MATCH_IDS";
pub(crate) const REGRESSION_MATCH_ID: MatchId = MatchId(135_713_754);

/// Where demo files are found when `SOULAR_DEMOS_DIRECTORY` is unset, from the
/// workspace root.
pub const DEFAULT_DEMOS_DIRECTORY: &str = "demos";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DemoSelection {
    All,
    /// The demos with tracked snapshots: the newest of each game version.
    Tracked,
}

#[derive(Debug, Clone)]
pub struct Corpus {
    manifest: Manifest,
    demos_directory: PathBuf,
}

impl Corpus {
    pub fn new(manifest: Manifest, demos_directory: &Path) -> Self {
        Self {
            manifest,
            demos_directory: demos_directory.to_path_buf(),
        }
    }

    pub fn open(manifest_path: &Path, demos_directory: &Path) -> Result<Self, CorpusError> {
        Ok(Self::new(Manifest::open(manifest_path)?, demos_directory))
    }

    /// Reads the workspace's corpus: `corpus/manifest.toml`, with demos in the
    /// directory `SOULAR_DEMOS_DIRECTORY` names (a relative path being relative to the
    /// working directory), or `demos/` in the workspace.
    pub fn open_workspace() -> Result<Self, CorpusError> {
        Self::open(
            &workspace_root().join(MANIFEST_PATH),
            &demos_directory(std::env::var_os(DEMOS_DIRECTORY_VARIABLE)),
        )
    }

    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    pub fn demos_directory(&self) -> &Path {
        &self.demos_directory
    }

    /// Lists demos in match id order, preferring a Zstandard archive over a
    /// raw file. An unreadable archive is an error even when a raw file exists.
    pub fn demos(&self) -> Result<Vec<CorpusDemo>, CorpusError> {
        self.demos_matching(|_| true)
    }

    /// Lists matching demos in match id order. Files outside the selection are never opened.
    pub fn demos_matching(
        &self,
        includes: impl Fn(&ManifestEntry) -> bool,
    ) -> Result<Vec<CorpusDemo>, CorpusError> {
        let mut demos = self
            .manifest
            .demos
            .iter()
            .filter(|entry| includes(entry))
            .map(|entry| self.resolve(*entry))
            .collect::<Result<Vec<_>, _>>()?;
        demos.sort_by_key(|demo| demo.manifest_entry.match_id);
        Ok(demos)
    }

    /// Lists selected demos on disk in match id order. A missing demo is an error
    /// unless `SOULAR_SKIP_MISSING_DEMOS=1` is set. An incorrect decoded size always fails.
    pub fn present_demos(&self, selection: DemoSelection) -> Result<Vec<CorpusDemo>, CorpusError> {
        self.present_demos_or(
            selection,
            &SelectedIds::from_environment()?,
            MissingDemos::from_environment(),
        )
    }

    /// The tracked demo on disk with the highest match id; `None` when no tracked
    /// demo is present. Missing demos are handled as in
    /// [`present_demos`](Self::present_demos).
    pub fn newest_tracked_demo(&self) -> Result<Option<AdmittedDemo>, CorpusError> {
        self.present_demos(DemoSelection::Tracked)?
            .pop()
            .map(AdmittedDemo::admit)
            .transpose()
    }

    /// The fixed reader regression replay, or `None` when it is not selected or
    /// present. Missing files follow [`present_demos`](Self::present_demos).
    pub fn regression_demo(&self) -> Result<Option<AdmittedDemo>, CorpusError> {
        self.selected_demo(REGRESSION_MATCH_ID)
    }

    /// Resolves a pinned fixture, honoring the same version, match and file
    /// requirements as the rest of the corpus. A removed manifest entry is an error.
    pub fn selected_demo(&self, match_id: MatchId) -> Result<Option<AdmittedDemo>, CorpusError> {
        let entry = self
            .manifest
            .demos
            .iter()
            .find(|entry| entry.match_id == match_id)
            .ok_or(CorpusError::MissingDemo { match_id })?;
        if !SelectedIds::from_environment()?.includes(entry) {
            return Ok(None);
        }
        self.resolve(*entry)?
            .require_present(MissingDemos::from_environment())?
            .map(AdmittedDemo::admit)
            .transpose()
    }

    fn present_demos_or(
        &self,
        selection: DemoSelection,
        selected_ids: &SelectedIds,
        missing_demos: MissingDemos,
    ) -> Result<Vec<CorpusDemo>, CorpusError> {
        self.demos_matching(|entry| {
            selected_ids.includes(entry)
                && (selection == DemoSelection::All
                    || entry.snapshot_tracking == SnapshotTracking::Tracked)
        })?
        .into_iter()
        .filter_map(|demo| demo.require_present(missing_demos).transpose())
        .collect()
    }

    fn resolve(&self, manifest_entry: ManifestEntry) -> Result<CorpusDemo, CorpusError> {
        let raw = self.demos_directory.join(manifest_entry.file_name());
        let archive = soular_replay_file::archive_path(&raw);
        let path = match archive.symlink_metadata() {
            Ok(_) => archive,
            Err(error) if error.kind() == io::ErrorKind::NotFound => raw,
            Err(source) => {
                return Err(CorpusError::DemoUnreadable {
                    path: archive,
                    source,
                });
            }
        };
        let status = match soular_replay_file::decoded_size(&path) {
            Ok(size_bytes) if size_bytes == manifest_entry.size_bytes => DemoStatus::Present,
            Ok(actual_size_bytes) => DemoStatus::SizeMismatch { actual_size_bytes },
            Err(error) if error.kind() == io::ErrorKind::NotFound && !path.is_symlink() => {
                DemoStatus::Missing
            }
            Err(source) => return Err(CorpusError::DemoUnreadable { path, source }),
        };
        Ok(CorpusDemo {
            manifest_entry,
            path,
            status,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DemoStatus {
    Present,
    Missing,
    SizeMismatch { actual_size_bytes: u64 },
}

impl DemoStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Present => "present",
            Self::Missing => "missing",
            Self::SizeMismatch { .. } => "size_mismatch",
        }
    }
}

impl fmt::Display for DemoStatus {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Present => formatter.write_str("present"),
            Self::Missing => formatter.write_str("missing"),
            Self::SizeMismatch { actual_size_bytes } => {
                write!(
                    formatter,
                    "{actual_size_bytes} bytes, not the manifest's size"
                )
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HashCheck {
    Match,
    Mismatch { actual_sha256: Sha256 },
}

impl HashCheck {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Match => "match",
            Self::Mismatch { .. } => "mismatch",
        }
    }
}

#[derive(Debug, Clone)]
pub struct CorpusDemo {
    pub manifest_entry: ManifestEntry,
    /// The actual file on disk, either a `.dem.zst` archive or a raw `.dem`.
    pub path: PathBuf,
    pub status: DemoStatus,
}

impl CorpusDemo {
    /// The logical demo name without the archive extension.
    pub fn file_name(&self) -> String {
        self.manifest_entry.file_name()
    }

    pub(crate) fn check_hash(&self) -> Result<HashCheck, CorpusError> {
        let read_error = |source| CorpusError::DemoUnreadable {
            path: self.path.clone(),
            source,
        };
        let reader = soular_replay_file::reader(&self.path).map_err(read_error)?;
        let (actual_sha256, actual_size_bytes) = Sha256::from_reader(reader).map_err(read_error)?;
        if actual_size_bytes != self.manifest_entry.size_bytes {
            return Err(CorpusError::MissingRequiredDemo {
                path: self.path.clone(),
                status: DemoStatus::SizeMismatch { actual_size_bytes },
            });
        }
        if actual_sha256 == self.manifest_entry.sha256 {
            Ok(HashCheck::Match)
        } else {
            Ok(HashCheck::Mismatch { actual_sha256 })
        }
    }

    fn require_present(self, missing_demos: MissingDemos) -> Result<Option<Self>, CorpusError> {
        match (self.status, missing_demos) {
            (DemoStatus::Present, _) => Ok(Some(self)),
            (DemoStatus::Missing, MissingDemos::Skip) => Ok(None),
            (DemoStatus::Missing, MissingDemos::Fail) | (DemoStatus::SizeMismatch { .. }, _) => {
                Err(CorpusError::MissingRequiredDemo {
                    path: self.path,
                    status: self.status,
                })
            }
        }
    }

    fn decoder_memory_bytes(&self) -> u64 {
        if soular_replay_file::is_archive(&self.path) {
            soular_replay_file::DECODER_MEMORY_BYTES
        } else {
            0
        }
    }

    fn memory_estimate_bytes(&self) -> u64 {
        self.manifest_entry
            .size_bytes
            .saturating_add(self.decoder_memory_bytes())
    }
}

/// A demo one test reads, admitted by the pool of the process until it is dropped,
/// so that the tests reading a demo at once stay within the job count and the
/// memory limit.
#[derive(Debug)]
pub struct AdmittedDemo {
    demo: CorpusDemo,
    _permit: Permit<'static>,
}

impl AdmittedDemo {
    fn admit(demo: CorpusDemo) -> Result<Self, CorpusError> {
        let permit = Pool::shared()?.acquire(demo.memory_estimate_bytes());
        Ok(Self {
            demo,
            _permit: permit,
        })
    }
}

impl std::ops::Deref for AdmittedDemo {
    type Target = CorpusDemo;

    fn deref(&self) -> &CorpusDemo {
        &self.demo
    }
}

#[derive(Debug, Default)]
struct SelectedIds {
    game_versions: Option<BTreeSet<u64>>,
    match_ids: Option<BTreeSet<u64>>,
}

impl SelectedIds {
    fn from_environment() -> Result<Self, CorpusError> {
        Ok(Self {
            game_versions: selection_ids(TEST_GAME_VERSIONS_VARIABLE)?,
            match_ids: selection_ids(TEST_MATCH_IDS_VARIABLE)?,
        })
    }

    fn includes(&self, entry: &ManifestEntry) -> bool {
        self.game_versions
            .as_ref()
            .is_none_or(|versions| versions.contains(&u64::from(entry.game_version.0)))
            && self
                .match_ids
                .as_ref()
                .is_none_or(|matches| matches.contains(&entry.match_id.0))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MissingDemos {
    Fail,
    Skip,
}

impl MissingDemos {
    fn from_environment() -> Self {
        if std::env::var(SKIP_MISSING_DEMOS_VARIABLE).is_ok_and(|value| value == "1") {
            Self::Skip
        } else {
            Self::Fail
        }
    }
}

/// Runs `check` on every demo through the pool of the process, each demo one task
/// estimated at its decoded size plus decoder memory. Results stay in input order. A
/// panic in a check is resumed in the caller.
pub fn in_parallel<Output: Send>(
    demos: &[CorpusDemo],
    check: impl Fn(&CorpusDemo) -> Output + Sync,
) -> Result<Vec<Output>, CorpusError> {
    Ok(Pool::shared()?.map(demos, CorpusDemo::memory_estimate_bytes, check))
}

/// Runs `check` as [`in_parallel`] does until one fails; the demos not yet started
/// are then skipped and the failure of the earliest demo that ran is returned.
pub fn try_in_parallel<Output: Send, Failure: Send + From<CorpusError>>(
    demos: &[CorpusDemo],
    check: impl Fn(&CorpusDemo) -> Result<Output, Failure> + Sync,
) -> Result<Vec<Output>, Failure> {
    Pool::shared().map_err(CorpusError::from)?.try_map(
        demos,
        CorpusDemo::memory_estimate_bytes,
        check,
    )
}

/// Checks the SHA-256 of every present demo on a pool held to `limits`, in the order of
/// `demos`. A demo that is missing or has the wrong size is not read and gets `None`, which
/// is neither a match nor a mismatch. The first read error is returned.
pub fn check_present_hashes(
    demos: &[CorpusDemo],
    limits: ResourceLimits,
) -> Result<Vec<Option<HashCheck>>, CorpusError> {
    Pool::new(limits).try_map(
        demos,
        |demo| Sha256::READ_BUFFER_SIZE_BYTES as u64 + demo.decoder_memory_bytes(),
        |demo| {
            (demo.status == DemoStatus::Present)
                .then(|| demo.check_hash())
                .transpose()
        },
    )
}

/// The root of the soular workspace, for tests and tools inside it: the crate's
/// directory without its last two components, so the path has no `..` (a tool that
/// compares paths, such as the schema builder's stub check, sees the real one).
pub fn workspace_root() -> PathBuf {
    let crate_directory = Path::new(env!("CARGO_MANIFEST_DIR"));
    crate_directory
        .ancestors()
        .nth(2)
        .unwrap_or(crate_directory)
        .to_path_buf()
}

/// The game installation: the directory `SOULAR_GAME_ROOT` names, a relative path being
/// relative to the working directory, or `game/` in the workspace.
pub fn game_root() -> PathBuf {
    game_root_from(std::env::var_os(GAME_ROOT_VARIABLE))
}

fn selection_ids(variable: &'static str) -> Result<Option<BTreeSet<u64>>, CorpusError> {
    match std::env::var(variable) {
        Ok(value) => parse_selection_ids(&value)
            .map(Some)
            .ok_or(CorpusError::InvalidSelection { variable }),
        Err(std::env::VarError::NotPresent) => Ok(None),
        Err(std::env::VarError::NotUnicode(_)) => Err(CorpusError::InvalidSelection { variable }),
    }
}

fn parse_selection_ids(value: &str) -> Option<BTreeSet<u64>> {
    value
        .split(',')
        .map(|part| part.trim().parse::<u64>().ok().filter(|value| *value > 0))
        .collect()
}

fn demos_directory(variable: Option<std::ffi::OsString>) -> PathBuf {
    variable.map_or_else(
        || workspace_root().join(DEFAULT_DEMOS_DIRECTORY),
        PathBuf::from,
    )
}

fn game_root_from(variable: Option<std::ffi::OsString>) -> PathBuf {
    variable.map_or_else(|| workspace_root().join("game"), PathBuf::from)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use soular_ids::GameVersion;
    use soular_test_support::{TemporaryDirectory, TestResult};

    use super::*;

    #[test]
    fn a_relative_game_root_is_relative_to_the_working_directory() {
        assert_eq!(
            game_root_from(Some("relative".into())),
            Path::new("relative")
        );
        assert!(game_root_from(None).ends_with("game"));
    }

    #[test]
    fn a_relative_demos_directory_is_relative_to_the_working_directory() {
        assert_eq!(
            demos_directory(Some("relative".into())),
            Path::new("relative")
        );
        assert_eq!(
            demos_directory(None),
            workspace_root().join(DEFAULT_DEMOS_DIRECTORY)
        );
    }

    #[test]
    fn the_workspace_root_has_no_parent_components() {
        let root = workspace_root();
        assert!(
            root.components()
                .all(|component| component != std::path::Component::ParentDir),
            "{}",
            root.display()
        );
        assert!(root.join("Cargo.toml").is_file(), "{}", root.display());
    }

    const DEMO_FILE_NAME: &str = "1.dem";

    fn empty_demo() -> ManifestEntry {
        ManifestEntry::from_content(MatchId(1), GameVersion(6821), b"")
    }

    fn manifest_of(manifest_entry: ManifestEntry) -> Manifest {
        Manifest {
            demos: vec![manifest_entry],
        }
    }

    fn archive(bytes: &[u8]) -> TestResult<Vec<u8>> {
        let mut encoded = Vec::new();
        soular_replay_file::compress(&mut encoded, bytes, bytes.len() as u64)?;
        Ok(encoded)
    }

    #[test]
    fn an_archive_is_selected_and_checked_against_the_uncompressed_demo() -> TestResult {
        let directory = TemporaryDirectory::new("corpus-archive")?;
        let bytes = [42; 4096];
        let entry = ManifestEntry::from_content(MatchId(1), GameVersion(6821), &bytes);
        let path = directory.path().join("1.dem.zst");
        std::fs::write(&path, archive(&bytes)?)?;
        let corpus = Corpus::new(manifest_of(entry), directory.path());
        let demos = corpus.present_demos_or(
            DemoSelection::All,
            &SelectedIds::default(),
            MissingDemos::Fail,
        )?;
        assert_eq!(demos.len(), 1);
        assert_eq!(demos[0].path, path);
        assert_eq!(demos[0].file_name(), DEMO_FILE_NAME);
        assert_eq!(
            check_present_hashes(&demos, ResourceLimits::from_environment()?)?,
            [Some(HashCheck::Match)]
        );
        assert!(!directory.path().join(DEMO_FILE_NAME).exists());
        Ok(())
    }

    #[test]
    fn a_wrong_archive_size_and_digest_each_report_the_decoded_value() -> TestResult {
        let directory = TemporaryDirectory::new("corpus-archive-identity")?;
        let entry = ManifestEntry::from_content(MatchId(1), GameVersion(6821), b"abc");
        let corpus = Corpus::new(manifest_of(entry), directory.path());
        let path = directory.path().join("1.dem.zst");
        std::fs::write(&path, archive(b"longer")?)?;
        assert_eq!(
            corpus.demos()?[0].status,
            DemoStatus::SizeMismatch {
                actual_size_bytes: 6
            }
        );
        let selected = corpus.present_demos_or(
            DemoSelection::All,
            &SelectedIds::default(),
            MissingDemos::Skip,
        );
        assert!(matches!(
            selected,
            Err(CorpusError::MissingRequiredDemo {
                status: DemoStatus::SizeMismatch { .. },
                ..
            })
        ));
        std::fs::write(&path, archive(b"xyz")?)?;
        let demo = &corpus.demos()?[0];
        assert_eq!(demo.status, DemoStatus::Present);
        assert_eq!(
            demo.check_hash()?,
            HashCheck::Mismatch {
                actual_sha256: Sha256::from_content(b"xyz")
            }
        );
        std::fs::write(&path, archive(b"changed")?)?;
        assert!(matches!(
            demo.check_hash(),
            Err(CorpusError::MissingRequiredDemo {
                status: DemoStatus::SizeMismatch {
                    actual_size_bytes: 7
                },
                ..
            })
        ));
        Ok(())
    }

    #[test]
    fn a_raw_demo_cannot_hide_a_bad_archive_header_or_checksum() -> TestResult {
        let directory = TemporaryDirectory::new("corpus-bad-archive")?;
        let bytes = b"original demo";
        let entry = ManifestEntry::from_content(MatchId(1), GameVersion(6821), bytes);
        let corpus = Corpus::new(manifest_of(entry), directory.path());
        std::fs::write(directory.path().join(DEMO_FILE_NAME), bytes)?;
        let archive_path = directory.path().join("1.dem.zst");
        std::fs::write(&archive_path, b"invalid header")?;
        let selected = corpus.present_demos_or(
            DemoSelection::All,
            &SelectedIds::default(),
            MissingDemos::Skip,
        );
        assert!(
            matches!(selected, Err(CorpusError::DemoUnreadable { path, .. }) if path == archive_path)
        );
        let mut encoded = archive(bytes)?;
        *encoded.last_mut().ok_or("missing archive checksum")? ^= 1;
        std::fs::write(&archive_path, encoded)?;
        let demos = corpus.demos()?;
        assert_eq!(demos[0].status, DemoStatus::Present);
        let hashes = check_present_hashes(&demos, ResourceLimits::from_environment()?);
        assert!(
            matches!(hashes, Err(CorpusError::DemoUnreadable { path, .. }) if path == archive_path)
        );
        Ok(())
    }

    #[test]
    fn a_match_filter_skips_unrelated_archive_headers() -> TestResult {
        let directory = TemporaryDirectory::new("corpus-archive-filter")?;
        let first = empty_demo();
        let second = ManifestEntry::from_content(MatchId(2), GameVersion(6821), b"other");
        let corpus = Corpus::new(
            Manifest {
                demos: vec![first, second],
            },
            directory.path(),
        );
        std::fs::write(directory.path().join(DEMO_FILE_NAME), b"")?;
        std::fs::write(directory.path().join("2.dem.zst"), b"invalid header")?;
        let ids = SelectedIds {
            match_ids: Some(BTreeSet::from([first.match_id.0])),
            ..SelectedIds::default()
        };
        let demos = corpus.present_demos_or(DemoSelection::All, &ids, MissingDemos::Fail)?;
        assert_eq!(demos.len(), 1);
        assert_eq!(demos[0].manifest_entry, first);
        Ok(())
    }

    #[test]
    fn a_missing_file_is_reported() -> TestResult {
        let directory = TemporaryDirectory::new("corpus-missing")?;
        let corpus = Corpus::new(manifest_of(empty_demo()), directory.path());
        assert_eq!(corpus.demos()?[0].status, DemoStatus::Missing);
        Ok(())
    }

    #[test]
    fn a_size_mismatch_is_reported() -> TestResult {
        let directory = TemporaryDirectory::new("corpus-size")?;
        std::fs::write(directory.path().join(DEMO_FILE_NAME), b"abc")?;
        let corpus = Corpus::new(
            manifest_of(ManifestEntry {
                size_bytes: 10,
                ..empty_demo()
            }),
            directory.path(),
        );
        assert_eq!(
            corpus.demos()?[0].status,
            DemoStatus::SizeMismatch {
                actual_size_bytes: 3
            }
        );
        Ok(())
    }

    #[test]
    fn a_missing_demo_fails_the_selection_unless_missing_demos_are_skipped() -> TestResult {
        let directory = TemporaryDirectory::new("corpus-missing-selection")?;
        let corpus = Corpus::new(manifest_of(empty_demo()), directory.path());
        assert!(matches!(
            corpus.present_demos_or(
                DemoSelection::All,
                &SelectedIds::default(),
                MissingDemos::Fail
            ),
            Err(CorpusError::MissingRequiredDemo {
                status: DemoStatus::Missing,
                ..
            })
        ));
        assert_eq!(
            corpus
                .present_demos_or(
                    DemoSelection::All,
                    &SelectedIds::default(),
                    MissingDemos::Skip
                )?
                .len(),
            0
        );
        std::fs::write(directory.path().join(DEMO_FILE_NAME), b"")?;
        assert_eq!(
            corpus
                .present_demos_or(
                    DemoSelection::All,
                    &SelectedIds::default(),
                    MissingDemos::Fail
                )?
                .len(),
            1
        );
        Ok(())
    }

    #[test]
    fn a_matching_hash_is_reported() -> TestResult {
        let directory = TemporaryDirectory::new("corpus-hash")?;
        std::fs::write(directory.path().join(DEMO_FILE_NAME), b"")?;
        let corpus = Corpus::new(manifest_of(empty_demo()), directory.path());
        let demo = &corpus.demos()?[0];
        assert_eq!(demo.status, DemoStatus::Present);
        assert_eq!(demo.check_hash()?, HashCheck::Match);
        Ok(())
    }

    #[test]
    fn a_different_hash_is_reported() -> TestResult {
        let directory = TemporaryDirectory::new("corpus-different")?;
        std::fs::write(directory.path().join(DEMO_FILE_NAME), b"")?;
        let corpus = Corpus::new(
            manifest_of(ManifestEntry {
                sha256: Sha256::from_bytes([0; 32]),
                ..empty_demo()
            }),
            directory.path(),
        );
        assert_eq!(
            corpus.demos()?[0].check_hash()?,
            HashCheck::Mismatch {
                actual_sha256: empty_demo().sha256
            }
        );
        Ok(())
    }

    #[test]
    fn a_failed_check_is_returned_with_the_name_of_its_demo() -> TestResult {
        let directory = TemporaryDirectory::new("corpus-failed-check")?;
        let corpus = Corpus::new(manifest_of(empty_demo()), directory.path());
        let result: TestResult<Vec<()>> = try_in_parallel(&corpus.demos()?, |demo| {
            Err(format!("{}: failed", demo.file_name()).into())
        });
        assert_eq!(
            result.map_err(|error| error.to_string()),
            Err("1.dem: failed".to_owned())
        );
        Ok(())
    }

    #[test]
    fn selections_reject_empty_invalid_and_zero_ids() {
        assert_eq!(
            parse_selection_ids("6821, 6861,6821"),
            Some(BTreeSet::from([6821, 6861]))
        );
        for value in [
            "",
            " ",
            "0",
            "-1",
            "6821,",
            "6821,no",
            "18446744073709551616",
        ] {
            assert_eq!(parse_selection_ids(value), None, "selection {value:?}");
        }
    }

    #[test]
    fn a_removed_regression_case_is_an_error() -> TestResult {
        let directory = TemporaryDirectory::new("corpus-regression")?;
        let corpus = Corpus::new(manifest_of(empty_demo()), directory.path());
        assert!(matches!(
            corpus.regression_demo(),
            Err(CorpusError::MissingDemo {
                match_id: REGRESSION_MATCH_ID
            })
        ));
        Ok(())
    }

    #[test]
    fn a_scan_keeps_the_order_of_the_demos_and_stays_within_the_job_count() -> TestResult {
        let demos = (1..=8_u64)
            .map(|match_id| {
                ManifestEntry::from_content(
                    MatchId(match_id),
                    GameVersion(6821),
                    &match_id.to_le_bytes(),
                )
            })
            .collect();
        let directory = TemporaryDirectory::new("corpus-parallel")?;
        let corpus = Corpus::new(Manifest { demos }, directory.path());
        let active_count = AtomicUsize::new(0);
        let peak_count = AtomicUsize::new(0);
        let match_ids = in_parallel(&corpus.demos()?, |demo| {
            let active = active_count.fetch_add(1, Ordering::SeqCst) + 1;
            peak_count.fetch_max(active, Ordering::SeqCst);
            std::thread::sleep(std::time::Duration::from_millis(1));
            active_count.fetch_sub(1, Ordering::SeqCst);
            demo.manifest_entry.match_id.0
        })?;
        assert_eq!(match_ids, (1..=8).collect::<Vec<u64>>());
        assert!(peak_count.load(Ordering::SeqCst) <= Pool::shared()?.limits().job_count.get());
        assert_eq!(active_count.load(Ordering::SeqCst), 0);
        Ok(())
    }
}
