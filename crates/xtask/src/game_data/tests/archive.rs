use std::collections::BTreeMap;
use std::path::Path;

use soular_definitions::{GameDataStore, VersionEntry, VersionTable};
use soular_ids::{GameVersion, Sha256};
use soular_jobs::Pool;
use soular_schema_builder::GameLibrary;
use soular_test_support::{TemporaryDirectory, TestResult};

use super::super::{batch_fetch, complete_libraries};
use crate::cli::{CompleteLibrariesArguments, SteamLoginArguments};
use crate::depot_fetcher::DepotFetcher;
use crate::depot_manifest::{DepotManifest, ManifestFile, Sha1};
use crate::error::{GameDataError, LibraryError, XtaskError};
use crate::library_store::{LibraryIntegrity, LibraryStore};

const BUILDS: [(GameVersion, &str); 2] = [(GameVersion(6711), "100"), (GameVersion(6712), "200")];
const ENGINE_BYTES: &[u8] = b"shared engine source";

struct Archive {
    directory: TemporaryDirectory,
    store: LibraryStore,
    game_data: GameDataStore,
    manifests: Vec<(GameVersion, DepotManifest)>,
}

impl Archive {
    fn new(name: &str) -> TestResult<Self> {
        let directory = TemporaryDirectory::new(name)?;
        let store = LibraryStore::new(&directory.path().join("libraries"));
        let game_data = GameDataStore::new(&directory.path().join("game-data"));
        let mut files = Vec::new();
        let mut hashes = BTreeMap::new();
        for library in GameLibrary::SCHEMA {
            let bytes = library.file_name().as_bytes();
            let path = directory.path().join(library.file_name());
            std::fs::write(&path, bytes)?;
            let file = manifest_file(library, bytes);
            hashes.insert(library, store.add(&path, &file)?);
            files.push(file);
        }
        let mut versions = VersionTable::default();
        let mut manifests = Vec::new();
        for (version, manifest_id) in BUILDS {
            let manifest = DepotManifest {
                manifest_id: manifest_id.parse()?,
                files: files.clone(),
            };
            store.record(version, &manifest, &hashes)?;
            versions.write_entry(
                game_data.stores().root(),
                version,
                version_entry(manifest_id)?,
            )?;
            manifests.push((version, manifest));
        }
        Ok(Self {
            directory,
            store,
            game_data,
            manifests,
        })
    }

    fn source_manifests(&self) -> Vec<(GameVersion, DepotManifest)> {
        self.manifests
            .iter()
            .map(|(version, manifest)| {
                let mut manifest = manifest.clone();
                manifest
                    .files
                    .push(manifest_file(GameLibrary::Engine, ENGINE_BYTES));
                (*version, manifest)
            })
            .collect()
    }

    fn complete(&self, arguments: &CompleteLibrariesArguments) -> TestResult<String> {
        let mut output = Vec::new();
        complete_libraries(
            &self.store,
            &self.game_data,
            self.directory.path(),
            arguments,
            &mut output,
        )?;
        Ok(String::from_utf8(output)?)
    }
}

fn manifest_file(library: GameLibrary, bytes: &[u8]) -> ManifestFile {
    ManifestFile {
        library,
        size_bytes: bytes.len() as u64,
        sha1: Sha1::from_content(bytes),
    }
}

fn version_entry(manifest_id: &str) -> TestResult<VersionEntry> {
    let hash = Sha256::from_content(b"synthetic data");
    Ok(serde_json::from_value(serde_json::json!({
        "proto_set_sha256": hash,
        "proto_source_sha256": hash,
        "message_catalog_sha256": hash,
        "message_sources_sha256": [],
        "field_path_source_sha256": hash,
        "type_set_sha256": hash,
        "schema_bundle_sha256": hash,
        "aliases_sha256": hash,
        "depot_manifest": manifest_id,
    }))?)
}

fn check_arguments() -> CompleteLibrariesArguments {
    CompleteLibrariesArguments {
        game_versions: Vec::new(),
        is_check_only: true,
        steam_login: SteamLoginArguments {
            steam_username: None,
        },
        depot_fetcher: Some(Path::new("nonexistent-depot-fetcher").to_path_buf()),
    }
}

