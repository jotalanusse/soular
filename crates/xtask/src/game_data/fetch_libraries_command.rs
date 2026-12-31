use std::collections::BTreeMap;
use std::io::Write;
use std::path::Path;

use soular_corpus::Manifest;
use soular_ids::{DepotManifestId, GameVersion};
use soular_store::Stores;

use crate::cli::{FetchLibrariesArguments, SteamLoginArguments};
use crate::depot_downloader::{download, listing};
use crate::depot_manifest::{DEPOT_ID, DepotManifest, ManifestFile, depot_manifest};
use crate::error::XtaskError;
use crate::files::{remove_directory, write_line};
use crate::fork::Fork;
use crate::library_store::LibraryStore;
use crate::paths::{LIBRARY_STAGING_DIRECTORY, corpus_manifest_path};

pub(crate) struct LibraryFetch<'paths> {
    pub(crate) fork: &'paths Fork,
    pub(crate) store: &'paths LibraryStore,
    pub(crate) staging_root: &'paths Path,
    pub(crate) steam_login: &'paths SteamLoginArguments,
}

impl LibraryFetch<'_> {
    pub(crate) fn fetch(
        &self,
        game_version: GameVersion,
        progress: &mut impl Write,
    ) -> Result<FetchOutcome, XtaskError> {
        let Some(manifest) = depot_manifest(self.fork, game_version)? else {
            return Ok(FetchOutcome::NoManifest);
        };
        self.store_manifest(game_version, &manifest, progress)
    }

    pub(crate) fn store_manifest(
        &self,
        game_version: GameVersion,
        manifest: &DepotManifest,
        progress: &mut impl Write,
    ) -> Result<FetchOutcome, XtaskError> {
        let mut sha256 = BTreeMap::new();
        let mut missing = Vec::new();
        let mut copies = self.store.copies()?;
        for file in &manifest.files {
            match copies.sha256(file)? {
                Some(stored) => {
                    sha256.insert(file.library, stored);
                }
                None => missing.push(file),
            }
        }
        if missing.is_empty() {
            self.store.record(game_version, manifest, &sha256)?;
            return Ok(FetchOutcome::AlreadyPresent);
        }
        let _ = writeln!(
            progress,
            "{game_version}: downloading {} of manifest {} of depot {DEPOT_ID}",
            missing
                .iter()
                .map(|file| file.library.file_name())
                .collect::<Vec<_>>()
                .join(", "),
            manifest.manifest_id
        );
        let directory = self.staging_root.join(manifest.manifest_id.to_string());
        remove_directory(&directory)?;
        self.download(manifest.manifest_id, &missing, &directory)?;
        for file in &missing {
            let stored = self
                .store
                .add(&directory.join(file.library.relative_path()), file)?;
            sha256.insert(file.library, stored);
        }
        remove_directory(&directory)?;
        self.store.record(game_version, manifest, &sha256)?;
        Ok(FetchOutcome::Downloaded {
            library_count: missing.len(),
        })
    }

    pub(crate) fn listing(
        &self,
        manifest_id: DepotManifestId,
    ) -> Result<Option<DepotManifest>, XtaskError> {
        listing(
            self.staging_root,
            self.steam_login.steam_username()?,
            manifest_id,
        )
    }

    fn download(
        &self,
        manifest_id: DepotManifestId,
        files: &[&ManifestFile],
        directory: &Path,
    ) -> Result<(), XtaskError> {
        download(
            self.staging_root,
            self.steam_login.steam_username()?,
            manifest_id,
            files,
            directory,
        )
    }
}

pub(crate) enum FetchOutcome {
    AlreadyPresent,
    Downloaded { library_count: usize },
    NoManifest,
}

pub(crate) fn fetch_libraries(
    workspace_root: &Path,
    arguments: &FetchLibrariesArguments,
    output: &mut impl Write,
) -> Result<(), XtaskError> {
    let fork = Fork::new(&arguments.fork.fork, &arguments.fork.revision);
    let store = LibraryStore::new(Stores::in_workspace(workspace_root).root());
    let fetch = LibraryFetch {
        fork: &fork,
        store: &store,
        staging_root: &workspace_root.join(LIBRARY_STAGING_DIRECTORY),
        steam_login: &arguments.steam_login,
    };
    for game_version in requested_game_versions(workspace_root, &arguments.game_versions)? {
        let outcome = match fetch.fetch(game_version, output)? {
            FetchOutcome::AlreadyPresent => {
                "every library already in the store, manifest recorded".to_owned()
            }
            FetchOutcome::Downloaded { library_count } => format!(
                "{library_count} of {} libraries downloaded and stored (SHA-1 checked), manifest recorded",
                soular_schema_builder::GameLibrary::ALL.len()
            ),
            FetchOutcome::NoManifest => "skipped: the fork has no depot manifest for it".to_owned(),
        };
        write_line(output, &format!("{game_version}: {outcome}"))?;
    }
    Ok(())
}

fn requested_game_versions(
    workspace_root: &Path,
    requested: &[GameVersion],
) -> Result<Vec<GameVersion>, XtaskError> {
    if requested.is_empty() {
        Ok(Manifest::open(&corpus_manifest_path(workspace_root))?.game_versions())
    } else {
        Ok(requested.to_vec())
    }
}
