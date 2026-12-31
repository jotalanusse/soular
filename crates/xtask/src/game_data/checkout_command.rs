use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::{Path, PathBuf};

use soular_definitions::{
    ALIASES_FILE_NAME, DataKind, FIELD_TYPES_FILE_NAME, GameDataStore, ProtoSetBundle,
    ProtoSourceBundle, SchemaBundle, StoreReference, TYPES_FILE_NAME, VersionEntry,
};
use soular_ids::{GameVersion, Sha256};

use crate::cli::CheckoutArguments;
use crate::error::{FileError, GameDataError, XtaskError};
use crate::files::{directory_entries, write_line};
use crate::paths::CHECKOUT_DIRECTORY;

use super::version_entry;

pub(super) const CHECKOUT_VERSION_FILE_NAME: &str = "version.json";
pub(super) const CHECKOUT_PROTO_SOURCE_FILE_NAME: &str = "proto-source.json";
pub(super) const CHECKOUT_PROTO_OPTIONS_FILE_NAME: &str = "proto-options.json";
pub(super) const CHECKOUT_MESSAGE_CATALOG_FILE_NAME: &str = "message-catalog.json";
pub(super) const CHECKOUT_FIELD_PATH_SOURCE_FILE_NAME: &str = "field-path-source.json";
pub(super) const MESSAGE_SOURCES_DIRECTORY: &str = "message-sources";
pub(super) const DESCRIPTORS_BY_HASH_DIRECTORY: &str = "by-sha256";
pub(super) const CHECKOUT_SEND_TABLES_FILE_NAME: &str = "send-tables.json";
pub(super) const PROTOS_DIRECTORY: &str = "protos";
pub(super) const PROTO_DESCRIPTORS_DIRECTORY: &str = "proto-descriptors";
pub(super) const DESCRIPTOR_EXTENSION: &str = "binpb";

struct CheckoutFile {
    path: PathBuf,
    reference: StoreReference,
}

struct CheckoutPlan {
    files: Vec<CheckoutFile>,
    proto_file_count: usize,
}

pub(crate) fn checkout(
    workspace_root: &Path,
    store: &GameDataStore,
    arguments: &CheckoutArguments,
    output: &mut impl Write,
) -> Result<(), XtaskError> {
    let game_version = arguments.game_version;
    let directory = arguments.output.clone().unwrap_or_else(|| {
        workspace_root
            .join(CHECKOUT_DIRECTORY)
            .join(game_version.0.to_string())
    });
    if arguments.is_library_checkout || arguments.is_asset_checkout {
        checkout_sources(store, arguments, &directory, output)
    } else {
        checkout_definitions(store, game_version, &directory, output)
    }
}

pub(super) fn checkout_definitions(
    store: &GameDataStore,
    game_version: GameVersion,
    directory: &Path,
    output: &mut impl Write,
) -> Result<(), XtaskError> {
    let entry = version_entry(store, game_version)?;
    let plan = checkout_plan(store, &entry)?;
    remove_earlier_checkout(store, directory)?;
    for file in &plan.files {
        let reference = &file.reference;
        let bytes = store.read_named(reference.kind, &reference.name, &reference.sha256)?;
        soular_store::replace(&directory.join(&file.path), &bytes)?;
    }
    soular_store::replace(
        &directory.join(CHECKOUT_VERSION_FILE_NAME),
        entry.to_json()?.as_bytes(),
    )?;
    write_line(
        output,
        &format!(
            "game version {game_version}: {} proto files, schema, field types, aliases and types copied to {}",
            plan.proto_file_count,
            directory.display()
        ),
    )
}