#[test]
fn check_only_fails_on_incomplete_versions_without_running_a_helper() -> TestResult {
    let archive = Archive::new("complete-sources-check-only")?;
    let mut arguments = check_arguments();
    arguments.game_versions = vec![GameVersion(6712), GameVersion(6711), GameVersion(6712)];
    let mut output = Vec::new();
    let result = complete_libraries(
        &archive.store,
        &archive.game_data,
        archive.directory.path(),
        &arguments,
        &mut output,
    );
    assert!(
        matches!(
            &result,
            Err(XtaskError::Library(LibraryError::IncompleteSourceLibraries { game_versions }))
                if *game_versions == [GameVersion(6711), GameVersion(6712)]
        ),
        "{result:?}"
    );
    assert_eq!(
        String::from_utf8(output)?,
        "6711: incomplete source libraries, manifest 100\n6712: incomplete source libraries, manifest 200\n2 selected versions, 2 incomplete source archives\n"
    );
    assert!(!archive.directory.path().join("target").exists());
    Ok(())
}

#[test]
fn completion_refuses_a_different_depot_manifest_for_an_imported_version() -> TestResult {
    let archive = Archive::new("complete-sources-manifest-mismatch")?;
    VersionTable::from_directory(archive.game_data.stores().root())?.write_entry(
        archive.game_data.stores().root(),
        GameVersion(6711),
        version_entry("999")?,
    )?;
    let error = archive.complete(&check_arguments()).unwrap_err();
    assert!(matches!(
        error.downcast_ref::<XtaskError>(),
        Some(XtaskError::Library(
            LibraryError::InvalidLibraryManifest { .. }
        ))
    ));
    assert_eq!(archive.store.versions()?[&GameVersion(6711)].get(), 100);
    Ok(())
}

#[test]
fn completion_refuses_versions_without_imported_data() -> TestResult {
    let archive = Archive::new("complete-sources-unknown-version")?;
    let mut arguments = check_arguments();
    arguments.game_versions = vec![GameVersion(9999)];
    let error = archive.complete(&arguments).unwrap_err();
    assert!(matches!(
        error.downcast_ref::<XtaskError>(),
        Some(XtaskError::GameData(GameDataError::UnknownGameVersion {
            game_version: GameVersion(9999)
        }))
    ));
    Ok(())
}

#[cfg(unix)]
#[test]
fn completion_downloads_one_shared_engine_without_replacing_schema_inputs() -> TestResult {
    let archive = Archive::new("complete-sources-shared-engine")?;
    let original_hashes = archive.store.library_hashes_of_version(GameVersion(6711))?;
    let work_root = archive.directory.path().join("fetcher");
    let files = work_root.join("files");
    std::fs::create_dir_all(&files)?;
    std::fs::write(
        files.join(Sha1::from_content(ENGINE_BYTES).to_string()),
        ENGINE_BYTES,
    )?;
    let fetcher = DepotFetcher {
        program: Path::new("true"),
        steam_username: "synthetic-login",
        work_root: &work_root,
    };
    let outcome =
        batch_fetch::fetch_and_store(&archive.store, &fetcher, archive.source_manifests())?;
    assert_eq!(outcome.stored_version_count, 2);
    assert_eq!(outcome.failed_versions, []);
    assert_eq!(
        std::fs::read_to_string(work_root.join("job.txt"))?,
        format!(
            "100 game/bin/win64/engine2.dll {}",
            Sha1::from_content(ENGINE_BYTES)
        )
    );
    for (version, _) in BUILDS {
        assert_eq!(
            archive.store.library_hashes_of_version(version)?,
            original_hashes
        );
        assert!(archive.store.has_all_source_libraries(version)?);
        let path = archive
            .store
            .library_of_version(version, GameLibrary::Engine)?;
        assert_eq!(std::fs::read(path)?, ENGINE_BYTES);
    }
    assert_eq!(
        archive
            .store
            .check_integrity(LibraryIntegrity::Hashes, Pool::shared()?)?,
        (2, 6)
    );
    let mut arguments = check_arguments();
    arguments.is_check_only = false;
    assert_eq!(
        archive.complete(&arguments)?,
        "2 selected versions, 0 incomplete source archives\n"
    );
    Ok(())
}

#[cfg(unix)]
#[test]
fn an_unavailable_engine_preserves_the_existing_schema_archives() -> TestResult {
    let archive = Archive::new("complete-sources-unavailable")?;
    let work_root = archive.directory.path().join("fetcher");
    let fetcher = DepotFetcher {
        program: Path::new("true"),
        steam_username: "synthetic-login",
        work_root: &work_root,
    };
    let outcome =
        batch_fetch::fetch_and_store(&archive.store, &fetcher, archive.source_manifests())?;
    assert_eq!(outcome.stored_version_count, 0);
    assert_eq!(
        outcome.failed_versions,
        [GameVersion(6711), GameVersion(6712)]
    );
    assert_eq!(
        archive
            .store
            .check_integrity(LibraryIntegrity::Hashes, Pool::shared()?)?,
        (2, 5)
    );
    for (version, _) in BUILDS {
        assert!(!archive.store.has_all_source_libraries(version)?);
    }
    Ok(())
}
