use std::collections::BTreeSet;
use std::io::Write;
use std::path::Path;

use soular_definitions::{GameDataStore, VersionTable};

use crate::cli::CompleteLibrariesArguments;
use crate::depot_fetcher::DepotFetcher;
use crate::error::{GameDataError, LibraryError, XtaskError};
use crate::files::write_line;
use crate::library_store::LibraryStore;
use crate::paths::FETCHER_WORK_DIRECTORY;

pub(crate) fn complete_libraries(
    store: &LibraryStore,
    game_data: &GameDataStore,
    workspace_root: &Path,
    arguments: &CompleteLibrariesArguments,
    output: &mut impl Write,
) -> Result<(), XtaskError> {
    let versions = VersionTable::from_directory(game_data.stores().root())?;
    let selected: BTreeSet<_> = if arguments.game_versions.is_empty() {
        versions.entries().keys().copied().collect()
    } else {
        arguments.game_versions.iter().copied().collect()
    };
    if selected.is_empty() {
        return Err(GameDataError::NoGameVersions {
            selection: "imported versions for source archives",
        }
        .into());
    }
    let mut pending = Vec::new();
    for version in &selected {
        let entry = versions
            .get(*version)
            .ok_or(GameDataError::UnknownGameVersion {
                game_version: *version,
            })?;
        store.require_version(*version, entry.library_manifest_id)?;
        if !store.has_all_source_libraries(*version)? {
            write_line(
                output,
                &format!(
                    "{version}: incomplete source libraries, manifest {}",
                    entry.library_manifest_id
                ),
            )?;
            pending.push((*version, entry.library_manifest_id));
        }
    }
    write_line(
        output,
        &format!(
            "{} selected versions, {} incomplete source archives",
            selected.len(),
            pending.len()
        ),
    )?;
    if pending.is_empty() {
        return Ok(());
    }
    if arguments.is_check_only {
        return Err(LibraryError::IncompleteSourceLibraries {
            game_versions: pending.into_iter().map(|(version, _)| version).collect(),
        }
        .into());
    }
    let steam_username = arguments.steam_login.steam_username()?;
    let program = arguments
        .depot_fetcher
        .as_deref()
        .ok_or(LibraryError::DepotFetcherRequired)?;
    let work_root = workspace_root.join(FETCHER_WORK_DIRECTORY);
    let fetcher = DepotFetcher {
        program,
        steam_username,
        work_root: &work_root,
    };
    let ids: Vec<_> = pending
        .iter()
        .map(|&(_, manifest_id)| manifest_id)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let listings = fetcher.listings(&ids)?;
    let mut unavailable = Vec::new();
    let mut resolved = Vec::new();
    for (version, manifest_id) in pending {
        if let Some(Some(manifest)) = listings.get(&manifest_id) {
            resolved.push((version, manifest.clone()));
        } else {
            unavailable.push(version);
        }
    }
    let outcome = super::batch_fetch::fetch_and_store(store, &fetcher, resolved)?;
    unavailable.extend(outcome.failed_versions);
    write_line(
        output,
        &format!(
            "{} source archives completed, {} unavailable",
            outcome.stored_version_count,
            unavailable.len()
        ),
    )?;
    if !unavailable.is_empty() {
        return Err(LibraryError::IncompleteLibraryFetch {
            game_versions: unavailable,
        }
        .into());
    }
    Ok(())
}
