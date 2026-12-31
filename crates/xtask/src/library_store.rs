mod integrity;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use soular_definitions::{OLDEST_SUPPORTED_GAME_VERSION, canonical_json};
use soular_ids::{DepotId, DepotManifestId, GameVersion, Sha256};
use soular_schema_builder::GameLibrary;
use soular_store::{ManifestKind, Stores};

use crate::depot_manifest::{DEPOT_ID, DepotManifest, ManifestFile, Sha1};
use crate::error::{FileError, LibraryError, XtaskError};
use crate::files::{create_directory, read_bytes};

pub(crate) use integrity::LibraryIntegrity;

#[derive(Debug, Clone)]
pub(crate) struct LibraryStore {
    stores: Stores,
}

impl LibraryStore {
    pub(crate) fn new(root: &Path) -> Self {
        Self {
            stores: Stores::new(root),
        }
    }

    #[cfg(test)]
    pub(crate) fn stored_sha256(&self, file: &ManifestFile) -> Result<Option<Sha256>, XtaskError> {
        self.copies()?.sha256(file)
    }

    pub(crate) fn copies(&self) -> Result<StoredCopies, XtaskError> {
        let mut copies = StoredCopies::default();
        for (version, path) in self.manifest_paths()? {
            let manifest = Self::read_manifest(version, &path)?;
            for library in GameLibrary::ALL {
                let Some(stored) = manifest.files.get(library.file_name()) else {
                    continue;
                };
                let path = self.library_path(library, &stored.sha256);
                if path.is_file() {
                    copies
                        .candidates
                        .entry((library, stored.size_bytes))
                        .or_default()
                        .insert((path, stored.sha256));
                }
            }
        }
        Ok(copies)
    }

    pub(crate) fn add(&self, path: &Path, file: &ManifestFile) -> Result<Sha256, XtaskError> {
        let bytes = read_bytes(path)?;
        let found_size_bytes = bytes.len() as u64;
        if found_size_bytes != file.size_bytes {
            return Err(LibraryError::LibrarySizeMismatch {
                path: path.to_path_buf(),
                expected_size_bytes: file.size_bytes,
                found_size_bytes,
            }
            .into());
        }
        let sha1 = Sha1::from_content(&bytes);
        if sha1 != file.sha1 {
            return Err(LibraryError::LibraryMismatch {
                path: path.to_path_buf(),
                expected_sha1: file.sha1,
                found_sha1: sha1,
            }
            .into());
        }
        let sha256 = Sha256::from_content(&bytes);
        soular_store::write_once(&self.library_path(file.library, &sha256), &bytes)?;
        Ok(sha256)
    }

    pub(crate) fn record(
        &self,
        game_version: GameVersion,
        manifest: &DepotManifest,
        sha256: &BTreeMap<GameLibrary, Sha256>,
    ) -> Result<(), XtaskError> {
        let path = self.version_path(game_version);
        let mut files = BTreeMap::new();
        for file in &manifest.files {
            let sha256 =
                sha256
                    .get(&file.library)
                    .ok_or_else(|| LibraryError::LibraryNotInManifest {
                        path: path.clone(),
                        library: file.library,
                    })?;
            files.insert(
                file.library.file_name().to_owned(),
                StoredLibrary {
                    path: library_source_path(file.library),
                    size_bytes: file.size_bytes,
                    sha256: *sha256,
                },
            );
        }
        let stored = StoredManifest {
            game_version,
            depot: DEPOT_ID,
            library_manifest_id: manifest.manifest_id,
            files,
        };
        if path.is_file() {
            let existing = Self::read_manifest(game_version, &path)?;
            if existing.library_manifest_id != stored.library_manifest_id
                || existing
                    .files
                    .iter()
                    .any(|(name, file)| stored.files.get(name) != Some(file))
            {
                return Err(LibraryError::InvalidLibraryManifest { path }.into());
            }
        }
        Self::validate_manifest(&path, &stored)?;
        for file in &manifest.files {
            let expected = stored.files[file.library.file_name()].sha256;
            let bytes = soular_store::read_verified(
                &self.library_path(file.library, &expected),
                expected,
                Some(file.size_bytes),
            )?;
            if Sha1::from_content(&bytes) != file.sha1 {
                return Err(LibraryError::InvalidLibraryManifest { path }.into());
            }
        }
        soular_store::replace(&path, canonical_json(&stored)?.as_bytes())?;
        Ok(())
    }

