use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::Command;

use soular_definitions::canonical_json;
use soular_game_data::{ABILITIES_RESOURCE_PATH, HEROES_RESOURCE_PATH};
use soular_game_data::{
    ArtworkConverter, ArtworkInputs, ArtworkRelease, AssetsManifest, manifest_path,
};
use soular_ids::{GameVersion, Sha256};
use soular_store::{ManifestKind, Stores};

use super::replay_maps::{GENERIC_DATA, NPC_UNITS};
use crate::error::{FileError, ProgramError, XtaskError};
use crate::files::directory_entries;
use crate::game_data::fetch_assets_command::{ENGLISH_HERO_LOCALIZATION, invalid};

pub(super) struct Recipe {
    pub build: GameVersion,
    pub converter: PathBuf,
    pub identity: ArtworkConverter,
    pub receipts: BTreeMap<GameVersion, ArtworkInputs>,
}

pub(super) fn recipe(
    root: &Path,
    general_build: Option<GameVersion>,
    program: &Path,
    pinned: Option<&ArtworkRelease>,
) -> Result<Recipe, XtaskError> {
    let builds = match pinned {
        Some(pin) => pin.builds.keys().copied().collect(),
        None => supported_builds(root)?,
    };
    let build = general_build
        .or_else(|| pinned.map(|pin| pin.game_version))
        .or_else(|| builds.last().copied())
        .ok_or_else(|| invalid(root, "no supported game builds"))?;
    if !builds.contains(&build) {
        return Err(invalid(
            root,
            format!("{build} has no supported definitions"),
        ));
    }
    let converter = converter_path(program)?;
    let identity = converter_identity(&converter)?;
    let receipts = builds
        .iter()
        .map(|&build| Ok((build, inputs(root, build)?)))
        .collect::<Result<BTreeMap<_, _>, XtaskError>>()?;
    if let Some(pin) = pinned {
        if pin.converter != identity {
            return Err(invalid(
                &converter,
                "converter differs from the pinned release",
            ));
        }
        for (build, receipt) in &receipts {
            if pin.builds.get(build) != Some(receipt) {
                return Err(invalid(
                    root,
                    format!("source inputs differ for build {build}"),
                ));
            }
        }
    }
    Ok(Recipe {
        build,
        converter,
        identity,
        receipts,
    })
}

pub(in crate::game_data) fn supported_builds(
    root: &Path,
) -> Result<BTreeSet<GameVersion>, XtaskError> {
    let stores = Stores::new(root);
    Ok(stores
        .manifests(ManifestKind::Definitions)
        .map_err(|source| FileError::FileUnreadable {
            path: stores.versions(),
            source,
        })?
        .into_iter()
        .map(|(build, _)| build)
        .collect())
}

pub(in crate::game_data) fn inputs(
    root: &Path,
    build: GameVersion,
) -> Result<ArtworkInputs, XtaskError> {
    let path = manifest_path(root, build);
    let archive =
        AssetsManifest::open(root, build).map_err(|error| invalid(&path, error.to_string()))?;
    let presentation = archive
        .presentation
        .as_ref()
        .ok_or_else(|| invalid(&path, "missing presentation sources"))?;
    let catalog = archive
        .catalog
        .as_ref()
        .ok_or_else(|| invalid(&path, "missing gameplay catalog"))?;
    let mut resources = BTreeMap::new();
    for name in [
        GENERIC_DATA,
        NPC_UNITS,
        HEROES_RESOURCE_PATH,
        ABILITIES_RESOURCE_PATH,
    ] {
        let source = catalog
            .resources
            .get(name)
            .ok_or_else(|| invalid(&path, format!("missing {name}")))?;
        resources.insert(name, source.value_sha256);
    }
    for name in std::iter::once(ENGLISH_HERO_LOCALIZATION).chain(super::item_name_sources(&archive))
    {
        let source = archive
            .files
            .get(name)
            .ok_or_else(|| invalid(&path, format!("missing {name}")))?;
        resources.insert(name, source.sha256);
    }
    let receipt = canonical_json(&(
        &presentation.packages,
        presentation.bindings_sha256,
        resources,
    ))?;
    Ok(ArtworkInputs {
        content_manifest_id: archive.content_manifest_id,
        inputs_sha256: Sha256::from_content(receipt.as_bytes()),
    })
}

pub(super) fn converter_path(program: &Path) -> Result<PathBuf, XtaskError> {
    let candidate = if program.components().count() == 1 {
        std::env::var_os("PATH").and_then(|paths| {
            std::env::split_paths(&paths)
                .map(|dir| {
                    let path = dir.join(program);
                    if cfg!(windows) && path.extension().is_none() {
                        path.with_extension(std::env::consts::EXE_EXTENSION)
                    } else {
                        path
                    }
                })
                .find(|file| file.is_file())
        })
    } else {
        Some(program.to_owned())
    };
    candidate
        .and_then(|path| fs::canonicalize(path).ok())
        .ok_or_else(|| invalid(program, "cannot locate Source 2 Viewer executable"))
}

fn converter_identity(executable: &Path) -> Result<ArtworkConverter, XtaskError> {
    let output = Command::new(executable)
        .arg("--version")
        .output()
        .map_err(|source| ProgramError::ProgramUnavailable {
            program: executable.display().to_string(),
            source,
        })?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let version = stdout
        .lines()
        .find_map(|line| line.strip_prefix("Version: "))
        .filter(|value| !value.is_empty() && output.status.success())
        .ok_or_else(|| invalid(executable, "Source 2 Viewer did not report its version"))?;
    let mut files = BTreeMap::new();
    let directory = executable
        .parent()
        .ok_or_else(|| invalid(executable, "missing converter directory"))?;
    for path in directory_entries(directory)? {
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or_else(|| invalid(&path, "invalid converter filename"))?;
        if path != executable
            && !matches!(
                path.extension().and_then(|s| s.to_str()),
                Some("so" | "dylib" | "dll")
            )
            && !name.contains(".so.")
        {
            continue;
        }
        let (digest, _) = File::open(&path)
            .and_then(Sha256::from_reader)
            .map_err(|source| FileError::FileUnreadable {
                path: path.clone(),
                source,
            })?;
        files.insert(name.to_owned(), digest);
    }
    Ok(ArtworkConverter {
        version: version.to_owned(),
        platform: format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH),
        files,
    })
}
