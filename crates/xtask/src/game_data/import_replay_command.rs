use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;

use soular_definitions::TYPES_FILE_NAME;
use soular_definitions::{
    DeclaredTypes, DefinitionsError, GameDataStore, OLDEST_SUPPORTED_GAME_VERSION, StoredFile,
    TypeSet, VersionTable,
};
use soular_ids::{GameVersion, Sha256};
use soular_jobs::ResourceLimits;

use crate::cli::ImportReplayArguments;
use crate::error::{FileError, SchemaImportError, XtaskError};
use crate::library_store::LibraryStore;
use crate::library_store::StoredManifest;
use crate::paths::{LINKED_LIBRARIES_DIRECTORY, SCHEMA_BUILD_DIRECTORY};
use crate::schema_builder::{SCHEMA_BUILD_MEMORY_ESTIMATE_BYTES, SchemaBuilder};
use crate::schema_import::{SchemaOutcome, import_schema};

use super::source_import::{ImportedProtos, PROTO_LIBRARIES, import_protos, runtime_proto_sets};

pub(crate) struct Import<'paths> {
    pub(crate) schema_builder: &'paths SchemaBuilder,
    pub(crate) game_data: &'paths GameDataStore,
    pub(crate) store: &'paths LibraryStore,
    pub(crate) linked_root: &'paths Path,
    pub(crate) schema_builds: &'paths Path,
}

impl Import<'_> {
    pub(crate) fn import_all(
        &self,
        game_versions: &[GameVersion],
        limits: ResourceLimits,
        output: &mut impl Write,
    ) -> Result<(), XtaskError> {
        let game_versions = ordered_import_versions(game_versions)?;
        let worker_count = limits
            .task_count(SCHEMA_BUILD_MEMORY_ESTIMATE_BYTES)
            .get()
            .min(game_versions.len());
        let mut recorder = self.recorder()?;
        let next_build = AtomicUsize::new(0);
        let has_stopped = AtomicBool::new(false);
        let (sender, receiver) = mpsc::channel::<(usize, Result<BuiltVersion, XtaskError>)>();
        std::thread::scope(|scope| {
            for _ in 0..worker_count {
                let sender = sender.clone();
                let game_versions = &game_versions;
                let next_build = &next_build;
                let has_stopped = &has_stopped;
                scope.spawn(move || {
                    while !has_stopped.load(Ordering::SeqCst) {
                        let index = next_build.fetch_add(1, Ordering::SeqCst);
                        let Some(game_version) = game_versions.get(index) else {
                            break;
                        };
                        if sender.send((index, self.build(*game_version))).is_err() {
                            break;
                        }
                    }
                });
            }
            drop(sender);
            let mut waiting = BTreeMap::new();
            let mut next_record = 0;
            for (index, built) in receiver {
                waiting.insert(index, built);
                while let Some(built) = waiting.remove(&next_record) {
                    if let Err(error) =
                        built.and_then(|built| self.record(built, &mut recorder, output))
                    {
                        has_stopped.store(true, Ordering::SeqCst);
                        return Err(error);
                    }
                    next_record += 1;
                }
            }
            Ok(())
        })
    }

    fn recorder(&self) -> Result<Recorder, XtaskError> {
        let versions = VersionTable::from_directory(self.game_data.stores().root())?;
        let proto_sets = runtime_proto_sets(self.game_data, &versions)?;
        Ok(Recorder {
            versions,
            proto_sets,
        })
    }

    fn build(&self, game_version: GameVersion) -> Result<BuiltVersion, XtaskError> {
        let (linked, manifest) = LinkedLibraries::link(self.store, self.linked_root, game_version)?;
        let built = self.schema_builds.join(game_version.0.to_string());
        let mut builder_output = Vec::new();
        self.schema_builder
            .build(&linked.0, &built, &mut builder_output)?;
        let paths: Vec<_> = PROTO_LIBRARIES
            .into_iter()
            .map(|library| (library, linked.0.join(library.relative_path())))
            .collect();
        Ok(BuiltVersion {
            game_version,
            manifest,
            builder_output,
            protos: import_protos(self.game_data, game_version, &paths)?,
            type_set: import_type_set(&built, game_version, self.game_data)?,
            schema: import_schema(&built, self.game_data)?,
        })
    }

    fn record(
        &self,
        built: BuiltVersion,
        recorder: &mut Recorder,
        output: &mut impl Write,
    ) -> Result<(), XtaskError> {
        let BuiltVersion {
            game_version,
            manifest,
            builder_output,
            mut protos,
            type_set,
            schema,
        } = built;
        output
            .write_all(&builder_output)
            .map_err(|source| FileError::FileUnwritable {
                path: PathBuf::from("standard output"),
                source,
            })?;
        protos.share_runtime_set(&mut recorder.proto_sets);
        let entry = protos.version_entry(
            game_version,
            &schema,
            type_set.sha256,
            manifest.library_manifest_id,
        )?;
        recorder
            .versions
            .write_entry(self.game_data.stores().root(), game_version, entry)?;
        report(
            output,
            &ImportOutcome {
                game_version,
                proto_set: protos.runtime_set,
                type_set,
                schema,
            },
        )
    }
}

