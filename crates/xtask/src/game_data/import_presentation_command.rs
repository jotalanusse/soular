mod bindings;
mod maps;
mod packages;
mod source;

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::Path;

use serde::Serialize;
use soular_definitions::{GameDataStore, VersionTable, canonical_json};
use soular_game_data::manifest_path;
use soular_game_data::{
    PresentationCatalog, PresentationLocaleManifest, PresentationManifest, PresentationSource,
    bindings_path, package_path,
};
use soular_ids::{DepotManifestId, GameVersion, Sha256};
use soular_store::Stores;

use super::fetch_assets_command::{AssetStore, invalid};
use super::import_gameplay_command::source_revision;
use crate::cli::{ImportPresentationArguments, PresentationVersionArguments};
use crate::error::{GameDataError, XtaskError};
use crate::files::{read_text, server_version, write_line, write_text};
use crate::paths::{STEAM_INFO, game_root};

use self::packages::PackageCache;
use self::source::{BuildSources, MissingFiles, SourceFiles};

pub(super) use bindings::compiled_path;

pub(super) use maps::position as map_position;

pub(crate) fn import_presentation(
    workspace: &Path,
    game_data: &GameDataStore,
    arguments: &ImportPresentationArguments,
    output: &mut impl Write,
) -> Result<(), XtaskError> {
    let stores = Stores::in_workspace(workspace);
    let mut archive = AssetStore::new(stores.root());
    let _lock = archive.lock()?;
    let default_input = workspace.join("stores/presentation");
    let input = arguments.input.as_deref().unwrap_or(&default_input);
    let installation = arguments.game_root.clone().unwrap_or_else(game_root);
    let mut sources = SourceFiles::new(&mut archive, input, &installation);
    let mut missing = MissingFiles::default();
    let locale_manifests = match &arguments.locale_manifests {
        Some(path) => read_locale_manifests(path)?,
        None => BTreeMap::new(),
    };
    let mut missing_locales = MissingFiles::default();
    let mut cache = PackageCache::default();
    for version in selected_versions(game_data, &arguments.versions)? {
        let build = sources.load(version, &mut missing)?;
        let archived_locale = sources.recorded_locale_id(version)?;
        let locale = locale_manifests
            .get(&build.manifest_id)
            .or(archived_locale.as_ref())
            .map(|&id| sources.load_locales(version, id, &mut missing_locales))
            .transpose()?;
        let mut locale_manifest = None;
        if let Some(locale) = locale {
            if !locale.is_complete {
                write_line(
                    output,
                    &format!("{version}: waiting for verified localized archives"),
                )?;
            } else if arguments.write_plan.is_none() && build.is_complete {
                locale_manifest = Some(extract_locale(
                    stores.root(),
                    version,
                    build.manifest_id,
                    locale,
                    &mut cache,
                )?);
            }
        }
        if !build.is_complete {
            write_line(
                output,
                &format!("{version}: waiting for verified presentation sources"),
            )?;
            continue;
        }
        if arguments.write_plan.is_some() {
            write_line(output, &format!("{version}: source files are available"))?;
            continue;
        }
        let base = import_build(stores.root(), version, build, &mut cache)?;
        sources.save(base, locale_manifest)?;
        let path = manifest_path(stores.root(), version);
        let catalog = PresentationCatalog::open(stores.root(), version)
            .map_err(|problem| invalid(&path, problem.to_string()))?;
        let members: usize = catalog
            .packages()
            .values()
            .map(|package| package.members.len())
            .sum();
        write_line(
            output,
            &format!(
                "{version}: {members} visual members in {} packages",
                catalog.packages().len()
            ),
        )?;
    }
    if let Some(path) = &arguments.write_plan {
        write_text(path, &missing.job())?;
        write_line(
            output,
            &format!(
                "{} unique files missing ({} bytes)",
                missing.len(),
                missing.size_bytes()
            ),
        )?;
        if arguments.locale_manifests.is_some() {
            write_text(&path.with_extension("1422451.txt"), &missing_locales.job())?;
            write_line(
                output,
                &format!(
                    "{} unique locale files missing ({} bytes)",
                    missing_locales.len(),
                    missing_locales.size_bytes()
                ),
            )?;
        }
    } else if !missing.is_empty() || !missing_locales.is_empty() {
        return Err(invalid(
            input,
            format!(
                "{} required presentation files are missing",
                missing.len() + missing_locales.len()
            ),
        ));
    }
    Ok(())
}

