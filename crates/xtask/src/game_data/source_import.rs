use std::collections::{BTreeMap, btree_map::Entry};
use std::path::PathBuf;

use soular_codegen::protocol_message_ids;
use soular_definitions::{
    DataKind, ExtractedProtoSet, GameDataStore, ProtoSourceBundle, StoredFile, VersionEntry,
    VersionTable, canonical_json, normalize, normalized_set_sha256,
};
use soular_ids::{DepotManifestId, GameVersion, Sha256};
use soular_schema_builder::{
    COORDINATE_PARAMETERS_CLASS_NAME, GameLibrary, LibraryImage, qualify_field_path_codebook,
};

use crate::error::{LibraryError, SchemaImportError, XtaskError};
use crate::schema_import::SchemaOutcome;

use super::native_import::NativeSources;

pub(super) const PROTO_LIBRARIES: [GameLibrary; 3] = [
    GameLibrary::Server,
    GameLibrary::NetworkSystem,
    GameLibrary::Engine,
];

pub(super) struct ImportedProtos {
    pub runtime_set: StoredFile,
    normalized_set_sha256: Sha256,
    pub source: StoredFile,
    pub field_path_source: StoredFile,
    pub message_catalog: StoredFile,
    pub message_sources: Vec<StoredFile>,
    pub has_declared_coordinates: bool,
}

impl ImportedProtos {
    pub(super) fn share_runtime_set(&mut self, runtime_sets: &mut BTreeMap<Sha256, Sha256>) {
        match runtime_sets.entry(self.normalized_set_sha256) {
            Entry::Occupied(shared) => {
                self.runtime_set = StoredFile {
                    sha256: *shared.get(),
                    is_new: false,
                };
            }
            Entry::Vacant(first) => {
                first.insert(self.runtime_set.sha256);
            }
        }
    }

    pub(super) fn version_entry(
        &self,
        game_version: GameVersion,
        schema: &SchemaOutcome,
        type_set_sha256: Sha256,
        library_manifest_id: DepotManifestId,
    ) -> Result<VersionEntry, XtaskError> {
        if self.has_declared_coordinates != schema.has_coordinate_settings {
            return Err(SchemaImportError::CoordinateSettingsDisagree {
                game_version,
                has_declared_coordinates: self.has_declared_coordinates,
                has_built_coordinates: schema.has_coordinate_settings,
            }
            .into());
        }
        Ok(VersionEntry {
            proto_set_sha256: self.runtime_set.sha256,
            proto_source_sha256: self.source.sha256,
            message_catalog_sha256: self.message_catalog.sha256,
            message_sources_sha256: self
                .message_sources
                .iter()
                .map(|source| source.sha256)
                .collect(),
            field_path_source_sha256: self.field_path_source.sha256,
            type_set_sha256,
            schema_bundle_sha256: schema.schema.sha256,
            aliases_sha256: schema.aliases.sha256,
            library_manifest_id,
        })
    }
}

pub(super) fn runtime_proto_sets(
    game_data: &GameDataStore,
    versions: &VersionTable,
) -> Result<BTreeMap<Sha256, Sha256>, XtaskError> {
    let mut runtime_sets = BTreeMap::new();
    for entry in versions.entries().values() {
        if runtime_sets
            .values()
            .any(|sha256| *sha256 == entry.proto_set_sha256)
        {
            continue;
        }
        let set = ExtractedProtoSet::from_store(game_data, &entry.proto_set_sha256)?;
        runtime_sets
            .entry(normalized_set_sha256(&normalize(&set.descriptor_set()?)))
            .or_insert(entry.proto_set_sha256);
    }
    Ok(runtime_sets)
}

pub(super) fn import_protos(
    game_data: &GameDataStore,
    game_version: GameVersion,
    paths: &[(GameLibrary, PathBuf)],
) -> Result<ImportedProtos, XtaskError> {
    let images = paths
        .iter()
        .map(|(library, path)| Ok((*library, LibraryImage::open(path)?)))
        .collect::<Result<Vec<_>, XtaskError>>()?;
    let network = images
        .iter()
        .find(|(library, _)| *library == GameLibrary::NetworkSystem)
        .ok_or(LibraryError::MissingSourceLibrary {
            game_version,
            library: GameLibrary::NetworkSystem,
        })?;
    let field_paths = qualify_field_path_codebook(&network.1).map_err(|source| {
        SchemaImportError::InvalidFieldPathSource {
            game_version,
            source,
        }
    })?;
    let field_path_source = game_data.write(
        DataKind::FieldPathSource,
        canonical_json(&field_paths)?.as_bytes(),
    )?;
    let extracted = NativeSources::extract(game_data, game_version, &images)?;
    let proto_set = ExtractedProtoSet::from_descriptors(extracted.descriptors.clone())?;
    let descriptors = proto_set.descriptor_set()?;
    let (message_catalog, message_sources) = extracted.write_messages(
        game_data,
        game_version,
        protocol_message_ids(&descriptors.file)?,
    )?;
    let has_declared_coordinates = descriptors.file.iter().any(|file| {
        file.message_type
            .iter()
            .any(|message| message.name() == COORDINATE_PARAMETERS_CLASS_NAME)
    });
    let descriptor_options =
        proto_set
            .raw_options()
            .map_err(|source| SchemaImportError::InvalidDescriptorOptions {
                game_version,
                source,
            })?;
    let raw_set = proto_set.write_to_store(game_data)?;
    let descriptor_options_sha256 = game_data
        .write(
            DataKind::ProtoOptions,
            canonical_json(&descriptor_options)?.as_bytes(),
        )?
        .sha256;
    let source = ProtoSourceBundle {
        proto_set_sha256: raw_set.sha256,
        descriptor_options_sha256,
        libraries: extracted.evidence,
    }
    .write_to_store(game_data)?;
    Ok(ImportedProtos {
        runtime_set: raw_set,
        normalized_set_sha256: normalized_set_sha256(&normalize(&descriptors)),
        source,
        field_path_source,
        message_catalog,
        message_sources,
        has_declared_coordinates,
    })
}