    pub(crate) fn versions(&self) -> Result<BTreeMap<GameVersion, DepotManifestId>, XtaskError> {
        let mut versions = BTreeMap::new();
        for (version, path) in self.manifest_paths()? {
            versions.insert(
                version,
                Self::read_manifest(version, &path)?.library_manifest_id,
            );
        }
        Ok(versions)
    }

    pub(crate) fn importable_versions(&self) -> Result<Vec<GameVersion>, XtaskError> {
        Ok(self
            .versions()?
            .into_keys()
            .filter(|game_version| *game_version >= OLDEST_SUPPORTED_GAME_VERSION)
            .collect())
    }

    pub(crate) fn link_version(
        &self,
        game_version: GameVersion,
        directory: &Path,
    ) -> Result<StoredManifest, XtaskError> {
        let (_, manifest) = self.version_manifest(game_version)?;
        if directory.exists() {
            std::fs::remove_dir_all(directory).map_err(|source| FileError::FileUnwritable {
                path: directory.to_path_buf(),
                source,
            })?;
        }
        for library in GameLibrary::ALL {
            let Some(stored) = manifest.files.get(library.file_name()) else {
                continue;
            };
            let source = self.verified_path(library, stored)?;
            let target = directory.join(library.relative_path());
            create_directory(target.parent().unwrap_or(directory))?;
            if std::fs::hard_link(&source, &target).is_err() {
                std::fs::copy(&source, &target).map_err(|source| FileError::FileUnwritable {
                    path: target.clone(),
                    source,
                })?;
            }
        }
        Ok(manifest)
    }

    pub(crate) fn checkout_version(
        &self,
        version: GameVersion,
        directory: &Path,
    ) -> Result<(), XtaskError> {
        let (_, manifest) = self.version_manifest(version)?;
        for library in GameLibrary::ALL {
            let Some(stored) = manifest.files.get(library.file_name()) else {
                continue;
            };
            let from = self.verified_path(library, stored)?;
            let to = directory.join(&stored.path);
            create_directory(to.parent().unwrap_or(directory))?;
            soular_store::copy_out(&from, &to)
                .map_err(|source| FileError::FileUnwritable { path: to, source })?;
        }
        Ok(())
    }

    pub(crate) fn has_all_source_libraries(
        &self,
        game_version: GameVersion,
    ) -> Result<bool, XtaskError> {
        let (_, manifest) = self.version_manifest(game_version)?;
        Ok(GameLibrary::ALL.into_iter().all(|library| {
            manifest
                .files
                .get(library.file_name())
                .is_some_and(|stored| self.library_path(library, &stored.sha256).is_file())
        }))
    }

    #[cfg(test)]
    pub(crate) fn library_hashes_of_version(
        &self,
        game_version: GameVersion,
    ) -> Result<Vec<Sha256>, XtaskError> {
        let (_, manifest) = self.version_manifest(game_version)?;
        GameLibrary::SCHEMA
            .into_iter()
            .map(|library| {
                manifest
                    .files
                    .get(library.file_name())
                    .map(|stored| stored.sha256)
                    .ok_or_else(|| {
                        LibraryError::LibraryNotInManifest {
                            path: self.version_path(game_version),
                            library,
                        }
                        .into()
                    })
            })
            .collect()
    }

    pub(crate) fn library_of_version(
        &self,
        game_version: GameVersion,
        library: GameLibrary,
    ) -> Result<PathBuf, XtaskError> {
        let (_, manifest) = self.version_manifest(game_version)?;
        let stored = manifest.files.get(library.file_name()).ok_or_else(|| {
            LibraryError::LibraryNotInManifest {
                path: self.version_path(game_version),
                library,
            }
        })?;
        self.verified_path(library, stored)
    }

