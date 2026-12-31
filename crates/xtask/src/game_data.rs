mod batch_fetch;
mod build_schema_command;
mod checkout_command;
mod complete_libraries_command;
mod diff_command;
mod export_artwork_command;
mod export_gameplay_command;
mod fetch_assets_command;
mod fetch_history_command;
mod fetch_libraries_command;
mod gc_command;
mod import_gameplay_command;
mod import_presentation_command;
mod import_replay_command;
mod list_command;
mod native_import;
mod plan_sync_command;
mod refresh_sources_command;
mod show_command;
mod source_import;
mod verify_artwork_command;
mod verify_command;
mod verify_presentation_command;
mod verify_vdata_command;

use soular_definitions::{GameDataStore, VersionEntry, VersionTable};
use soular_ids::GameVersion;

use crate::error::{GameDataError, XtaskError};

pub(crate) use build_schema_command::build_schema;
pub(crate) use checkout_command::checkout;
pub(crate) use complete_libraries_command::complete_libraries;
pub(crate) use diff_command::diff;
pub(crate) use export_artwork_command::export_artwork;
pub(crate) use export_gameplay_command::export_gameplay;
pub(crate) use fetch_assets_command::fetch_assets;
pub(crate) use fetch_history_command::fetch_history;
pub(crate) use fetch_libraries_command::fetch_libraries;
pub(crate) use gc_command::{GcMode, remove_unreferenced};
pub(crate) use import_gameplay_command::import_gameplay;
pub(crate) use import_presentation_command::import_presentation;
pub(crate) use import_replay_command::{LinkedLibraries, import_replay};
pub(crate) use list_command::list;
pub(crate) use plan_sync_command::plan_sync;
pub(crate) use refresh_sources_command::refresh_sources;
pub(crate) use show_command::show;
pub(crate) use verify_artwork_command::{verify_artwork, verify_tracked_artwork};
pub(crate) use verify_command::verify;
pub(crate) use verify_presentation_command::verify_presentation;
pub(crate) use verify_vdata_command::verify_vdata;

const MINIMAP_STYLE: &str = "panorama/styles/hud_minimap.vcss_c";

pub(super) fn version_entry(
    store: &GameDataStore,
    game_version: GameVersion,
) -> Result<VersionEntry, XtaskError> {
    VersionTable::from_directory(store.stores().root())?
        .get(game_version)
        .cloned()
        .ok_or_else(|| GameDataError::UnknownGameVersion { game_version }.into())
}

fn minimap_style_rules(source: &str) -> impl Iterator<Item = (&str, &str)> {
    source
        .split('}')
        .filter_map(|rule| rule.rsplit_once('{'))
        .flat_map(|(selectors, declarations)| {
            selectors
                .rsplit(';')
                .next()
                .unwrap_or(selectors)
                .split(',')
                .map(str::trim)
                .filter(|selector| !selector.is_empty())
                .map(move |selector| (selector, declarations))
        })
}

#[cfg(test)]
mod tests {
    mod archive;

    use std::collections::{BTreeMap, BTreeSet};

    use soular_definitions::{GameData, StoredFile};
    use soular_test_support::TemporaryDirectory;
    use soular_test_support::TestResult;

    use super::checkout_command::{
        CHECKOUT_PROTO_OPTIONS_FILE_NAME, CHECKOUT_PROTO_SOURCE_FILE_NAME,
        CHECKOUT_SEND_TABLES_FILE_NAME, CHECKOUT_VERSION_FILE_NAME, DESCRIPTOR_EXTENSION,
        PROTO_DESCRIPTORS_DIRECTORY, PROTOS_DIRECTORY, checkout_definitions,
    };
    use soular_definitions::{
        ALIASES_FILE_NAME, DataKind, FIELD_TYPES_FILE_NAME, NamedKind, ProtoSetBundle,
        ProtoSourceBundle, QuantizedFloatAlias, SchemaBundle, StoreReference, TYPES_FILE_NAME,
    };

    use super::*;
    use crate::paths::workspace_stores;