fn checkout_sources(
    store: &GameDataStore,
    arguments: &CheckoutArguments,
    directory: &Path,
    output: &mut impl Write,
) -> Result<(), XtaskError> {
    use crate::game_data::fetch_assets_command::{AssetStore, invalid};

    if directory.exists() && !directory_entries(directory)?.is_empty() {
        return Err(GameDataError::CheckoutDirectoryNotEmpty {
            path: directory.to_path_buf(),
        }
        .into());
    }
    let build = arguments.game_version;
    if arguments.is_library_checkout {
        crate::library_store::LibraryStore::new(store.stores().root())
            .checkout_version(build, directory)?;
    }
    if arguments.is_asset_checkout {
        let mut archive = AssetStore::new(store.stores().root());
        let manifest = archive.load_version(build, None)?;
        let mut files = manifest.files;
        for (name, source) in manifest
            .presentation
            .into_iter()
            .flat_map(|base| base.sources)
            .chain(
                manifest
                    .presentation_locales
                    .into_iter()
                    .flat_map(|locale| locale.sources),
            )
        {
            if files
                .insert(name, source.clone())
                .is_some_and(|old| old != source)
            {
                return Err(invalid(
                    store.stores().root(),
                    "conflicting source receipts in asset manifest",
                ));
            }
        }
        for (name, source) in files {
            if name
                .split('/')
                .any(|part| part.is_empty() || part == "." || part == "..")
                || name.contains(['\\', ':'])
            {
                return Err(invalid(
                    store.stores().root(),
                    format!("invalid source path {name}"),
                ));
            }
            let from = archive.verify_source(&name, &source)?;
            let to = directory.join(name);
            crate::files::create_directory(to.parent().unwrap_or(directory))?;
            soular_store::copy_out(&from, &to)
                .map_err(|source| FileError::FileUnwritable { path: to, source })?;
        }
    }
    write_line(
        output,
        &format!(
            "game version {build}: sources copied to {}",
            directory.display()
        ),
    )
}

fn checkout_plan(store: &GameDataStore, entry: &VersionEntry) -> Result<CheckoutPlan, XtaskError> {
    let mut files = Vec::new();
    for (name, kind, hash) in [
        (
            CHECKOUT_MESSAGE_CATALOG_FILE_NAME,
            DataKind::MessageCatalog,
            entry.message_catalog_sha256,
        ),
        (
            CHECKOUT_FIELD_PATH_SOURCE_FILE_NAME,
            DataKind::FieldPathSource,
            entry.field_path_source_sha256,
        ),
    ] {
        files.push(stored_file(PathBuf::from(name), kind, hash));
    }
    for hash in &entry.message_sources_sha256 {
        files.push(stored_file(
            Path::new(MESSAGE_SOURCES_DIRECTORY).join(format!("{hash}.json")),
            DataKind::MessageSource,
            *hash,
        ));
    }
    let source = ProtoSourceBundle::from_store(store, &entry.proto_source_sha256)?;
    for descriptor in source
        .libraries
        .iter()
        .flat_map(|library| &library.descriptors)
    {
        let hash = descriptor.descriptor_sha256;
        files.push(CheckoutFile {
            path: Path::new(PROTO_DESCRIPTORS_DIRECTORY)
                .join(DESCRIPTORS_BY_HASH_DIRECTORY)
                .join(format!("{hash}.{DESCRIPTOR_EXTENSION}")),
            reference: StoreReference::proto_descriptor(&descriptor.file_name, hash),
        });
    }
    files.push(stored_file(
        PathBuf::from(CHECKOUT_PROTO_SOURCE_FILE_NAME),
        DataKind::ProtoSource,
        entry.proto_source_sha256,
    ));
    files.push(stored_file(
        PathBuf::from(CHECKOUT_PROTO_OPTIONS_FILE_NAME),
        DataKind::ProtoOptions,
        source.descriptor_options_sha256,
    ));
    let proto_set_sha256 = source.proto_set_sha256;
    let bundle = ProtoSetBundle::from_store(store, &proto_set_sha256)?;
    for (path, reference) in &bundle.files {
        files.push(CheckoutFile {
            path: Path::new(PROTOS_DIRECTORY).join(path),
            reference: StoreReference::proto_text(path, reference.text_sha256),
        });
    }
    for (path, reference) in &bundle.files {
        files.push(CheckoutFile {
            path: Path::new(PROTO_DESCRIPTORS_DIRECTORY)
                .join(format!("{path}.{DESCRIPTOR_EXTENSION}")),
            reference: StoreReference::proto_descriptor(path, reference.descriptor_sha256),
        });
    }
    let schema = SchemaBundle::from_store(store, &entry.schema_bundle_sha256)?;
    for (file_name, kind, sha256) in [
        (
            CHECKOUT_SEND_TABLES_FILE_NAME,
            DataKind::SendTables,
            schema.send_tables_sha256,
        ),
        (
            FIELD_TYPES_FILE_NAME,
            DataKind::FieldTypes,
            schema.field_types_sha256,
        ),
        (ALIASES_FILE_NAME, DataKind::Aliases, entry.aliases_sha256),
        (TYPES_FILE_NAME, DataKind::TypeSet, entry.type_set_sha256),
    ] {
        files.push(stored_file(PathBuf::from(file_name), kind, sha256));
    }
    Ok(CheckoutPlan {
        files,
        proto_file_count: bundle.files.len(),
    })
}