    #[cfg(test)]
    pub(crate) fn stored_copies(
        &self,
        game_versions: impl IntoIterator<Item = GameVersion>,
        library: GameLibrary,
        missing: MissingGame,
    ) -> Result<Option<BTreeMap<PathBuf, Vec<GameVersion>>>, XtaskError> {
        let stored_versions = self.versions()?;
        let mut copies = BTreeMap::<PathBuf, Vec<GameVersion>>::new();
        for game_version in game_versions {
            if matches!(missing, MissingGame::Skip) && !stored_versions.contains_key(&game_version)
            {
                return Ok(None);
            }
            copies
                .entry(self.library_of_version(game_version, library)?)
                .or_default()
                .push(game_version);
        }
        Ok(Some(copies))
    }

    fn version_manifest(
        &self,
        game_version: GameVersion,
    ) -> Result<(DepotManifestId, StoredManifest), XtaskError> {
        let path = self.version_path(game_version);
        if !path.is_file() {
            return Err(LibraryError::MissingLibraries {
                game_version,
                directory: self.stores.root().to_path_buf(),
            }
            .into());
        }
        let manifest = Self::read_manifest(game_version, &path)?;
        Ok((manifest.library_manifest_id, manifest))
    }

    fn read_manifest(version: GameVersion, path: &Path) -> Result<StoredManifest, XtaskError> {
        let bytes = read_bytes(path)?;
        let manifest: StoredManifest =
            serde_json::from_slice(&bytes).map_err(|source| FileError::InvalidJson {
                path: path.to_path_buf(),
                source,
            })?;
        if manifest.game_version != version || canonical_json(&manifest)?.as_bytes() != bytes {
            return Err(LibraryError::InvalidLibraryManifest {
                path: path.to_path_buf(),
            }
            .into());
        }
        Self::validate_manifest(path, &manifest)?;
        Ok(manifest)
    }

    fn verified_path(
        &self,
        library: GameLibrary,
        stored: &StoredLibrary,
    ) -> Result<PathBuf, XtaskError> {
        let path = self.library_path(library, &stored.sha256);
        soular_store::verify_file(&path, stored.sha256, Some(stored.size_bytes))?;
        Ok(path)
    }

    fn manifest_paths(&self) -> Result<Vec<(GameVersion, PathBuf)>, XtaskError> {
        self.stores
            .manifests(ManifestKind::Libraries)
            .map_err(|source| {
                FileError::FileUnreadable {
                    path: self.stores.versions(),
                    source,
                }
                .into()
            })
    }

    fn version_path(&self, game_version: GameVersion) -> PathBuf {
        self.stores.manifest(game_version, ManifestKind::Libraries)
    }