    fn copy(
        from: &GameDataStore,
        to: &GameDataStore,
        reference: &StoreReference,
    ) -> TestResult<StoredFile> {
        let bytes = from.read_named(reference.kind, &reference.name, &reference.sha256)?;
        Ok(to.write_named(reference.kind, &reference.name, &bytes)?)
    }

    fn store_with_one_version(
        name: &str,
    ) -> TestResult<(TemporaryDirectory, GameDataStore, GameVersion)> {
        let game_data = GameData::from_directory(workspace_stores().root())?;
        let (game_version, entry) = game_data
            .versions
            .entries()
            .iter()
            .next_back()
            .ok_or("stores/definitions/ has no game version")?;
        let scratch = TemporaryDirectory::new(&format!("xtask-game-data-{name}"))?;
        let store = GameDataStore::new(scratch.path());
        let real = &game_data.store;
        for reference in real.version_files(entry)? {
            copy(real, &store, &reference)?;
        }
        VersionTable::default().write_entry(scratch.path(), *game_version, entry.clone())?;
        Ok((scratch, store, *game_version))
    }

    struct VerifyReport {
        is_valid: bool,
        output: String,
    }

    fn verify_output(store: &GameDataStore) -> VerifyReport {
        let mut output = Vec::new();
        let is_valid = verify(store, &mut output).is_ok();
        VerifyReport {
            is_valid,
            output: String::from_utf8_lossy(&output).into_owned(),
        }
    }

    #[test]
    fn a_file_no_version_uses_is_reported_and_removed_by_gc() -> TestResult {
        let (_scratch, store, _) = store_with_one_version("unused")?;
        let report = verify_output(&store);
        assert!(report.is_valid, "{}", report.output);
        let unused = store.write(DataKind::Aliases, b"[]\n")?;
        let VerifyReport { is_valid, output } = verify_output(&store);
        assert!(!is_valid);
        assert!(
            output.contains("is not used by any game version"),
            "{output}"
        );
        remove_unreferenced(&store, GcMode::Apply, &mut Vec::new())?;
        assert!(!store.path(DataKind::Aliases, &unused.sha256).exists());
        assert!(verify_output(&store).is_valid);
        Ok(())
    }

    #[test]
    fn a_partial_file_of_the_asset_store_is_reported_and_removed_by_gc() -> TestResult {
        let (_scratch, store, _) = store_with_one_version("asset-partial")?;
        let directory = store.stores().asset_members().join("icon.vtex_c");
        std::fs::create_dir_all(&directory)?;
        let partial = directory.join(".resource.partial");
        let stored = directory.join(soular_ids::Sha256::from_content(b"icon").to_string());
        std::fs::write(&partial, b"interrupted")?;
        std::fs::write(&stored, b"icon")?;
        let mut output = Vec::new();
        remove_unreferenced(&store, GcMode::Report, &mut output)?;
        let output = String::from_utf8(output)?;
        assert!(
            output.contains(&format!("unreferenced {}", partial.display())),
            "{output}"
        );
        assert!(partial.exists());
        remove_unreferenced(&store, GcMode::Apply, &mut Vec::new())?;
        assert!(!partial.exists());
        assert!(stored.exists());
        Ok(())
    }

    #[test]
    fn a_stored_file_changed_on_disk_is_reported() -> TestResult {
        let (_scratch, store, game_version) = store_with_one_version("changed")?;
        let entry = version_entry(&store, game_version)?;
        let path = store.path(DataKind::TypeSet, &entry.type_set_sha256);
        let mut bytes = std::fs::read(&path)?;
        bytes.push(b'\n');
        soular_store::remove_object(&path)?;
        std::fs::write(&path, bytes)?;
        let VerifyReport { is_valid, output } = verify_output(&store);
        assert!(!is_valid);
        assert!(output.contains("should have SHA-256"), "{output}");
        Ok(())
    }

