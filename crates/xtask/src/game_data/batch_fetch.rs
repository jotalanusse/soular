use std::collections::BTreeMap;

use soular_ids::{DepotManifestId, GameVersion, Sha256};
use soular_schema_builder::GameLibrary;

use crate::depot_fetcher::DepotFetcher;
use crate::depot_manifest::{DepotManifest, ManifestFile, Sha1};
use crate::error::XtaskError;
use crate::files::remove_file;
use crate::library_store::LibraryStore;

#[derive(Debug, Default)]
pub(super) struct BatchOutcome {
    pub stored_version_count: usize,
    pub failed_versions: Vec<GameVersion>,
}

pub(super) fn fetch_and_store(
    store: &LibraryStore,
    fetcher: &DepotFetcher<'_>,
    resolved: Vec<(GameVersion, DepotManifest)>,
) -> Result<BatchOutcome, XtaskError> {
    let mut outcome = BatchOutcome::default();
    let mut copies = store.copies()?;
    let mut missing: BTreeMap<(GameLibrary, Sha1), (DepotManifestId, ManifestFile)> =
        BTreeMap::new();
    for (_, manifest) in &resolved {
        for file in &manifest.files {
            if copies.sha256(file)?.is_none() {
                missing
                    .entry((file.library, file.sha1))
                    .or_insert_with(|| (manifest.manifest_id, file.clone()));
            }
        }
    }
    if !missing.is_empty() {
        let job: Vec<(DepotManifestId, &ManifestFile)> = missing
            .values()
            .map(|(manifest_id, file)| (*manifest_id, file))
            .collect();
        let directory = fetcher.download(&job)?;
        for (_, file) in missing.values() {
            let path = directory.join(file.sha1.to_string());
            if !path.is_file() {
                continue;
            }
            let sha256 = store.add(&path, file)?;
            remove_file(&path)?;
            copies.insert(file, sha256);
        }
    }
    for (game_version, manifest) in resolved {
        let sha256: Option<BTreeMap<GameLibrary, Sha256>> = manifest
            .files
            .iter()
            .map(|file| {
                copies
                    .sha256(file)
                    .map(|sha256| sha256.map(|sha256| (file.library, sha256)))
            })
            .collect::<Result<_, _>>()?;
        match sha256 {
            Some(sha256) => {
                store.record(game_version, &manifest, &sha256)?;
                outcome.stored_version_count += 1;
            }
            None => outcome.failed_versions.push(game_version),
        }
    }
    Ok(outcome)
}