pub(crate) struct LinkedLibraries(PathBuf);

impl LinkedLibraries {
    pub(crate) fn link(
        store: &LibraryStore,
        linked_root: &Path,
        game_version: GameVersion,
    ) -> Result<(Self, StoredManifest), XtaskError> {
        let linked = Self(linked_root.join(game_version.0.to_string()));
        let manifest = store.link_version(game_version, &linked.0)?;
        Ok((linked, manifest))
    }

    pub(crate) fn game_root(&self) -> &Path {
        &self.0
    }
}

impl Drop for LinkedLibraries {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct ImportOutcome {
    game_version: GameVersion,
    proto_set: StoredFile,
    type_set: StoredFile,
    schema: SchemaOutcome,
}

struct BuiltVersion {
    game_version: GameVersion,
    manifest: StoredManifest,
    builder_output: Vec<u8>,
    protos: ImportedProtos,
    type_set: StoredFile,
    schema: SchemaOutcome,
}

struct Recorder {
    versions: VersionTable,
    proto_sets: BTreeMap<Sha256, Sha256>,
}

pub(crate) fn import_replay(
    workspace_root: &Path,
    game_data: &GameDataStore,
    arguments: &ImportReplayArguments,
    output: &mut impl Write,
) -> Result<(), XtaskError> {
    let store = LibraryStore::new(game_data.stores().root());
    let limits = arguments.resources.resolve()?;
    let schema_builder = SchemaBuilder::prepare(workspace_root, limits)?;
    let import = Import {
        schema_builder: &schema_builder,
        game_data,
        store: &store,
        linked_root: &workspace_root.join(LINKED_LIBRARIES_DIRECTORY),
        schema_builds: &workspace_root.join(SCHEMA_BUILD_DIRECTORY),
    };
    let game_versions = if arguments.game_versions.is_empty() {
        store.importable_versions()?
    } else {
        arguments.game_versions.clone()
    };
    import.import_all(&game_versions, limits, output)
}

fn ordered_import_versions(game_versions: &[GameVersion]) -> Result<Vec<GameVersion>, XtaskError> {
    let mut game_versions = game_versions.to_vec();
    game_versions.sort_unstable();
    game_versions.dedup();
    if let Some(&game_version) = game_versions
        .first()
        .filter(|version| **version < OLDEST_SUPPORTED_GAME_VERSION)
    {
        return Err(DefinitionsError::UnsupportedGameVersion {
            game_version,
            oldest: OLDEST_SUPPORTED_GAME_VERSION,
        }
        .into());
    }
    Ok(game_versions)
}

fn import_type_set(
    built: &Path,
    game_version: GameVersion,
    store: &GameDataStore,
) -> Result<StoredFile, XtaskError> {
    let path = built.join(TYPES_FILE_NAME);
    let bytes = std::fs::read(&path).map_err(|source| FileError::FileUnreadable {
        path: path.clone(),
        source,
    })?;
    let declared: DeclaredTypes =
        serde_json::from_slice(&bytes).map_err(|source| FileError::InvalidJson { path, source })?;
    let type_set = TypeSet::from_declared_types(&declared).map_err(|source| {
        SchemaImportError::InvalidTypeSet {
            game_version,
            source,
        }
    })?;
    Ok(type_set.write_to_store(store)?)
}

fn report(output: &mut impl Write, outcome: &ImportOutcome) -> Result<(), XtaskError> {
    writeln!(
        output,
        "game version {}: proto set {}, type set {}, schema {}, aliases {}",
        outcome.game_version,
        describe(&outcome.proto_set),
        describe(&outcome.type_set),
        describe(&outcome.schema.schema),
        describe(&outcome.schema.aliases)
    )
    .map_err(|source| {
        FileError::FileUnwritable {
            path: PathBuf::from("standard output"),
            source,
        }
        .into()
    })
}

fn describe(stored: &StoredFile) -> String {
    let state = if stored.is_new { "new" } else { "existing" };
    format!("{} ({state})", stored.sha256)
}

#[cfg(test)]
mod tests {
    use soular_definitions::{DataKind, GameData, SchemaBundle};
    use soular_definitions::{
        ExtractedProtoSet, ProtoSourceBundle, normalize, normalized_set_sha256,
    };
    use soular_schema_builder::{
        GameLibrary, LibraryImage, extract_proto_library, extract_proto_set,
    };
    use soular_test_support::{TestResult, game_is_required};