fn stored_file(path: PathBuf, kind: DataKind, sha256: Sha256) -> CheckoutFile {
    CheckoutFile {
        path,
        reference: StoreReference::new(kind, sha256),
    }
}

fn remove_earlier_checkout(store: &GameDataStore, directory: &Path) -> Result<(), XtaskError> {
    if !directory.exists() || directory_entries(directory)?.is_empty() {
        return Ok(());
    }
    if !is_earlier_checkout(store, directory)? {
        return Err(GameDataError::CheckoutDirectoryNotEmpty {
            path: directory.to_path_buf(),
        }
        .into());
    }
    std::fs::remove_dir_all(directory).map_err(|source| {
        FileError::FileUnwritable {
            path: directory.to_path_buf(),
            source,
        }
        .into()
    })
}

fn is_earlier_checkout(store: &GameDataStore, directory: &Path) -> Result<bool, XtaskError> {
    let Ok(version) = std::fs::read(directory.join(CHECKOUT_VERSION_FILE_NAME)) else {
        return Ok(false);
    };
    let Ok(entry) = serde_json::from_slice::<VersionEntry>(&version) else {
        return Ok(false);
    };
    if entry.to_json()?.as_bytes() != version {
        return Ok(false);
    }
    let Ok(plan) = checkout_plan(store, &entry) else {
        return Ok(false);
    };
    let mut expected: BTreeMap<PathBuf, Sha256> = plan
        .files
        .into_iter()
        .map(|file| (file.path, file.reference.sha256))
        .collect();
    expected.insert(
        PathBuf::from(CHECKOUT_VERSION_FILE_NAME),
        Sha256::from_content(&version),
    );
    let Some(found) = files_below(directory)? else {
        return Ok(false);
    };
    if found.len() != expected.len() || !found.iter().all(|path| expected.contains_key(path)) {
        return Ok(false);
    }
    for (path, sha256) in expected {
        match soular_store::verify_file(&directory.join(path), sha256, None) {
            Err(soular_store::ReadError::Sha256Mismatch { .. }) => return Ok(false),
            result => result?,
        }
    }
    Ok(true)
}

fn files_below(directory: &Path) -> Result<Option<BTreeSet<PathBuf>>, XtaskError> {
    let mut files = BTreeSet::new();
    let mut pending = vec![directory.to_path_buf()];
    while let Some(parent) = pending.pop() {
        let entries = directory_entries(&parent)?;
        if entries.is_empty() {
            return Ok(None);
        }
        for path in entries {
            let kind = std::fs::symlink_metadata(&path)
                .map_err(|source| FileError::FileUnreadable {
                    path: path.clone(),
                    source,
                })?
                .file_type();
            if kind.is_dir() {
                pending.push(path);
            } else if kind.is_file() {
                let Ok(relative) = path.strip_prefix(directory) else {
                    return Ok(None);
                };
                files.insert(relative.to_path_buf());
            } else {
                return Ok(None);
            }
        }
    }
    Ok(Some(files))
}
