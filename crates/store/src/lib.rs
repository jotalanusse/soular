use std::fmt;
use std::fs::{File, TryLockError};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use tempfile::NamedTempFile;

use soular_ids::{GameVersion, Sha256};

const PARTIAL_SUFFIX: &str = ".partial";
pub const LOCK_FILE_NAME: &str = ".lock";
const STORES_DIRECTORY: &str = "stores";
const VERSIONS_DIRECTORY: &str = "versions";
const DEFINITIONS_DIRECTORY: &str = "definitions";
const LIBRARIES_DIRECTORY: &str = "libraries";
const ASSETS_DIRECTORY: &str = "assets";
const PACKAGES_DIRECTORY: &str = "packages";
const MEMBERS_DIRECTORY: &str = "members";
const PRESENTATION_DIRECTORY: &str = "presentation";
const CATALOG_DIRECTORY: &str = "catalog";

#[derive(Debug, Clone, Copy)]
pub enum ManifestKind {
    Assets,
    Artwork,
    Libraries,
    Definitions,
}

impl ManifestKind {
    pub fn file_name(self) -> &'static str {
        match self {
            Self::Assets => "assets.json",
            Self::Artwork => "artwork.json",
            Self::Libraries => "libraries.json",
            Self::Definitions => "definitions.json",
        }
    }
}

#[derive(Debug)]
pub struct InvalidObjectName(String);

impl fmt::Display for InvalidObjectName {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "invalid store object name {:?}", self.0)
    }
}

impl std::error::Error for InvalidObjectName {}

#[derive(Debug, thiserror::Error)]
pub enum ReadError {
    #[error("{path} is missing")]
    MissingFile { path: PathBuf },
    #[error("cannot read {path}")]
    FileUnreadable { path: PathBuf, source: io::Error },
    #[error("{path} should be {expected_size_bytes} bytes, but is {found_size_bytes}")]
    SizeMismatch {
        path: PathBuf,
        expected_size_bytes: u64,
        found_size_bytes: u64,
    },
    #[error("{path} should have SHA-256 {expected}, but has {found}")]
    Sha256Mismatch {
        path: PathBuf,
        expected: Sha256,
        found: Sha256,
    },
}

#[derive(Debug, thiserror::Error)]
pub enum WriteError {
    #[error("cannot write {path}")]
    FileUnwritable { path: PathBuf, source: io::Error },
    #[error("cannot read {path}")]
    FileUnreadable { path: PathBuf, source: io::Error },
    #[error("{path} already holds other bytes, with SHA-256 {found} instead of {expected}")]
    Sha256Mismatch {
        path: PathBuf,
        expected: Sha256,
        found: Sha256,
    },
}

/// A partial file in a store directory, filled through [`Write`] before its name is
/// known, as when the name is the SHA-256 of what is written. Dropped before
/// [`store`](Self::store), it is removed.
#[derive(Debug)]
pub struct PartialFile {
    file: NamedTempFile,
}

impl PartialFile {
    pub fn create(directory: &Path) -> Result<Self, WriteError> {
        let unwritable = |source| WriteError::FileUnwritable {
            path: directory.to_path_buf(),
            source,
        };
        std::fs::create_dir_all(directory).map_err(unwritable)?;
        let file = tempfile::Builder::new()
            .suffix(PARTIAL_SUFFIX)
            .tempfile_in(directory)
            .map_err(unwritable)?;
        Ok(Self { file })
    }

    /// Stores the file at `path`, in the directory it was created in, as
    /// [`write_once`] does: synced, made read-only, named only while the name is free,
    /// then the directory synced. Whether it took the name; `false` when a file holds
    /// it already, which the caller checks.
    pub fn store(self, path: &Path) -> Result<bool, WriteError> {
        let unwritable = |source| WriteError::FileUnwritable {
            path: path.to_path_buf(),
            source,
        };
        let file = self.file.as_file();
        file.sync_all().map_err(unwritable)?;
        let mut permissions = file.metadata().map_err(unwritable)?.permissions();
        permissions.set_readonly(true);
        file.set_permissions(permissions).map_err(unwritable)?;
        match self.file.persist_noclobber(path) {
            Ok(_) => sync_directory(path).map(|()| true),
            Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => Ok(false),
            Err(error) => Err(unwritable(error.error)),
        }
    }
}