    use super::*;
    use crate::paths::workspace_stores;

    const NESTED_VECTOR_PREFIX: &str = "CNetworkUtlVectorBase<";

    fn stored_version(store: &LibraryStore, game_version: GameVersion) -> TestResult<bool> {
        Ok(store.versions()?.contains_key(&game_version))
    }

    fn innermost_element_type(type_name: &str) -> &str {
        match type_name.strip_prefix(NESTED_VECTOR_PREFIX) {
            Some(arguments) => innermost_element_type(
                arguments
                    .split([',', '>'])
                    .next()
                    .unwrap_or_default()
                    .trim(),
            ),
            None => type_name,
        }
    }

    #[test]
    fn import_versions_are_unique_oldest_first_and_supported() -> TestResult {
        let oldest = OLDEST_SUPPORTED_GAME_VERSION;
        let newer = GameVersion(oldest.0 + 1);
        assert_eq!(
            ordered_import_versions(&[newer, oldest, newer])?,
            [oldest, newer]
        );
        let unsupported = GameVersion(oldest.0 - 1);
        assert!(matches!(
            ordered_import_versions(&[newer, unsupported]),
            Err(XtaskError::Definitions(DefinitionsError::UnsupportedGameVersion {
                game_version,
                ..
            })) if game_version == unsupported
        ));
        Ok(())
    }