pub(super) fn selected_versions(
    game_data: &GameDataStore,
    arguments: &PresentationVersionArguments,
) -> Result<BTreeSet<GameVersion>, XtaskError> {
    let versions = VersionTable::from_directory(game_data.stores().root())?;
    if arguments.game_versions.is_empty() {
        return Ok(versions.entries().keys().copied().collect());
    }
    for &version in &arguments.game_versions {
        if versions.get(version).is_none() {
            return Err(GameDataError::UnknownGameVersion {
                game_version: version,
            }
            .into());
        }
    }
    Ok(arguments.game_versions.iter().copied().collect())
}

fn extract_locale(
    root: &Path,
    version: GameVersion,
    content_manifest_id: DepotManifestId,
    locale: BuildSources,
    cache: &mut PackageCache,
) -> Result<PresentationLocaleManifest, XtaskError> {
    let packages = extract_packages(root, &locale, cache)?;
    Ok(PresentationLocaleManifest {
        game_version: version,
        content_manifest_id,
        depot_id: soular_game_data::LOCALE_DEPOT_ID,
        locale_manifest_id: locale.manifest_id,
        packages,
        sources: source_records(locale.files),
    })
}

fn import_build(
    root: &Path,
    version: GameVersion,
    build: BuildSources,
    cache: &mut PackageCache,
) -> Result<PresentationManifest, XtaskError> {
    let steam_info = &build.files[STEAM_INFO].path;
    if server_version(&read_text(steam_info)?) != Some(version) {
        return Err(invalid(
            steam_info,
            format!("expected ServerVersion={version}"),
        ));
    }
    let packages = extract_packages(root, &build, cache)?;
    let bindings = bindings::extract(root, &packages)?;
    Ok(PresentationManifest {
        game_version: version,
        source_revision: source_revision(steam_info)?,
        content_manifest_id: build.manifest_id,
        packages,
        sources: source_records(build.files),
        bindings_sha256: write_object(&bindings, |hash| Ok(bindings_path(root, hash)))?,
    })
}

fn read_locale_manifests(
    path: &Path,
) -> Result<BTreeMap<DepotManifestId, DepotManifestId>, XtaskError> {
    let mut pairs = BTreeMap::new();
    for (index, line) in read_text(path)?.lines().enumerate() {
        let mut fields = line.split_whitespace();
        let Some(content) = fields.next() else {
            continue;
        };
        let locale = fields.next().and_then(|locale| locale.parse().ok());
        if let (Ok(content), Some(locale), None) = (content.parse(), locale, fields.next())
            && pairs.insert(content, locale).is_none()
        {
            continue;
        }
        return Err(invalid(
            path,
            format!(
                "line {} needs one unique content manifest and one locale manifest",
                index + 1
            ),
        ));
    }
    Ok(pairs)
}

fn extract_packages(
    root: &Path,
    build: &BuildSources,
    cache: &mut PackageCache,
) -> Result<BTreeMap<String, Sha256>, XtaskError> {
    build
        .indexes
        .iter()
        .map(|index| Ok((index.clone(), cache.extract(root, build, index)?)))
        .collect()
}

fn source_records(
    files: BTreeMap<String, source::SourceFile>,
) -> BTreeMap<String, PresentationSource> {
    files
        .into_iter()
        .map(|(name, file)| (name, file.source))
        .collect()
}

fn write_object(
    object: &impl Serialize,
    path: impl FnOnce(Sha256) -> Result<std::path::PathBuf, soular_store::InvalidObjectName>,
) -> Result<Sha256, XtaskError> {
    let bytes = canonical_json(object)?;
    let hash = Sha256::from_content(bytes.as_bytes());
    soular_store::write_once(&path(hash)?, bytes.as_bytes())?;
    Ok(hash)
}