impl Write for PartialFile {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.file.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

/// The `stores/` directory: the manifests of every game version and the definitions,
/// library and asset stores they name. Every path of the layout comes from here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stores {
    root: PathBuf,
}

impl Stores {
    /// The stores at `root`, such as a temporary directory of a test.
    pub fn new(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
        }
    }

    /// The `stores/` directory of the workspace at `workspace_root`.
    pub fn in_workspace(workspace_root: &Path) -> Self {
        Self {
            root: workspace_root.join(STORES_DIRECTORY),
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The directory of every game version's manifests.
    pub fn versions(&self) -> PathBuf {
        self.root.join(VERSIONS_DIRECTORY)
    }

    pub fn manifest(&self, game_version: GameVersion, kind: ManifestKind) -> PathBuf {
        self.versions()
            .join(game_version.to_string())
            .join(kind.file_name())
    }

    /// Every manifest of `kind`, in game version order; empty when there is no versions
    /// directory. A version directory not named by its game version is an
    /// [`io::ErrorKind::InvalidData`] error.
    pub fn manifests(&self, kind: ManifestKind) -> io::Result<Vec<(GameVersion, PathBuf)>> {
        let directory = match self.versions().read_dir() {
            Ok(directory) => directory,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error),
        };
        let mut manifests = Vec::new();
        for entry in directory {
            let entry = entry?;
            let path = entry.path().join(kind.file_name());
            if !path.is_file() {
                continue;
            }
            let file_name = entry.file_name();
            let game_version = file_name
                .to_str()
                .and_then(|name| name.parse::<u32>().ok())
                .map(GameVersion)
                .filter(|game_version| {
                    game_version.0 != 0 && file_name == game_version.to_string().as_str()
                })
                .ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("invalid version directory {}", entry.path().display()),
                    )
                })?;
            manifests.push((game_version, path));
        }
        manifests.sort_by_key(|(game_version, _)| *game_version);
        Ok(manifests)
    }

    /// The game data store: replay and gameplay definitions, tracked in Git.
    pub fn definitions(&self) -> PathBuf {
        self.root.join(DEFINITIONS_DIRECTORY)
    }

    /// The converted images and catalogs embedded in the desktop app.
    pub fn desktop_artwork(&self) -> PathBuf {
        self.root.join("desktop-artwork")
    }

    /// The library store: the game libraries of every archived version.
    pub fn libraries(&self) -> PathBuf {
        self.root.join(LIBRARIES_DIRECTORY)
    }

    /// The asset store: the raw packages, extracted members and what is built from them.
    pub fn assets(&self) -> PathBuf {
        self.root.join(ASSETS_DIRECTORY)
    }

    /// The raw packages of the asset store, under their depot paths.
    pub fn asset_packages(&self) -> PathBuf {
        self.assets().join(PACKAGES_DIRECTORY)
    }

    /// The resources extracted from the packages, under their member paths.
    pub fn asset_members(&self) -> PathBuf {
        self.assets().join(MEMBERS_DIRECTORY)
    }

    /// The presentation packages and artwork bindings of the asset store.
    pub fn presentation(&self) -> PathBuf {
        self.assets().join(PRESENTATION_DIRECTORY)
    }

    /// The gameplay catalog extracted from the asset store.
    pub fn catalog(&self) -> PathBuf {
        self.assets().join(CATALOG_DIRECTORY)
    }

    /// Takes the lock of every store, which a command that writes into one holds until
    /// it ends; waits while another process holds it.
    pub fn lock(&self) -> Result<File, WriteError> {
        lock(&self.root)
    }
}

pub fn object_directory(root: &Path, name: &str) -> Result<PathBuf, InvalidObjectName> {
    if name.split('/').any(|part| {
        !matches!(
            Path::new(part).components().next(),
            Some(std::path::Component::Normal(_))
        ) || part.contains('\\')
    }) {
        return Err(InvalidObjectName(name.to_owned()));
    }
    Ok(root.join(name))
}

