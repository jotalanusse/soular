use std::fs::{self, File, Metadata, ReadDir};
use std::io::{self, Read as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::UNIX_EPOCH;

use sha2::{Digest as _, Sha256};

use soular_analysis::MatchStart;

use crate::database::watched::files::MatchSource;
use crate::library::model::ReplayFile;

const HASH_BUFFER_BYTES: usize = 128 * 1024;
const ENTRIES_PER_BATCH: usize = 256;
const REPLAYS_PER_BATCH: usize = 32;

impl ReplayFile {
    pub(crate) fn read(path: PathBuf) -> Option<Self> {
        path.to_str()?;
        let (size, modified) = signature(&path)?;
        Some(Self {
            sha256: None,
            path_key: Sha256::digest(path.as_os_str().as_encoded_bytes()).to_vec(),
            path,
            size_bytes: size,
            modified_ns: modified,
        })
    }

    pub(crate) fn hashed(mut self, canceled: &AtomicBool) -> io::Result<Option<Self>> {
        if !self.unchanged() || canceled.load(Ordering::Acquire) {
            return Ok(None);
        }
        let mut input = File::open(&self.path)?;
        let mut buffer = vec![0; HASH_BUFFER_BYTES];
        let mut digest = Sha256::new();
        while !canceled.load(Ordering::Relaxed) {
            let bytes = input.read(&mut buffer)?;
            if bytes == 0 {
                self.sha256 = Some(digest.finalize().into());
                return Ok(self.unchanged().then_some(self));
            }
            digest.update(&buffer[..bytes]);
        }
        Ok(None)
    }

    pub(crate) fn unchanged(&self) -> bool {
        signature(&self.path) == Some((self.size_bytes, self.modified_ns))
    }

    pub(super) fn matches(&self, source: &MatchSource) -> bool {
        MatchStart::open(&self.path)
            .ok()
            .flatten()
            .is_some_and(|identity| {
                identity.match_id.0.to_string() == source.valve_match_id
                    && i64::from(identity.game_version.0) == source.game_version
            })
    }
}

#[derive(Default)]
pub(super) struct Batch {
    pub(super) files: Vec<ReplayFile>,
    pub(super) unreadable: usize,
    pub(super) is_done: bool,
}

pub(super) struct Scan {
    entries: ReadDir,
}

impl Scan {
    pub(super) fn open(directory: &Path) -> io::Result<Self> {
        let metadata = directory.symlink_metadata()?;
        if !metadata.is_dir() || is_link(&metadata) {
            return Err(io::ErrorKind::NotADirectory.into());
        }
        Ok(Self {
            entries: fs::read_dir(directory)?,
        })
    }

    pub(super) fn next_batch(&mut self, canceled: &AtomicBool) -> Batch {
        let mut batch = Batch::default();
        for _ in 0..ENTRIES_PER_BATCH {
            if canceled.load(Ordering::Relaxed) {
                return Batch {
                    is_done: true,
                    ..Batch::default()
                };
            }
            let Some(entry) = self.entries.next() else {
                batch.is_done = true;
                break;
            };
            let Ok(entry) = entry else {
                batch.unreadable += 1;
                continue;
            };
            let Ok(kind) = entry.file_type() else {
                batch.unreadable += 1;
                continue;
            };
            if !kind.is_file() {
                continue;
            }
            let path = entry.path();
            if !soular_replay_file::is_replay(&path) {
                continue;
            }
            let Some(file) = ReplayFile::read(path) else {
                batch.unreadable += 1;
                continue;
            };
            if file.size_bytes > 0 {
                batch.files.push(file);
                if batch.files.len() == REPLAYS_PER_BATCH {
                    break;
                }
            }
        }
        batch
    }
}

fn signature(path: &Path) -> Option<(i64, i64)> {
    let metadata = path.symlink_metadata().ok()?;
    if !metadata.is_file() || is_link(&metadata) {
        return None;
    }
    let modified = metadata.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
    Some((
        i64::try_from(metadata.len()).ok()?,
        i64::try_from(modified.as_nanos()).ok()?,
    ))
}

#[cfg(windows)]
fn is_link(metadata: &Metadata) -> bool {
    use std::os::windows::fs::MetadataExt as _;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

#[cfg(not(windows))]
fn is_link(metadata: &Metadata) -> bool {
    metadata.is_symlink()
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;
    use std::sync::atomic::AtomicBool;

    use soular_test_support::TestResult;

    use super::{ENTRIES_PER_BATCH, REPLAYS_PER_BATCH, ReplayFile, Scan};

    fn files(path: &Path) -> TestResult<Vec<ReplayFile>> {
        let mut scan = Scan::open(path)?;
        let mut files = Vec::new();
        loop {
            let batch = scan.next_batch(&AtomicBool::new(false));
            assert_eq!(batch.unreadable, 0);
            assert!(batch.files.len() <= REPLAYS_PER_BATCH);
            files.extend(batch.files);
            if batch.is_done {
                return Ok(files);
            }
        }
    }

    #[test]
    fn only_non_empty_replays_directly_in_each_watched_directory_are_candidates() -> TestResult {
        let root = tempfile::tempdir()?;
        let nested = root.path().join("one/two");
        fs::create_dir_all(&nested)?;
        let raw = root.path().join("game.dem");
        let archive = nested.join("game.DEM.ZST");
        fs::write(&raw, [1])?;
        fs::write(&archive, [2, 3])?;
        fs::write(nested.join("empty.dem"), [])?;
        for name in [
            "game.dem.partial",
            "game.dem.bz2",
            "unrelated.zst",
            "game.txt",
        ] {
            fs::write(nested.join(name), [4])?;
        }
        fs::create_dir(root.path().join("directory.dem"))?;
        let direct = files(root.path())?;
        let child = files(&nested)?;
        assert_eq!(direct.len(), 1);
        assert_eq!(child.len(), 1);
        assert_eq!(direct[0].path, raw);
        assert_eq!(child[0].path, archive);
        assert_ne!(direct[0].path_key, child[0].path_key);
        assert!(direct[0].unchanged());
        assert!(child[0].unchanged());
        fs::write(&raw, [1, 2])?;
        fs::remove_file(&archive)?;
        assert!(!direct[0].unchanged());
        assert!(!child[0].unchanged());
        let again = files(root.path())?;
        assert_eq!(again[0].path_key, direct[0].path_key);
        assert_ne!(again[0].size_bytes, direct[0].size_bytes);
        Ok(())
    }

    #[test]
    fn a_filename_hint_requires_both_the_replayed_match_and_game_version() -> TestResult {
        use super::MatchSource;
        use soular_corpus::Corpus;

        let Some(demo) = Corpus::open_workspace()?.regression_demo()? else {
            return Ok(());
        };
        let file = ReplayFile::read(demo.path.canonicalize()?).ok_or("missing replay")?;
        let mut source = MatchSource {
            match_id: "stored-match".to_owned(),
            valve_match_id: demo.manifest_entry.match_id.0.to_string(),
            game_version: i64::from(demo.manifest_entry.game_version.0),
        };
        assert!(file.matches(&source));
        source.game_version += 1;
        assert!(!file.matches(&source));
        source.game_version -= 1;
        source.valve_match_id = "0".to_owned();
        assert!(!file.matches(&source));
        Ok(())
    }

    #[test]
    fn a_same_size_rewrite_changes_the_signature() -> TestResult {
        let root = tempfile::tempdir()?;
        let path = root.path().join("game.dem");
        fs::write(&path, [1])?;
        let before = files(root.path())?.pop().ok_or("missing replay")?;
        fs::write(&path, [2])?;
        fs::File::options()
            .write(true)
            .open(&path)?
            .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_600_000_000))?;
        assert!(!before.unchanged());
        let after = files(root.path())?.pop().ok_or("missing replay")?;
        assert_eq!(before.size_bytes, after.size_bytes);
        assert_eq!(before.path_key, after.path_key);
        assert_ne!(before.modified_ns, after.modified_ns);
        Ok(())
    }

    #[test]
    fn batches_limit_entries_and_replays_and_stop_on_cancellation() -> TestResult {
        let root = tempfile::tempdir()?;
        for index in 0..ENTRIES_PER_BATCH * 4 {
            fs::create_dir(root.path().join(index.to_string()))?;
        }
        let mut scan = Scan::open(root.path())?;
        let first = scan.next_batch(&AtomicBool::new(false));
        assert!(!first.is_done);
        assert_eq!(first.files.len(), 0);
        let canceled = scan.next_batch(&AtomicBool::new(true));
        assert!(canceled.is_done);
        assert_eq!(canceled.files.len(), 0);
        let replay_count = REPLAYS_PER_BATCH * 2 + 1;
        for index in 0..replay_count {
            fs::write(root.path().join(format!("{index}.dem")), [1])?;
        }
        let mut found = files(root.path())?;
        assert_eq!(found.len(), replay_count);
        found.sort_by(|a, b| a.path.cmp(&b.path));
        found.dedup();
        assert_eq!(found.len(), replay_count);
        Ok(())
    }

    #[test]
    fn missing_roots_report_an_error_and_recover_on_the_next_scan() -> TestResult {
        let root = tempfile::tempdir()?;
        let directory = root.path().join("replays");
        assert!(
            matches!(Scan::open(&directory), Err(error) if error.kind() == std::io::ErrorKind::NotFound)
        );
        fs::create_dir(&directory)?;
        fs::write(directory.join("new.dem"), [1])?;
        assert_eq!(files(&directory)?.len(), 1);
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn linked_directories_and_linked_replay_files_are_never_followed() -> TestResult {
        use std::os::unix::fs::symlink;
        let root = tempfile::tempdir()?;
        let directory = root.path().join("watched");
        fs::create_dir(&directory)?;
        let outside = root.path().join("outside.dem");
        fs::write(&outside, [1])?;
        symlink(&outside, directory.join("alias.dem"))?;
        symlink(root.path(), directory.join("loop"))?;
        symlink(&directory, root.path().join("alias"))?;
        fs::write(directory.join("inside.dem"), [1])?;
        assert_eq!(files(&directory)?.len(), 1);
        assert!(Scan::open(&root.path().join("alias")).is_err());
        Ok(())
    }
}
