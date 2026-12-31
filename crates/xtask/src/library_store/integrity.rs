use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use soular_ids::{DepotManifestId, GameVersion};
use soular_jobs::Pool;
use soular_schema_builder::GameLibrary;

use super::{LibraryStore, StoredLibrary, StoredManifest, library_source_path};
use crate::depot_manifest::DEPOT_ID;
use crate::error::{FileError, GameDataError, LibraryError, XtaskError};

const LIBRARY_HASH_MEMORY_ESTIMATE_BYTES: u64 = 1 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LibraryIntegrity {
    Metadata,
    Hashes,
}

impl LibraryStore {
    pub(crate) fn check_installation(
        &self,
        version: GameVersion,
        directory: &Path,
        mode: LibraryIntegrity,
    ) -> Result<(), XtaskError> {
        let (manifest_id, manifest) = self.version_manifest(version)?;
        self.require_version(version, manifest_id)?;
        for library in GameLibrary::ALL {
            let Some(stored) = manifest.files.get(library.file_name()) else {
                continue;
            };
            let path = directory.join(library.relative_path());
            if mode == LibraryIntegrity::Hashes {
                check_library(&path, stored)?;
            } else {
                check_size(&path, stored)?;
            }
        }
        Ok(())
    }

    pub(crate) fn require_version(
        &self,
        version: GameVersion,
        manifest_id: DepotManifestId,
    ) -> Result<(), XtaskError> {
        let (found_id, manifest) = self.version_manifest(version)?;
        if found_id != manifest_id {
            return Err(LibraryError::InvalidLibraryManifest {
                path: self.version_path(version),
            }
            .into());
        }
        for library in GameLibrary::ALL {
            let Some(stored) = manifest.files.get(library.file_name()) else {
                continue;
            };
            check_size(&self.library_path(library, &stored.sha256), stored)?;
        }
        Ok(())
    }

    pub(crate) fn check_integrity(
        &self,
        mode: LibraryIntegrity,
        pool: &Pool,
    ) -> Result<(usize, usize), XtaskError> {
        let versions = self.versions()?;
        if versions.is_empty() {
            return Err(GameDataError::NoGameVersions {
                selection: "archived game libraries",
            }
            .into());
        }
        let mut libraries = BTreeMap::<PathBuf, StoredLibrary>::new();
        let mut depots = BTreeMap::new();
        for (version, path) in self.manifest_paths()? {
            let manifest = Self::read_manifest(version, &path)?;
            let shared: &mut BTreeMap<String, StoredLibrary> =
                depots.entry(manifest.library_manifest_id).or_default();
            for (name, file) in &manifest.files {
                if shared.get(name).is_some_and(|stored| stored != file) {
                    return Err(LibraryError::InvalidLibraryManifest { path }.into());
                }
                shared.insert(name.clone(), file.clone());
            }
            for library in GameLibrary::ALL {
                let Some(stored) = manifest.files.get(library.file_name()) else {
                    continue;
                };
                let library_path = self.library_path(library, &stored.sha256);
                if libraries
                    .get(&library_path)
                    .is_some_and(|previous| previous != stored)
                {
                    return Err(LibraryError::InvalidLibraryManifest { path: path.clone() }.into());
                }
                libraries.insert(library_path, stored.clone());
            }
        }
        let copies: Vec<_> = libraries.iter().collect();
        pool.try_map(
            &copies,
            |_| LIBRARY_HASH_MEMORY_ESTIMATE_BYTES,
            |(path, stored)| {
                if mode == LibraryIntegrity::Hashes {
                    check_library(path, stored)
                } else {
                    check_size(path, stored)
                }
            },
        )?;
        let referenced: BTreeSet<_> = libraries.keys().cloned().collect();
        for library in GameLibrary::ALL {
            let directory = self
                .stores
                .libraries()
                .join(super::store_directory(library));
            for path in
                soular_store::files(&directory).map_err(|source| FileError::FileUnreadable {
                    path: directory.clone(),
                    source,
                })?
            {
                if !referenced.contains(&path) {
                    return Err(LibraryError::UnreferencedLibrary { path }.into());
                }
            }
        }
        Ok((versions.len(), libraries.len()))
    }