    #[test]
    fn a_file_in_another_form_than_its_canonical_one_is_reported() -> TestResult {
        let (scratch, store, game_version) = store_with_one_version("form")?;
        let mut entry = version_entry(&store, game_version)?;
        let aliases: Vec<QuantizedFloatAlias> =
            store.read_json(DataKind::Aliases, &entry.aliases_sha256)?;
        let compact = serde_json::to_string(&aliases)?;
        entry.aliases_sha256 = store.write(DataKind::Aliases, compact.as_bytes())?.sha256;
        VersionTable::default().write_entry(scratch.path(), game_version, entry)?;
        remove_unreferenced(&store, GcMode::Apply, &mut Vec::new())?;
        let VerifyReport { is_valid, output } = verify_output(&store);
        assert!(!is_valid);
        assert!(output.contains("is not in its canonical form"), "{output}");
        Ok(())
    }

    #[test]
    fn a_checkout_replaces_an_earlier_checkout_and_nothing_else() -> TestResult {
        let (scratch, store, game_version) = store_with_one_version("checkout-twice")?;
        let directory = scratch.path().join("checkout");
        checkout_definitions(&store, game_version, &directory, &mut Vec::new())?;
        checkout_definitions(&store, game_version, &directory, &mut Vec::new())?;
        let unrelated = scratch.path().join("unrelated");
        std::fs::create_dir_all(&unrelated)?;
        std::fs::write(unrelated.join("notes.txt"), b"keep me")?;
        assert!(matches!(
            checkout_definitions(&store, game_version, &unrelated, &mut Vec::new()),
            Err(XtaskError::GameData(
                GameDataError::CheckoutDirectoryNotEmpty { .. }
            ))
        ));
        assert_eq!(std::fs::read(unrelated.join("notes.txt"))?, b"keep me");
        Ok(())
    }

    #[test]
    fn a_directory_that_only_uses_the_names_of_a_checkout_is_refused() -> TestResult {
        let (scratch, store, game_version) = store_with_one_version("checkout-names")?;
        let directory = scratch.path().join("own");
        let notes = directory.join(PROTOS_DIRECTORY).join("notes.txt");
        std::fs::create_dir_all(directory.join(PROTOS_DIRECTORY))?;
        std::fs::write(&notes, b"keep me")?;
        let result = checkout_definitions(&store, game_version, &directory, &mut Vec::new());
        assert!(
            matches!(&result, Err(XtaskError::GameData(GameDataError::CheckoutDirectoryNotEmpty { path })) if *path == directory),
            "{result:?}"
        );
        assert_eq!(std::fs::read(&notes)?, b"keep me");
        Ok(())
    }

    #[test]
    fn a_checkout_with_a_file_added_or_changed_inside_it_is_refused() -> TestResult {
        let (scratch, store, game_version) = store_with_one_version("checkout-added")?;
        let directory = scratch.path().join("checkout");
        checkout_definitions(&store, game_version, &directory, &mut Vec::new())?;
        let added = directory.join(PROTOS_DIRECTORY).join("notes.txt");
        std::fs::write(&added, b"keep me")?;
        let result = checkout_definitions(&store, game_version, &directory, &mut Vec::new());
        assert!(
            matches!(&result, Err(XtaskError::GameData(GameDataError::CheckoutDirectoryNotEmpty { path })) if *path == directory),
            "{result:?}"
        );
        assert_eq!(std::fs::read(&added)?, b"keep me");
        std::fs::remove_file(&added)?;
        let types = directory.join(TYPES_FILE_NAME);
        std::fs::write(&types, b"edited")?;
        let result = checkout_definitions(&store, game_version, &directory, &mut Vec::new());
        assert!(
            matches!(&result, Err(XtaskError::GameData(GameDataError::CheckoutDirectoryNotEmpty { path })) if *path == directory),
            "{result:?}"
        );
        assert_eq!(std::fs::read(&types)?, b"edited");
        Ok(())
    }