    #[test]
    fn every_type_a_schema_field_uses_is_in_the_type_set_or_carries_its_number_type() -> TestResult
    {
        let game_data = GameData::from_directory(workspace_stores().root())?;
        let mut checked_type_count = 0;
        for (game_version, entry) in game_data.versions.entries() {
            let type_set = TypeSet::from_store(&game_data.store, &entry.type_set_sha256)?;
            let mut names: Vec<&str> = type_set
                .enums
                .iter()
                .map(|enum_type| enum_type.name.as_str())
                .collect();
            names.extend(
                type_set
                    .wrappers
                    .iter()
                    .map(|wrapper| wrapper.name.as_str()),
            );
            let bundle = SchemaBundle::from_store(&game_data.store, &entry.schema_bundle_sha256)?;
            let classes: Vec<soular_definitions::ClassTypes> = game_data
                .store
                .read_json(DataKind::FieldTypes, &bundle.field_types_sha256)?;
            for field in classes.iter().flat_map(|class| &class.fields) {
                let flags = field.flags;
                if !(flags.is_enumeration || flags.is_type_safe_integer || flags.is_type_safe_float)
                {
                    continue;
                }
                let type_name = innermost_element_type(
                    field
                        .encoded_type
                        .as_deref()
                        .ok_or("a typed field has no encoded type")?,
                );
                let carries_number_type =
                    !flags.is_enumeration && field.builtin_underlying_type.is_some();
                assert!(
                    names.contains(&type_name) || carries_number_type,
                    "{game_version}: {} uses {type_name}",
                    field.field_name
                );
                checked_type_count += 1;
            }
        }
        assert_ne!(checked_type_count, 0);
        Ok(())
    }

    #[test]
    fn every_stored_proto_set_is_what_the_game_libraries_of_its_versions_carry() -> TestResult {
        let store = LibraryStore::new(workspace_stores().root());
        let required = game_is_required();
        let game_data = GameData::from_directory(workspace_stores().root())?;
        for (game_version, entry) in game_data.versions.entries() {
            if !stored_version(&store, *game_version)? {
                assert!(!required, "{game_version} is not in the library store");
                continue;
            }
            let stored = ExtractedProtoSet::from_store(&game_data.store, &entry.proto_set_sha256)?;
            let images = PROTO_LIBRARIES
                .into_iter()
                .map(|library| {
                    Ok((
                        library,
                        LibraryImage::open(&store.library_of_version(*game_version, library)?)?,
                    ))
                })
                .collect::<TestResult<Vec<_>>>()?;
            let named: Vec<_> = images
                .iter()
                .filter(|(library, _)| *library != GameLibrary::Engine)
                .map(|(library, image)| (library.file_name(), image))
                .collect();
            let mut extracted = extract_proto_set(&named)?;
            let engine = images
                .iter()
                .find(|(library, _)| *library == GameLibrary::Engine)
                .ok_or("missing engine descriptor source")?;
            extracted
                .sources
                .push(extract_proto_library(GameLibrary::Engine.file_name(), &engine.1)?.source);
            let source =
                ProtoSourceBundle::from_store(&game_data.store, &entry.proto_source_sha256)?;
            let raw = ExtractedProtoSet::from_store(&game_data.store, &source.proto_set_sha256)?;
            assert_eq!(source.libraries, extracted.sources, "{game_version}");
            let options = extracted.proto_set.raw_options()?;
            assert_eq!(
                game_data
                    .store
                    .read_json::<soular_definitions::DescriptorOptions>(
                        DataKind::ProtoOptions,
                        &source.descriptor_options_sha256,
                    )?,
                options,
                "{game_version}"
            );
            for container in &options.containers {
                assert!(
                    container.options.is_ok(),
                    "{game_version}: {} {:?}",
                    container.declaration_name,
                    container.options
                );
            }
            for library in &extracted.sources {
                for descriptor in &library.descriptors {
                    assert!(
                        !descriptor.consumers.is_empty(),
                        "{game_version}: {} has no native consumer in {}",
                        descriptor.file_name,
                        library.library_name
                    );
                }
            }
            let descriptors = |set: &ExtractedProtoSet| -> Vec<_> {
                set.files()
                    .iter()
                    .map(|file| (file.name.clone(), file.descriptor.clone()))
                    .collect()
            };
            assert_eq!(
                descriptors(&raw),
                descriptors(&extracted.proto_set),
                "{game_version}"
            );
            assert_eq!(
                normalized_set_sha256(&normalize(&stored.descriptor_set()?)),
                normalized_set_sha256(&normalize(&raw.descriptor_set()?)),
                "{game_version}"
            );
        }
        Ok(())
    }
}