    pub(super) fn validate_manifest(
        path: &Path,
        manifest: &StoredManifest,
    ) -> Result<(), XtaskError> {
        if manifest.depot != DEPOT_ID
            || !(GameLibrary::SCHEMA.len()..=GameLibrary::ALL.len()).contains(&manifest.files.len())
        {
            return Err(LibraryError::InvalidLibraryManifest {
                path: path.to_path_buf(),
            }
            .into());
        }
        for library in GameLibrary::SCHEMA {
            if !manifest.files.contains_key(library.file_name()) {
                return Err(LibraryError::LibraryNotInManifest {
                    path: path.to_path_buf(),
                    library,
                }
                .into());
            }
        }
        if manifest.files.iter().any(|(name, file)| {
            !GameLibrary::ALL.into_iter().any(|library| {
                library.file_name() == name && library_source_path(library) == file.path
            })
        }) {
            return Err(LibraryError::InvalidLibraryManifest {
                path: path.to_path_buf(),
            }
            .into());
        }
        Ok(())
    }
}

fn check_size(path: &Path, stored: &StoredLibrary) -> Result<(), XtaskError> {
    let metadata = std::fs::metadata(path).map_err(|source| FileError::FileUnreadable {
        path: path.to_path_buf(),
        source,
    })?;
    if !metadata.is_file() || metadata.len() != stored.size_bytes {
        return Err(LibraryError::LibrarySizeMismatch {
            path: path.to_path_buf(),
            expected_size_bytes: stored.size_bytes,
            found_size_bytes: metadata.len(),
        }
        .into());
    }
    Ok(())
}

fn check_library(path: &Path, stored: &StoredLibrary) -> Result<(), XtaskError> {
    Ok(soular_store::verify_file(
        path,
        stored.sha256,
        Some(stored.size_bytes),
    )?)
}

#[cfg(test)]
mod tests {
    use soular_test_support::{TemporaryDirectory, TestResult};

    use soular_ids::{DepotId, Sha256};

    use super::*;
    use crate::depot_manifest::{DepotManifest, ManifestFile, Sha1};
    use crate::files::read_bytes;
    use soular_definitions::canonical_json;

    fn archive(name: &str) -> TestResult<(TemporaryDirectory, LibraryStore)> {
        let directory = TemporaryDirectory::new(name)?;
        let store = LibraryStore::new(&directory.path().join("archive"));
        let mut files = Vec::new();
        let mut hashes = BTreeMap::new();
        for library in GameLibrary::SCHEMA {
            let bytes = library.file_name().as_bytes();
            let path = directory.path().join(library.file_name());
            std::fs::write(&path, bytes)?;
            let file = ManifestFile {
                library,
                size_bytes: bytes.len() as u64,
                sha1: Sha1::from_content(bytes),
            };
            hashes.insert(library, store.add(&path, &file)?);
            files.push(file);
        }
        let manifest = DepotManifest {
            manifest_id: "1".parse()?,
            files,
        };
        for version in [GameVersion(6711), GameVersion(6712)] {
            store.record(version, &manifest, &hashes)?;
        }
        Ok((directory, store))
    }

    #[test]
    fn shared_archive_libraries_are_checked_once_per_distinct_path() -> TestResult {
        let (_directory, store) = archive("integrity-shared")?;
        assert_eq!(
            store.check_integrity(LibraryIntegrity::Metadata, Pool::shared()?)?,
            (2, 5)
        );
        assert_eq!(
            store.check_integrity(LibraryIntegrity::Hashes, Pool::shared()?)?,
            (2, 5)
        );
        Ok(())
    }

    #[test]
    fn an_empty_library_store_has_no_game_versions_to_check() -> TestResult {
        let directory = TemporaryDirectory::new("integrity-empty")?;
        let store = LibraryStore::new(directory.path());
        assert!(matches!(
            store.check_integrity(LibraryIntegrity::Metadata, Pool::shared()?),
            Err(XtaskError::GameData(GameDataError::NoGameVersions { .. }))
        ));
        Ok(())
    }