    fn add_qualification_files(
        store: &GameDataStore,
        entry: &VersionEntry,
        source: &ProtoSourceBundle,
        expected: &mut BTreeMap<std::path::PathBuf, Vec<u8>>,
    ) -> TestResult {
        for descriptor in source
            .libraries
            .iter()
            .flat_map(|library| &library.descriptors)
        {
            let hash = descriptor.descriptor_sha256;
            expected.insert(
                std::path::Path::new(PROTO_DESCRIPTORS_DIRECTORY)
                    .join(checkout_command::DESCRIPTORS_BY_HASH_DIRECTORY)
                    .join(format!("{hash}.{DESCRIPTOR_EXTENSION}")),
                store.read_named(
                    NamedKind::ProtoDescriptor,
                    &NamedKind::proto_descriptor_name(&descriptor.file_name),
                    &hash,
                )?,
            );
        }
        for (name, kind, hash) in [
            (
                checkout_command::CHECKOUT_MESSAGE_CATALOG_FILE_NAME,
                DataKind::MessageCatalog,
                entry.message_catalog_sha256,
            ),
            (
                checkout_command::CHECKOUT_FIELD_PATH_SOURCE_FILE_NAME,
                DataKind::FieldPathSource,
                entry.field_path_source_sha256,
            ),
        ] {
            expected.insert(std::path::PathBuf::from(name), store.read(kind, &hash)?);
        }
        for hash in &entry.message_sources_sha256 {
            expected.insert(
                std::path::Path::new(checkout_command::MESSAGE_SOURCES_DIRECTORY)
                    .join(format!("{hash}.json")),
                store.read(DataKind::MessageSource, hash)?,
            );
        }
        Ok(())
    }

    #[test]
    fn a_checked_out_version_holds_its_files_under_their_names() -> TestResult {
        let (scratch, store, game_version) = store_with_one_version("checkout")?;
        let directory = scratch.path().join("checkout");
        checkout_definitions(&store, game_version, &directory, &mut Vec::new())?;
        let entry = version_entry(&store, game_version)?;
        let schema = SchemaBundle::from_store(&store, &entry.schema_bundle_sha256)?;
        let mut expected = BTreeMap::new();
        for (name, kind, sha256) in [
            (TYPES_FILE_NAME, DataKind::TypeSet, entry.type_set_sha256),
            (ALIASES_FILE_NAME, DataKind::Aliases, entry.aliases_sha256),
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
        ] {
            expected.insert(std::path::PathBuf::from(name), store.read(kind, &sha256)?);
        }
        expected.insert(
            std::path::PathBuf::from(CHECKOUT_VERSION_FILE_NAME),
            entry.to_json()?.into_bytes(),
        );
        let source_sha256 = entry.proto_source_sha256;
        let source = ProtoSourceBundle::from_store(&store, &source_sha256)?;
        add_qualification_files(&store, &entry, &source, &mut expected)?;
        expected.insert(
            std::path::PathBuf::from(CHECKOUT_PROTO_OPTIONS_FILE_NAME),
            store.read(DataKind::ProtoOptions, &source.descriptor_options_sha256)?,
        );
        expected.insert(
            std::path::PathBuf::from(CHECKOUT_PROTO_SOURCE_FILE_NAME),
            store.read(DataKind::ProtoSource, &source_sha256)?,
        );
        let protos = ProtoSetBundle::from_store(&store, &source.proto_set_sha256)?;
        for (name, reference) in protos.files {
            expected.insert(
                std::path::Path::new(PROTOS_DIRECTORY).join(&name),
                store.read_named(NamedKind::ProtoText, &name, &reference.text_sha256)?,
            );
            expected.insert(
                std::path::Path::new(PROTO_DESCRIPTORS_DIRECTORY)
                    .join(format!("{name}.{DESCRIPTOR_EXTENSION}")),
                store.read_named(
                    NamedKind::ProtoDescriptor,
                    &NamedKind::proto_descriptor_name(&name),
                    &reference.descriptor_sha256,
                )?,
            );
        }
        let mut actual = BTreeSet::new();
        for file in soular_store::files(&directory)? {
            actual.insert(file.strip_prefix(&directory)?.to_path_buf());
        }
        assert_eq!(actual, expected.keys().cloned().collect());
        for (name, bytes) in expected {
            assert_eq!(
                std::fs::read(directory.join(&name))?,
                bytes,
                "{}",
                name.display()
            );
        }
        Ok(())
    }
}