pub fn object_path(root: &Path, name: &str, sha256: Sha256) -> Result<PathBuf, InvalidObjectName> {
    Ok(object_directory(root, name)?.join(sha256.to_string()))
}

/// Takes the lock file of `directory`, waiting while another process holds it, and
/// keeps it until the file is dropped.
#[expect(
    clippy::print_stderr,
    reason = "a wait for another process's lock shows on the terminal, as Cargo shows its own"
)]
pub fn lock(directory: &Path) -> Result<File, WriteError> {
    let path = directory.join(LOCK_FILE_NAME);
    let unwritable = |source| WriteError::FileUnwritable {
        path: path.clone(),
        source,
    };
    std::fs::create_dir_all(directory).map_err(unwritable)?;
    let file = File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
        .map_err(unwritable)?;
    match file.try_lock() {
        Ok(()) => return Ok(file),
        Err(TryLockError::WouldBlock) => {
            eprintln!("Blocking waiting for file lock on {}", directory.display());
        }
        Err(TryLockError::Error(error)) => return Err(unwritable(error)),
    }
    file.lock().map_err(unwritable)?;
    Ok(file)
}

pub fn files(directory: &Path) -> io::Result<Vec<PathBuf>> {
    if !directory.is_dir() {
        return Ok(Vec::new());
    }
    let mut paths = Vec::new();
    let mut pending = vec![directory.to_path_buf()];
    while let Some(directory) = pending.pop() {
        for entry in directory.read_dir()? {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                pending.push(entry.path());
            } else {
                paths.push(entry.path());
            }
        }
    }
    paths.sort();
    Ok(paths)
}

pub fn object_digest(path: &Path) -> Option<Sha256> {
    Sha256::parse(path.file_name()?.to_str()?)
}

/// Reads the file at `path` and checks its size, when `size_bytes` is given, and its
/// SHA-256. With a size, a file of another size is refused before it is read, and no
/// more than one byte past the size is read.
pub fn read_verified(
    path: &Path,
    sha256: Sha256,
    size_bytes: Option<u64>,
) -> Result<Vec<u8>, ReadError> {
    let unreadable = |source| read_error(path, source);
    let file = File::open(path).map_err(unreadable)?;
    let mut bytes = Vec::new();
    match size_bytes {
        Some(expected_size_bytes) => {
            let found_size_bytes = file.metadata().map_err(unreadable)?.len();
            check_size(path, expected_size_bytes, found_size_bytes)?;
            file.take(expected_size_bytes + 1).read_to_end(&mut bytes)
        }
        None => (&file).read_to_end(&mut bytes),
    }
    .map_err(unreadable)?;
    check_read(
        path,
        sha256,
        size_bytes,
        Sha256::from_content(&bytes),
        bytes.len() as u64,
    )?;
    Ok(bytes)
}

/// Checks the file at `path` like [`read_verified`], reading it in pieces, for a file
/// too large to hold in memory.
pub fn verify_file(path: &Path, sha256: Sha256, size_bytes: Option<u64>) -> Result<(), ReadError> {
    let (found, found_size_bytes) = File::open(path)
        .and_then(Sha256::from_reader)
        .map_err(|source| read_error(path, source))?;
    check_read(path, sha256, size_bytes, found, found_size_bytes)
}

/// Stores `bytes` at `path` unless a file is there: written whole to a partial file in
/// the same directory, synced, made read-only and given the name only while it is
/// free, then the directory synced, so neither a killed process nor a stopped machine
/// leaves a wrong file under the name. Whether this call wrote the file; `false` when
/// the file there holds the same bytes, an error when it holds others.
pub fn write_once(path: &Path, bytes: &[u8]) -> Result<bool, WriteError> {
    if path.exists() {
        return check_existing(path, bytes).map(|()| false);
    }
    let mut partial = PartialFile::create(parent_directory(path))?;
    partial
        .write_all(bytes)
        .map_err(|source| WriteError::FileUnwritable {
            path: path.to_path_buf(),
            source,
        })?;
    if partial.store(path)? {
        Ok(true)
    } else {
        check_existing(path, bytes).map(|()| false)
    }
}

