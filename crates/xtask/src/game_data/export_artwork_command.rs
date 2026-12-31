mod abilities;
mod convert;
pub(super) mod qualification;
pub(super) mod release;
mod replay_maps;
mod selection;
#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use soular_game_data::{ArtworkManifest, ArtworkRelease, AssetsManifest};
use soular_store::Stores;

use self::selection::SelectedArtwork;
use super::fetch_assets_command::{AssetStore, ENGLISH_ITEM_NAMES, SEASONAL_ITEM_NAMES, invalid};
use crate::cli::ExportArtworkArguments;
use crate::error::{FileError, XtaskError};
use crate::files::{create_directory, read_text, write_line};
use crate::schema_builder::refuse_if_steam_runs;

pub(crate) fn export_artwork(
    workspace: &Path,
    arguments: &ExportArtworkArguments,
    output: &mut impl Write,
) -> Result<(), XtaskError> {
    refuse_if_steam_runs()?;
    let stores = Stores::in_workspace(workspace);
    let root = stores.root();
    let scratch = export_directory(workspace, arguments.output.as_deref())?;
    let candidate = scratch.path().join("candidate");
    let pinned = if !arguments.should_write_release && arguments.game_version.is_none() {
        Some(
            ArtworkRelease::open(workspace)
                .map_err(|error| invalid(workspace, error.to_string()))?
                .0,
        )
    } else {
        None
    };
    let release::Recipe {
        build,
        converter,
        identity,
        receipts,
    } = release::recipe(
        root,
        arguments.game_version,
        &arguments.source2_viewer,
        pinned.as_ref(),
    )?;
    let mut general = SelectedArtwork::new(build);
    let replay = replay_maps::collect(
        root,
        receipts.keys().rev().copied(),
        &converter,
        scratch.path(),
        &mut general,
    )?;
    let files = convert::export(
        root,
        &converter,
        scratch.path(),
        &candidate,
        &general.assets,
    )?;
    let manifest = ArtworkManifest {
        game_version: build,
        content_manifest_id: receipts[&build].content_manifest_id,
        assets: files,
        hero_art: general.hero_art,
        replay_maps: replay.maps,
        shop_items: replay.shop_items,
        signature_abilities: replay.abilities,
    };
    let record = ArtworkRelease::write(&candidate, &manifest, identity, receipts)
        .map_err(|error| invalid(&candidate, error.to_string()))?;
    if pinned.as_ref().is_some_and(|pin| pin != &record) {
        return Err(invalid(
            &candidate,
            "export differs from the pinned artwork release",
        ));
    }
    qualification::verify(root, &manifest, record.builds.keys().copied())?.report(output)?;
    if arguments.should_write_release {
        record
            .publish(&candidate, workspace)
            .map_err(|error| invalid(workspace, error.to_string()))?;
    } else if let Some(path) = &arguments.output {
        fs::rename(&candidate, path).map_err(|source| FileError::FileUnwritable {
            path: path.clone(),
            source,
        })?;
    }
    write_line(
        output,
        &format!(
            "{build}: verified artwork release {}",
            record.manifest_sha256
        ),
    )
}

fn export_directory(
    workspace: &Path,
    output: Option<&Path>,
) -> Result<tempfile::TempDir, XtaskError> {
    let parent = if let Some(path) = output {
        let file = path
            .file_name()
            .ok_or_else(|| invalid(path, "expected a new preview directory"))?;
        let parent = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let parent = parent
            .canonicalize()
            .map_err(|source| FileError::FileUnreadable {
                path: parent.to_owned(),
                source,
            })?;
        let root = workspace
            .canonicalize()
            .map_err(|source| FileError::FileUnreadable {
                path: workspace.to_owned(),
                source,
            })?;
        let destination = parent.join(file);
        if ["stores", "demos", "game", "research-output", ".git"]
            .iter()
            .any(|directory| destination.starts_with(root.join(directory)))
        {
            return Err(invalid(
                path,
                "choose a preview directory outside the workspace stores and archives",
            ));
        }
        if destination.symlink_metadata().is_ok() {
            return Err(invalid(path, "the preview directory already exists"));
        }
        parent
    } else {
        let parent = workspace.join("target/scratch");
        create_directory(&parent)?;
        parent
    };
    tempfile::tempdir_in(&parent).map_err(|source| {
        FileError::FileUnwritable {
            path: parent,
            source,
        }
        .into()
    })
}

fn item_name_sources(assets: &AssetsManifest) -> impl Iterator<Item = &'static str> {
    std::iter::once(ENGLISH_ITEM_NAMES).chain(
        assets
            .files
            .contains_key(SEASONAL_ITEM_NAMES)
            .then_some(SEASONAL_ITEM_NAMES),
    )
}

fn item_names(
    archive: &mut AssetStore<'_>,
    assets: &AssetsManifest,
    path: &Path,
    include: impl Fn(&str) -> bool,
) -> Result<BTreeMap<String, String>, XtaskError> {
    let mut names = BTreeMap::new();
    for source in item_name_sources(assets) {
        let file = localization_source(archive, assets, path, source)?;
        let entries = soular_game_data::english_localization(&read_text(&file)?, &include)
            .map_err(|error| invalid(&file, error.to_string()))?;
        for (key, value) in entries {
            if names.get(&key).is_some_and(|other| other != &value) {
                return Err(invalid(
                    &file,
                    format!("conflicting English names for {key}"),
                ));
            }
            names.insert(key, value);
        }
    }
    Ok(names)
}

fn localization_source(
    archive: &mut AssetStore<'_>,
    assets: &AssetsManifest,
    path: &Path,
    name: &str,
) -> Result<PathBuf, XtaskError> {
    let source = assets
        .files
        .get(name)
        .ok_or_else(|| invalid(path, format!("missing {name}")))?;
    archive.verify_source(name, source)
}
