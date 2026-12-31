use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;

use soular_definitions::{GameDataStore, VersionEntry, VersionTable, module_name};
use soular_ids::{GameVersion, Sha256};
use soular_store::{ManifestKind, Stores};

use crate::error::{FileError, LibraryError, XtaskError};
use crate::files::write_line;
use crate::game_data::fetch_assets_command::AssetStore;
use crate::library_store::LibraryStore;

pub(crate) fn list(store: &GameDataStore, output: &mut impl Write) -> Result<(), XtaskError> {
    let versions = VersionTable::from_directory(store.stores().root())?;
    let proto_sets = first_version_by_hash(&versions, |entry| &entry.proto_set_sha256);
    let type_sets = first_version_by_hash(&versions, |entry| &entry.type_set_sha256);
    let schemas = first_version_by_hash(&versions, |entry| &entry.schema_bundle_sha256);
    let aliases = first_version_by_hash(&versions, |entry| &entry.aliases_sha256);
    let stores = Stores::new(store.stores().root());
    let libraries = LibraryStore::new(stores.root()).versions()?;
    let available_assets = builds_with(&stores, ManifestKind::Assets)?;
    let artwork_builds = builds_with(&stores, ManifestKind::Artwork)?;
    let builds: BTreeSet<_> = versions
        .entries()
        .keys()
        .chain(libraries.keys())
        .chain(available_assets.iter())
        .chain(artwork_builds.iter())
        .copied()
        .collect();
    let archive = AssetStore::new(stores.root());
    write_line(
        output,
        &format!(
            "{:<8} {:<8} {:<9} {:<8} {:<10} {:<10} {:<10} {:<10} DEPOT MANIFEST",
            "VERSION",
            "ARCHIVE",
            "SOURCES",
            "ARTWORK",
            "PROTO SET",
            "TYPE SET",
            "SCHEMA",
            "ALIASES"
        ),
    )?;
    for build in &builds {
        let modules = versions.get(*build).map_or_else(
            || std::array::from_fn(|_| "-".to_owned()),
            |entry| {
                [
                    proto_sets[&entry.proto_set_sha256],
                    type_sets[&entry.type_set_sha256],
                    schemas[&entry.schema_bundle_sha256],
                    aliases[&entry.aliases_sha256],
                ]
                .map(module_name)
            },
        );
        let manifest = libraries.get(build).copied();
        let definitions = versions.get(*build);
        if let (Some(manifest), Some(definitions)) = (manifest, definitions)
            && manifest != definitions.library_manifest_id
        {
            return Err(LibraryError::InvalidLibraryManifest {
                path: stores.manifest(*build, ManifestKind::Libraries),
            }
            .into());
        }
        let sources = if available_assets.contains(build) {
            let assets = archive.read_version(*build, None)?;
            if assets.presentation_locales.is_some() {
                "localized"
            } else if assets.presentation.is_some() {
                "base"
            } else {
                "-"
            }
        } else {
            "-"
        };
        let depot = manifest
            .or_else(|| definitions.map(|entry| entry.library_manifest_id))
            .map_or_else(|| "-".to_owned(), |id| id.to_string());
        write_line(
            output,
            &format!(
                "{:<8} {:<8} {:<9} {:<8} {:<10} {:<10} {:<10} {:<10} {depot}",
                build.0,
                if manifest.is_some() { "DLLs" } else { "-" },
                sources,
                if artwork_builds.contains(build) {
                    "yes"
                } else {
                    "-"
                },
                modules[0],
                modules[1],
                modules[2],
                modules[3],
            ),
        )?;
    }
    write_line(
        output,
        &format!(
            "{} recorded builds, {} with libraries, {} supported, {} with asset archives",
            builds.len(),
            libraries.len(),
            versions.entries().len(),
            available_assets.len()
        ),
    )
}

fn first_version_by_hash(
    versions: &VersionTable,
    digest: fn(&VersionEntry) -> &Sha256,
) -> BTreeMap<&Sha256, GameVersion> {
    let mut first_versions = BTreeMap::new();
    for (version, entry) in versions.entries() {
        first_versions.entry(digest(entry)).or_insert(*version);
    }
    first_versions
}

fn builds_with(stores: &Stores, kind: ManifestKind) -> Result<BTreeSet<GameVersion>, XtaskError> {
    Ok(stores
        .manifests(kind)
        .map_err(|source| FileError::FileUnreadable {
            path: stores.versions(),
            source,
        })?
        .into_iter()
        .map(|(version, _)| version)
        .collect())
}