    #[test]
    fn a_missing_required_library_fails_metadata_checks() -> TestResult {
        let (_directory, store) = archive("integrity-missing")?;
        let (_, manifest) = store.version_manifest(GameVersion(6711))?;
        let library = &manifest.files[GameLibrary::Server.file_name()];
        std::fs::remove_file(store.library_path(GameLibrary::Server, &library.sha256))?;
        assert!(matches!(
            store.check_integrity(LibraryIntegrity::Metadata, Pool::shared()?),
            Err(XtaskError::File(FileError::FileUnreadable { .. }))
        ));
        Ok(())
    }

    #[test]
    fn same_size_corruption_requires_and_fails_hash_checks() -> TestResult {
        let (_directory, store) = archive("integrity-corrupt")?;
        let (_, manifest) = store.version_manifest(GameVersion(6711))?;
        let library = &manifest.files[GameLibrary::Server.file_name()];
        let path = store.library_path(GameLibrary::Server, &library.sha256);
        let mut bytes = read_bytes(&path)?;
        bytes[0] ^= 1;
        soular_store::remove_object(&path)?;
        std::fs::write(path, bytes)?;
        assert!(
            store
                .check_integrity(LibraryIntegrity::Metadata, Pool::shared()?)
                .is_ok()
        );
        assert!(matches!(
            store.check_integrity(LibraryIntegrity::Hashes, Pool::shared()?),
            Err(XtaskError::StoreRead(
                soular_store::ReadError::Sha256Mismatch { .. }
            ))
        ));
        Ok(())
    }

    #[test]
    fn of_several_corrupt_copies_the_first_by_path_is_reported() -> TestResult {
        let (_directory, store) = archive("integrity-corrupt-order")?;
        let (_, manifest) = store.version_manifest(GameVersion(6711))?;
        let mut paths = Vec::new();
        for library in GameLibrary::SCHEMA {
            let path = store.library_path(library, &manifest.files[library.file_name()].sha256);
            let mut bytes = read_bytes(&path)?;
            bytes[0] ^= 1;
            soular_store::remove_object(&path)?;
            std::fs::write(&path, bytes)?;
            paths.push(path);
        }
        let first = paths.iter().min().ok_or("no library")?;
        for _ in 0..8 {
            assert!(matches!(
                store.check_integrity(LibraryIntegrity::Hashes, Pool::shared()?),
                Err(XtaskError::StoreRead(
                    soular_store::ReadError::Sha256Mismatch { ref path, .. }
                )) if path == first
            ));
        }
        Ok(())
    }

    #[test]
    fn the_digest_and_size_are_checked_independently() -> TestResult {
        let (_directory, store) = archive("integrity-hashes")?;
        let (_, manifest) = store.version_manifest(GameVersion(6711))?;
        let library = &manifest.files[GameLibrary::Server.file_name()];
        let path = store.library_path(GameLibrary::Server, &library.sha256);
        let mut changed = library.clone();
        changed.size_bytes += 1;
        assert!(matches!(
            check_library(&path, &changed),
            Err(XtaskError::StoreRead(
                soular_store::ReadError::SizeMismatch { .. }
            ))
        ));
        changed = library.clone();
        changed.sha256 = Sha256::from_content(b"wrong");
        assert!(matches!(
            check_library(&path, &changed),
            Err(XtaskError::StoreRead(
                soular_store::ReadError::Sha256Mismatch { .. }
            ))
        ));
        Ok(())
    }

    #[test]
    fn a_library_manifest_id_with_a_leading_zero_is_refused() -> TestResult {
        let (_directory, store) = archive("integrity-leading-zero")?;
        let path = store.version_path(GameVersion(6711));
        let text = std::fs::read_to_string(&path)?;
        let padded = text.replace("\"depot_manifest\": \"1\"", "\"depot_manifest\": \"01\"");
        assert_ne!(padded, text);
        std::fs::write(&path, padded)?;
        let result = store.check_integrity(LibraryIntegrity::Metadata, Pool::shared()?);
        assert!(
            matches!(&result, Err(XtaskError::File(FileError::InvalidJson { path: found, .. })) if *found == path),
            "{result:?}"
        );
        Ok(())
    }