    fn library_path(&self, library: GameLibrary, sha256: &Sha256) -> PathBuf {
        self.stores
            .libraries()
            .join(store_directory(library))
            .join(library.file_name())
            .join(sha256.to_string())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct StoredManifest {
    game_version: GameVersion,
    depot: DepotId,
    #[serde(rename = "depot_manifest")]
    pub(crate) library_manifest_id: DepotManifestId,
    files: BTreeMap<String, StoredLibrary>,
}

#[derive(Debug, Default)]
pub(crate) struct StoredCopies {
    sha256: BTreeMap<(GameLibrary, u64, Sha1), Sha256>,
    candidates: BTreeMap<(GameLibrary, u64), BTreeSet<(PathBuf, Sha256)>>,
}

impl StoredCopies {
    pub(crate) fn sha256(&mut self, file: &ManifestFile) -> Result<Option<Sha256>, XtaskError> {
        let key = (file.library, file.size_bytes, file.sha1);
        if !self.sha256.contains_key(&key)
            && let Some(paths) = self.candidates.remove(&(file.library, file.size_bytes))
        {
            for (path, expected_sha256) in paths {
                let bytes =
                    soular_store::read_verified(&path, expected_sha256, Some(file.size_bytes))?;
                self.sha256.insert(
                    (file.library, file.size_bytes, Sha1::from_content(&bytes)),
                    expected_sha256,
                );
            }
        }
        Ok(self.sha256.get(&key).copied())
    }

    pub(crate) fn insert(&mut self, file: &ManifestFile, sha256: Sha256) {
        self.sha256
            .insert((file.library, file.size_bytes, file.sha1), sha256);
    }
}

#[cfg(test)]
#[derive(Debug, Clone, Copy)]
pub(crate) enum MissingGame {
    Fail,
    Skip,
}

#[cfg(test)]
impl MissingGame {
    pub(crate) fn from_environment() -> Self {
        if soular_test_support::game_is_required() {
            Self::Fail
        } else {
            Self::Skip
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredLibrary {
    path: String,
    size_bytes: u64,
    sha256: Sha256,
}

#[cfg(test)]
pub(crate) fn imported_copies(
    library: GameLibrary,
) -> Result<Option<BTreeMap<PathBuf, Vec<GameVersion>>>, XtaskError> {
    let game_data =
        soular_definitions::GameData::from_directory(crate::paths::workspace_stores().root())?;
    LibraryStore::new(crate::paths::workspace_stores().root()).stored_copies(
        game_data.versions.entries().keys().copied(),
        library,
        MissingGame::from_environment(),
    )
}

fn library_source_path(library: GameLibrary) -> String {
    format!(
        "{}/{}",
        library.directories().join("/"),
        library.file_name()
    )
}

fn store_directory(library: GameLibrary) -> &'static str {
    match library {
        GameLibrary::Tier0 => "tier0",
        GameLibrary::SchemaSystem => "schemasystem",
        GameLibrary::AnimationSystem => "animationsystem",
        GameLibrary::NetworkSystem => "networksystem",
        GameLibrary::Server => "server",
        GameLibrary::Engine => "engine2",
    }
}

#[cfg(test)]
mod tests {
    use soular_jobs::Pool;
    use soular_test_support::TemporaryDirectory;
    use soular_test_support::TestResult;

    use super::*;

    #[test]
    fn import_takes_every_stored_version_from_the_oldest_supported_on() -> TestResult {
        let directory = TemporaryDirectory::new("importable-versions")?;
        let store = LibraryStore::new(directory.path());
        for game_version in [6710, 6711, 6861] {
            store_build(
                &store,
                directory.path(),
                GameVersion(game_version),
                "1",
                [1; 5],
            )?;
        }
        assert_eq!(
            store.importable_versions()?,
            [GameVersion(6711), GameVersion(6861)]
        );
        Ok(())
    }

    #[test]
    fn an_empty_store_has_no_copies_only_when_the_game_is_not_required() -> TestResult {
        let directory = TemporaryDirectory::new("empty-library-store")?;
        let store = LibraryStore::new(directory.path());
        let game_versions = [OLDEST_SUPPORTED_GAME_VERSION];
        assert_eq!(
            store.stored_copies(game_versions, GameLibrary::Server, MissingGame::Skip)?,
            None
        );
        assert!(matches!(
            store.stored_copies(game_versions, GameLibrary::Server, MissingGame::Fail),
            Err(XtaskError::Library(LibraryError::MissingLibraries { .. }))
        ));
        Ok(())
    }

    fn library_bytes(library: GameLibrary, build: u8) -> Vec<u8> {
        format!("{library} of build {build}").into_bytes()
    }

    fn manifest_file(library: GameLibrary, bytes: &[u8]) -> ManifestFile {
        ManifestFile {
            library,
            size_bytes: bytes.len() as u64,
            sha1: Sha1::from_content(bytes),
        }
    }

    fn store_build(
        store: &LibraryStore,
        downloads: &Path,
        game_version: GameVersion,
        manifest_id: &str,
        builds: [u8; 5],
    ) -> TestResult<DepotManifest> {
        let mut files = Vec::new();
        let mut sha256 = BTreeMap::new();
        for (library, build) in GameLibrary::SCHEMA.into_iter().zip(builds) {
            let bytes = library_bytes(library, build);
            let file = manifest_file(library, &bytes);
            let stored = if let Some(stored) = store.stored_sha256(&file)? {
                stored
            } else {
                let path = downloads.join(format!("{manifest_id}-{}", library.file_name()));
                std::fs::write(&path, &bytes)?;
                store.add(&path, &file)?
            };
            sha256.insert(library, stored);
            files.push(file);
        }
        let manifest = DepotManifest {
            manifest_id: manifest_id.parse()?,
            files,
        };
        store.record(game_version, &manifest, &sha256)?;
        Ok(manifest)
    }

    fn stored_copy_count(root: &Path) -> TestResult<usize> {
        let mut count = 0;
        for library in GameLibrary::SCHEMA {
            let directory = Stores::new(root)
                .libraries()
                .join(store_directory(library))
                .join(library.file_name());
            count += soular_store::files(&directory)?.len();
        }
        Ok(count)
    }

    #[test]
    fn an_unchanged_library_is_stored_once_across_versions() -> TestResult {
        let scratch = TemporaryDirectory::new("xtask-store-dedupe")?;
        let store = LibraryStore::new(&scratch.path().join("libraries"));
        store_build(
            &store,
            scratch.path(),
            GameVersion(1),
            "100",
            [1, 1, 1, 1, 1],
        )?;
        store_build(
            &store,
            scratch.path(),
            GameVersion(2),
            "200",
            [1, 1, 1, 1, 2],
        )?;
        store_build(
            &store,
            scratch.path(),
            GameVersion(3),
            "300",
            [1, 1, 1, 1, 2],
        )?;
        assert_eq!(stored_copy_count(&scratch.path().join("libraries"))?, 6);
        let versions = store.versions()?;
        assert_eq!(versions.get(&GameVersion(2)).map(|id| id.get()), Some(200));
        assert_eq!(versions.len(), 3);
        Ok(())
    }

    #[test]
    fn a_linked_version_has_the_game_layout_and_its_own_bytes() -> TestResult {
        let scratch = TemporaryDirectory::new("xtask-store-link")?;
        let store = LibraryStore::new(&scratch.path().join("libraries"));
        let first = store_build(&store, scratch.path(), GameVersion(1), "100", [1; 5])?;
        store_build(&store, scratch.path(), GameVersion(2), "200", [2; 5])?;
        let linked = scratch.path().join("linked");
        let manifest = store.link_version(GameVersion(1), &linked)?;
        assert_eq!(manifest.library_manifest_id, first.manifest_id);
        for library in GameLibrary::SCHEMA {
            assert_eq!(
                std::fs::read(linked.join(library.relative_path()))?,
                library_bytes(library, 1)
            );
        }
        Ok(())
    }

    #[test]
    fn a_version_checked_out_twice_into_one_directory_is_a_writable_copy() -> TestResult {
        let scratch = TemporaryDirectory::new("xtask-store-checkout")?;
        let store = LibraryStore::new(&scratch.path().join("libraries"));
        store_build(&store, scratch.path(), GameVersion(1), "100", [1; 5])?;
        let checkout = scratch.path().join("checkout");
        store.checkout_version(GameVersion(1), &checkout)?;
        store.checkout_version(GameVersion(1), &checkout)?;
        for library in GameLibrary::SCHEMA {
            let path = checkout.join(library_source_path(library));
            assert_eq!(std::fs::read(&path)?, library_bytes(library, 1));
            assert!(
                !std::fs::metadata(&path)?.permissions().readonly(),
                "{library}"
            );
        }
        Ok(())
    }

    #[test]
    fn a_download_that_differs_from_the_manifest_is_refused() -> TestResult {
        let scratch = TemporaryDirectory::new("xtask-store-mismatch")?;
        let store = LibraryStore::new(&scratch.path().join("libraries"));
        let path = scratch.path().join("server.dll");
        let file = manifest_file(GameLibrary::Server, &library_bytes(GameLibrary::Server, 1));
        std::fs::write(&path, library_bytes(GameLibrary::Server, 2))?;
        assert!(matches!(
            store.add(&path, &file),
            Err(XtaskError::Library(LibraryError::LibraryMismatch { .. }))
        ));
        std::fs::write(&path, b"a shorter build")?;
        assert!(matches!(
            store.add(&path, &file),
            Err(XtaskError::Library(
                LibraryError::LibrarySizeMismatch { .. }
            ))
        ));
        Ok(())
    }

    #[test]
    fn a_stored_copy_changed_on_disk_is_refused() -> TestResult {
        let scratch = TemporaryDirectory::new("xtask-store-corrupt")?;
        let root = scratch.path().join("libraries");
        let store = LibraryStore::new(&root);
        store_build(&store, scratch.path(), GameVersion(1), "100", [1; 5])?;
        let directory = Stores::new(&root)
            .libraries()
            .join(store_directory(GameLibrary::Server))
            .join(GameLibrary::Server.file_name());
        let copy = soular_store::files(&directory)?
            .pop()
            .ok_or("no stored server")?;
        soular_store::remove_object(&copy)?;
        std::fs::write(copy, b"changed")?;
        assert!(matches!(
            store.link_version(GameVersion(1), &scratch.path().join("linked")),
            Err(XtaskError::StoreRead(
                soular_store::ReadError::SizeMismatch { .. }
            ))
        ));
        Ok(())
    }

    #[test]
    fn a_version_not_in_the_store_is_missing() -> TestResult {
        let scratch = TemporaryDirectory::new("xtask-store-missing")?;
        let store = LibraryStore::new(&scratch.path().join("libraries"));
        assert!(matches!(
            store.link_version(GameVersion(1), &scratch.path().join("linked")),
            Err(XtaskError::Library(LibraryError::MissingLibraries { .. }))
        ));
        Ok(())
    }

    #[test]
    fn engine_enrichment_is_additive_and_keeps_schema_only_archives_valid() -> TestResult {
        let scratch = TemporaryDirectory::new("xtask-store-engine")?;
        let store = LibraryStore::new(&scratch.path().join("libraries"));
        let version = GameVersion(1);
        let mut manifest = store_build(&store, scratch.path(), version, "100", [1; 5])?;
        let (_, original) = store.version_manifest(version)?;
        assert!(!store.has_all_source_libraries(version)?);
        store.require_version(version, "100".parse()?)?;
        assert_eq!(
            store.check_integrity(LibraryIntegrity::Hashes, Pool::shared()?)?,
            (1, 5)
        );
        let bytes = library_bytes(GameLibrary::Engine, 1);
        let path = scratch.path().join("engine2.dll");
        std::fs::write(&path, &bytes)?;
        let file = manifest_file(GameLibrary::Engine, &bytes);
        let engine_hash = store.add(&path, &file)?;
        let mut hashes: BTreeMap<_, _> = GameLibrary::SCHEMA
            .into_iter()
            .map(|library| (library, original.files[library.file_name()].sha256))
            .collect();
        hashes.insert(GameLibrary::Engine, engine_hash);
        manifest.files.push(file);
        store.record(version, &manifest, &hashes)?;
        let (_, enriched) = store.version_manifest(version)?;
        for (name, file) in original.files {
            assert_eq!(enriched.files.get(&name), Some(&file));
        }
        assert!(store.has_all_source_libraries(version)?);
        assert_eq!(
            store.check_integrity(LibraryIntegrity::Hashes, Pool::shared()?)?,
            (1, 6)
        );
        let linked = scratch.path().join("linked");
        assert_eq!(
            store.link_version(version, &linked)?.library_manifest_id,
            manifest.manifest_id
        );
        assert_eq!(
            std::fs::read(linked.join(GameLibrary::Engine.relative_path()))?,
            bytes
        );
        Ok(())
    }

    #[test]
    fn enrichment_cannot_replace_or_remove_existing_library_metadata() -> TestResult {
        let scratch = TemporaryDirectory::new("xtask-store-engine-replacement")?;
        let store = LibraryStore::new(&scratch.path().join("libraries"));
        let version = GameVersion(1);
        let manifest = store_build(&store, scratch.path(), version, "100", [1; 5])?;
        let (_, original) = store.version_manifest(version)?;
        let hashes: BTreeMap<_, _> = GameLibrary::SCHEMA
            .into_iter()
            .map(|library| (library, original.files[library.file_name()].sha256))
            .collect();
        let mut changed_size = manifest.clone();
        changed_size.files[0].size_bytes += 1;
        let mut changed_sha1 = manifest.clone();
        changed_sha1.files[0].sha1 = Sha1::from_content(b"replacement");
        let mut changed_hashes = hashes.clone();
        changed_hashes.insert(GameLibrary::Tier0, Sha256::from_content(b"replacement"));
        let mut removed = manifest.clone();
        removed.files.pop();
        for (changed, sha256) in [
            (changed_size, hashes.clone()),
            (changed_sha1, hashes.clone()),
            (manifest, changed_hashes),
            (removed, hashes),
        ] {
            assert!(matches!(
                store.record(version, &changed, &sha256),
                Err(XtaskError::Library(
                    LibraryError::InvalidLibraryManifest { .. }
                ))
            ));
            assert_eq!(store.version_manifest(version)?.1, original);
        }
        Ok(())
    }
}