/// Writes `bytes` to `path`, replacing the file there, through a partial file like
/// [`write_once`]; the file stays writable. Writes nothing when the file holds these
/// bytes already.
pub fn replace(path: &Path, bytes: &[u8]) -> Result<(), WriteError> {
    if std::fs::read(path).is_ok_and(|current| current == bytes) {
        return Ok(());
    }
    let mut partial = PartialFile::create(parent_directory(path))?;
    let unwritable = |source| WriteError::FileUnwritable {
        path: path.to_path_buf(),
        source,
    };
    partial
        .write_all(bytes)
        .and_then(|()| partial.file.as_file().sync_all())
        .map_err(unwritable)?;
    partial
        .file
        .persist(path)
        .map_err(|error| unwritable(error.error))?;
    sync_directory(path)
}

/// Whether `path` is a partial file: what an interrupted write of any store leaves.
pub fn is_partial(path: &Path) -> bool {
    path.as_os_str()
        .as_encoded_bytes()
        .ends_with(PARTIAL_SUFFIX.as_bytes())
}

/// Every partial file below `directory`, sorted; empty when there is no directory.
pub fn partial_files(directory: &Path) -> io::Result<Vec<PathBuf>> {
    let mut paths = files(directory)?;
    paths.retain(|path| is_partial(path));
    Ok(paths)
}

/// Removes a stored file, which [`write_once`] left read-only.
pub fn remove_object(path: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        let mut permissions = std::fs::metadata(path)?.permissions();
        #[expect(
            clippy::permissions_set_readonly_false,
            reason = "Windows removes no read-only file, and this one is removed next"
        )]
        permissions.set_readonly(false);
        std::fs::set_permissions(path, permissions)?;
    }
    std::fs::remove_file(path)
}

/// Copies the stored file at `from` to `to` as a working copy: writable whatever the
/// stored file's permissions, and replacing a file an earlier copy left at `to`,
/// read-only or a link to the stored file, without writing through it.
pub fn copy_out(from: &Path, to: &Path) -> io::Result<u64> {
    if let Err(error) = remove_object(to)
        && error.kind() != io::ErrorKind::NotFound
    {
        return Err(error);
    }
    io::copy(&mut File::open(from)?, &mut File::create(to)?)
}

fn read_error(path: &Path, source: io::Error) -> ReadError {
    if source.kind() == io::ErrorKind::NotFound {
        ReadError::MissingFile {
            path: path.to_path_buf(),
        }
    } else {
        ReadError::FileUnreadable {
            path: path.to_path_buf(),
            source,
        }
    }
}

fn check_read(
    path: &Path,
    expected: Sha256,
    expected_size_bytes: Option<u64>,
    found: Sha256,
    found_size_bytes: u64,
) -> Result<(), ReadError> {
    if let Some(expected_size_bytes) = expected_size_bytes {
        check_size(path, expected_size_bytes, found_size_bytes)?;
    }
    if found != expected {
        return Err(ReadError::Sha256Mismatch {
            path: path.to_path_buf(),
            expected,
            found,
        });
    }
    Ok(())
}

fn check_size(
    path: &Path,
    expected_size_bytes: u64,
    found_size_bytes: u64,
) -> Result<(), ReadError> {
    if expected_size_bytes == found_size_bytes {
        return Ok(());
    }
    Err(ReadError::SizeMismatch {
        path: path.to_path_buf(),
        expected_size_bytes,
        found_size_bytes,
    })
}

fn check_existing(path: &Path, bytes: &[u8]) -> Result<(), WriteError> {
    let existing = std::fs::read(path).map_err(|source| WriteError::FileUnreadable {
        path: path.to_path_buf(),
        source,
    })?;
    if existing == bytes {
        return Ok(());
    }
    Err(WriteError::Sha256Mismatch {
        path: path.to_path_buf(),
        expected: Sha256::from_content(bytes),
        found: Sha256::from_content(&existing),
    })
}

fn sync_directory(path: &Path) -> Result<(), WriteError> {
    let directory = parent_directory(path);
    sync_directory_entries(directory).map_err(|source| WriteError::FileUnwritable {
        path: directory.to_path_buf(),
        source,
    })
}