    #[test]
    fn incorrect_depot_provenance_and_missing_members_are_refused() -> TestResult {
        let (_directory, store) = archive("integrity-provenance")?;
        let (_, mut manifest) = store.version_manifest(GameVersion(6711))?;
        manifest.depot = DepotId(1);
        std::fs::write(
            store.version_path(GameVersion(6711)),
            canonical_json(&manifest)?,
        )?;
        assert!(matches!(
            store.check_integrity(LibraryIntegrity::Metadata, Pool::shared()?),
            Err(XtaskError::Library(
                LibraryError::InvalidLibraryManifest { .. }
            ))
        ));
        manifest.depot = DEPOT_ID;
        manifest.files.remove(GameLibrary::Server.file_name());
        std::fs::write(
            store.version_path(GameVersion(6711)),
            canonical_json(&manifest)?,
        )?;
        assert!(matches!(
            store.check_integrity(LibraryIntegrity::Metadata, Pool::shared()?),
            Err(XtaskError::Library(
                LibraryError::InvalidLibraryManifest { .. }
            ))
        ));
        assert!(matches!(
            store.require_version(GameVersion(6711), "2".parse()?),
            Err(XtaskError::Library(
                LibraryError::InvalidLibraryManifest { .. }
            ))
        ));
        Ok(())
    }

    #[test]
    fn an_unreferenced_library_is_reported_without_removing_it() -> TestResult {
        let (_directory, store) = archive("integrity-orphan")?;
        let path = store.library_path(GameLibrary::Server, &Sha256::from_content(b"orphan"));
        std::fs::write(&path, b"orphan")?;
        assert!(matches!(
            store.check_integrity(LibraryIntegrity::Metadata, Pool::shared()?),
            Err(XtaskError::Library(
                LibraryError::UnreferencedLibrary { .. }
            ))
        ));
        assert!(path.is_file());
        Ok(())
    }

    #[test]
    fn installed_libraries_must_match_the_archived_build_without_a_fallback() -> TestResult {
        let (directory, store) = archive("integrity-installed")?;
        let installation = directory.path().join("installation");
        let (_, manifest) = store.version_manifest(GameVersion(6711))?;
        for library in GameLibrary::SCHEMA {
            let path = installation.join(library.relative_path());
            std::fs::create_dir_all(path.parent().ok_or("no library directory")?)?;
            std::fs::copy(
                store.library_path(library, &manifest.files[library.file_name()].sha256),
                path,
            )?;
        }
        store.check_installation(GameVersion(6711), &installation, LibraryIntegrity::Hashes)?;
        assert!(matches!(
            store.check_installation(GameVersion(9999), &installation, LibraryIntegrity::Metadata),
            Err(XtaskError::Library(LibraryError::MissingLibraries { .. }))
        ));
        let path = installation.join(GameLibrary::Server.relative_path());
        let mut bytes = read_bytes(&path)?;
        bytes[0] ^= 1;
        soular_store::remove_object(&path)?;
        std::fs::write(&path, bytes)?;
        store.check_installation(GameVersion(6711), &installation, LibraryIntegrity::Metadata)?;
        assert!(matches!(
            store.check_installation(GameVersion(6711), &installation, LibraryIntegrity::Hashes),
            Err(XtaskError::StoreRead(
                soular_store::ReadError::Sha256Mismatch { .. }
            ))
        ));
        std::fs::remove_file(path)?;
        assert!(matches!(
            store.check_installation(GameVersion(6711), &installation, LibraryIntegrity::Metadata),
            Err(XtaskError::File(FileError::FileUnreadable { .. }))
        ));
        Ok(())
    }

    #[test]
    fn an_engine_cannot_replace_a_required_schema_member() -> TestResult {
        let (_directory, store) = archive("integrity-engine-profile")?;
        let (_, mut manifest) = store.version_manifest(GameVersion(6711))?;
        let server = manifest
            .files
            .remove(GameLibrary::Server.file_name())
            .ok_or("no server library")?;
        manifest
            .files
            .insert(GameLibrary::Engine.file_name().to_owned(), server);
        std::fs::write(
            store.version_path(GameVersion(6711)),
            canonical_json(&manifest)?,
        )?;
        assert!(matches!(
            store.require_version(GameVersion(6711), "1".parse()?),
            Err(XtaskError::Library(LibraryError::LibraryNotInManifest {
                library: GameLibrary::Server,
                ..
            }))
        ));
        Ok(())
    }
}