#[cfg(unix)]
fn sync_directory_entries(directory: &Path) -> io::Result<()> {
    File::open(directory)?.sync_all()
}

#[cfg(not(unix))]
#[expect(
    clippy::unnecessary_wraps,
    reason = "the Unix function of the same name can fail"
)]
fn sync_directory_entries(_directory: &Path) -> io::Result<()> {
    Ok(())
}

fn parent_directory(path: &Path) -> &Path {
    path.parent()
        .filter(|directory| !directory.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::time::Duration;

    use soular_test_support::{TemporaryDirectory, TestResult};

    use super::*;

    fn write_manifest(
        root: &Path,
        directory_name: &str,
        kind: ManifestKind,
    ) -> TestResult<PathBuf> {
        let directory = Stores::new(root).versions().join(directory_name);
        std::fs::create_dir_all(&directory)?;
        let path = directory.join(kind.file_name());
        std::fs::write(&path, b"{}\n")?;
        Ok(path)
    }

    #[test]
    fn object_names_of_normal_parts_are_accepted() -> TestResult {
        let root = Path::new("assets");
        for name in [
            "icon.vtex_c",
            "icons/Hero Portrait.vtex_c",
            "heroes/abilities/ability.json",
            "..hidden",
            "icons/.hidden",
        ] {
            assert_eq!(object_directory(root, name)?, root.join(name), "{name}");
        }
        Ok(())
    }

    #[test]
    fn object_names_that_could_leave_their_directory_are_refused() {
        let root = Path::new("assets");
        for name in [
            "",
            ".",
            "..",
            "../icon.vtex_c",
            "icons/../../icon.vtex_c",
            "icons/./icon.vtex_c",
            "/icon.vtex_c",
            "/etc/passwd",
            "icons/",
            "icons//icon.vtex_c",
            "icons\\icon.vtex_c",
            "..\\icon.vtex_c",
        ] {
            assert!(
                object_directory(root, name).is_err(),
                "{name:?} was accepted"
            );
        }
    }

    #[test]
    fn manifests_are_found_in_build_order_and_other_entries_are_skipped() -> TestResult {
        let scratch = TemporaryDirectory::new("store-manifests")?;
        let root = &scratch.path();
        let expected = vec![
            (
                GameVersion(6711),
                write_manifest(root, "6711", ManifestKind::Definitions)?,
            ),
            (
                GameVersion(6821),
                write_manifest(root, "6821", ManifestKind::Definitions)?,
            ),
            (
                GameVersion(10_000),
                write_manifest(root, "10000", ManifestKind::Definitions)?,
            ),
        ];
        write_manifest(root, "6900", ManifestKind::Libraries)?;
        std::fs::create_dir_all(root.join("versions/notes"))?;
        std::fs::write(root.join("versions/README.md"), b"")?;
        assert_eq!(
            Stores::new(root).manifests(ManifestKind::Definitions)?,
            expected
        );
        Ok(())
    }

    #[test]
    fn a_store_without_a_versions_directory_has_no_manifests() -> TestResult {
        let scratch = TemporaryDirectory::new("store-no-versions")?;
        assert_eq!(
            Stores::new(scratch.path()).manifests(ManifestKind::Assets)?,
            []
        );
        Ok(())
    }

    #[test]
    fn a_manifest_in_a_directory_not_named_by_its_game_version_is_refused() -> TestResult {
        for directory_name in ["06821", "+6821", "0", "6821a", "build-6821", "99999999999"] {
            let scratch = TemporaryDirectory::new("store-invalid-build")?;
            write_manifest(scratch.path(), "6821", ManifestKind::Definitions)?;
            write_manifest(scratch.path(), directory_name, ManifestKind::Definitions)?;
            let error = Stores::new(scratch.path())
                .manifests(ManifestKind::Definitions)
                .err()
                .ok_or_else(|| format!("{directory_name}: the manifest was accepted"))?;
            assert_eq!(error.kind(), io::ErrorKind::InvalidData, "{directory_name}");
        }
        Ok(())
    }

    #[test]
    fn every_path_of_the_layout_is_the_documented_one() {
        let workspace = Path::new("workspace");
        let stores = Stores::in_workspace(workspace);
        let root = workspace.join("stores");
        assert_eq!(stores, Stores::new(&root));
        assert_eq!(stores.root(), root);
        assert_eq!(
            stores.manifest(GameVersion(6864), ManifestKind::Assets),
            root.join("versions/6864/assets.json")
        );
        for (path, expected) in [
            (stores.versions(), "versions"),
            (stores.definitions(), "definitions"),
            (stores.libraries(), "libraries"),
            (stores.assets(), "assets"),
            (stores.asset_packages(), "assets/packages"),
            (stores.asset_members(), "assets/members"),
            (stores.presentation(), "assets/presentation"),
            (stores.catalog(), "assets/catalog"),
        ] {
            assert_eq!(path, root.join(expected), "{expected}");
        }
    }

    #[test]
    fn a_second_lock_waits_until_the_first_is_released() -> TestResult {
        let scratch = TemporaryDirectory::new("store-lock")?;
        let root = scratch.path().join("store");
        let first = lock(&root)?;
        let (sender, receiver) = mpsc::channel();
        let waiting_root = root.clone();
        let waiter = std::thread::spawn(move || {
            let second = lock(&waiting_root);
            let _ = sender.send(second.is_ok());
            second
        });
        assert_eq!(
            receiver.recv_timeout(Duration::from_millis(200)),
            Err(mpsc::RecvTimeoutError::Timeout),
            "the second lock did not wait for the first"
        );
        drop(first);
        assert_eq!(receiver.recv_timeout(Duration::from_secs(10)), Ok(true));
        waiter.join().map_err(|_| "the waiting thread panicked")??;
        Ok(())
    }

    #[test]
    fn a_lock_that_cannot_be_taken_names_its_lock_file() -> TestResult {
        let scratch = TemporaryDirectory::new("store-lock-unwritable")?;
        let file = scratch.path().join("file");
        std::fs::write(&file, b"")?;
        let directory = file.join("store");
        assert!(matches!(
            lock(&directory),
            Err(WriteError::FileUnwritable { path, .. }) if path == directory.join(LOCK_FILE_NAME)
        ));
        Ok(())
    }

    #[test]
    fn a_stored_object_is_read_only_after_it_is_written_once() -> TestResult {
        let scratch = TemporaryDirectory::new("store-write-once")?;
        let path = scratch.path().join("icons/icon.vtex_c/digest");
        assert!(write_once(&path, b"icon")?);
        assert!(!write_once(&path, b"icon")?);
        assert_eq!(std::fs::read(&path)?, b"icon");
        assert!(std::fs::metadata(&path)?.permissions().readonly());
        assert_eq!(files(scratch.path())?, std::slice::from_ref(&path));
        remove_object(&path)?;
        assert!(!path.exists());
        Ok(())
    }

    #[test]
    fn other_bytes_under_a_stored_name_are_refused_and_the_first_file_stays() -> TestResult {
        let scratch = TemporaryDirectory::new("store-write-once-other")?;
        let path = scratch.path().join("object");
        write_once(&path, b"first")?;
        let error = write_once(&path, b"second")
            .err()
            .ok_or("the other bytes were written")?;
        assert!(
            matches!(
                &error,
                WriteError::Sha256Mismatch { path: found, expected, .. }
                    if *found == path && *expected == Sha256::from_content(b"second")
            ),
            "{error:?}"
        );
        assert_eq!(std::fs::read(&path)?, b"first");
        assert_eq!(files(scratch.path())?, [path]);
        Ok(())
    }

    #[test]
    fn a_replaced_file_holds_the_new_bytes_and_stays_writable() -> TestResult {
        let scratch = TemporaryDirectory::new("store-replace")?;
        let path = scratch.path().join("versions/1/definitions.json");
        replace(&path, b"first")?;
        replace(&path, b"second")?;
        assert_eq!(std::fs::read(&path)?, b"second");
        assert!(!std::fs::metadata(&path)?.permissions().readonly());
        assert_eq!(files(scratch.path())?, [path]);
        Ok(())
    }

    #[test]
    fn a_copy_out_is_writable_and_replaces_an_earlier_copy_without_writing_through_it() -> TestResult
    {
        let scratch = TemporaryDirectory::new("store-copy-out")?;
        let object = scratch.path().join("object");
        write_once(&object, b"object")?;
        let copy = scratch.path().join("copy");
        std::fs::hard_link(&object, &copy)?;
        copy_out(&object, &copy)?;
        copy_out(&object, &copy)?;
        assert_eq!(std::fs::read(&copy)?, b"object");
        assert!(!std::fs::metadata(&copy)?.permissions().readonly());
        std::fs::write(&copy, b"edited")?;
        assert_eq!(std::fs::read(&object)?, b"object");
        Ok(())
    }

    #[test]
    fn a_verified_read_tells_a_missing_file_a_wrong_size_and_a_wrong_sha256_apart() -> TestResult {
        let scratch = TemporaryDirectory::new("store-read-verified")?;
        let path = scratch.path().join("object");
        let sha256 = Sha256::from_content(b"object");
        let missing = read_verified(&path, sha256, None);
        assert!(
            matches!(missing, Err(ReadError::MissingFile { .. })),
            "{missing:?}"
        );
        std::fs::write(&path, b"object")?;
        assert_eq!(read_verified(&path, sha256, None)?, b"object");
        assert_eq!(read_verified(&path, sha256, Some(6))?, b"object");
        let size = read_verified(&path, sha256, Some(7));
        assert!(
            matches!(
                size,
                Err(ReadError::SizeMismatch {
                    expected_size_bytes: 7,
                    found_size_bytes: 6,
                    ..
                })
            ),
            "{size:?}"
        );
        let other = Sha256::from_content(b"other");
        let digest = read_verified(&path, other, Some(6));
        assert!(
            matches!(digest, Err(ReadError::Sha256Mismatch { expected, found, .. })
                if expected == other && found == sha256),
            "{digest:?}"
        );
        verify_file(&path, sha256, Some(6))?;
        assert!(matches!(
            verify_file(&path, sha256, Some(7)),
            Err(ReadError::SizeMismatch { .. })
        ));
        assert!(matches!(
            verify_file(&path, other, None),
            Err(ReadError::Sha256Mismatch { .. })
        ));
        assert!(matches!(
            verify_file(&scratch.path().join("missing"), sha256, None),
            Err(ReadError::MissingFile { .. })
        ));
        Ok(())
    }

    #[test]
    fn partial_files_of_every_writer_are_recognized() -> TestResult {
        let scratch = TemporaryDirectory::new("store-partial")?;
        let interrupted = PartialFile::create(scratch.path())?;
        assert!(
            is_partial(interrupted.file.path()),
            "{:?}",
            interrupted.file.path()
        );
        drop(interrupted);
        assert_eq!(files(scratch.path())?, Vec::<PathBuf>::new());
        let left = scratch.path().join("icons/icon.vtex_c/.resource.partial");
        write_once(&scratch.path().join("icons/icon.vtex_c/digest"), b"icon")?;
        std::fs::write(&left, b"interrupted")?;
        assert_eq!(partial_files(scratch.path())?, [left]);
        for name in [
            "versions/1/definitions.json.partial",
            "assets/packages/icon/.source.partial",
            "assets/members/.resource.partial",
        ] {
            assert!(is_partial(Path::new(name)), "{name}");
        }
        for name in [
            "versions/1/definitions.json",
            "partial",
            "objects.partial/object",
        ] {
            assert!(!is_partial(Path::new(name)), "{name}");
        }
        Ok(())
    }

    #[test]
    fn the_path_and_digest_both_identify_a_stored_file() -> Result<(), InvalidObjectName> {
        let root = Path::new("assets");
        let digest = Sha256::from_content(b"icon");
        let name = "icons/Hero Portrait.vtex_c";
        let old = object_path(root, name, digest)?;
        assert_eq!(old, root.join(name).join(digest.to_string()));
        assert_eq!(object_digest(&old), Some(digest));
        assert_ne!(old, object_path(root, "icons/new.vtex_c", digest)?);
        let edited = object_path(root, name, Sha256::from_content(b"edited"))?;
        assert_eq!(old.parent(), edited.parent());
        assert_ne!(old, edited);
        Ok(())
    }
}
