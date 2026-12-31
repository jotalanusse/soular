use soular_definitions::{
    DataKind, ExtractedProtoFile, GameDataStore, MessageCatalog, NamedKind, NativeMessageSource,
    ProtoSourceEvidence, StoredFile, canonical_json,
};
use soular_ids::GameVersion;
use soular_schema_builder::{
    GameLibrary, LibraryImage, extract_native_messages, extract_proto_library,
};

use crate::error::{SchemaImportError, XtaskError};

pub(super) struct NativeSources {
    pub descriptors: Vec<ExtractedProtoFile>,
    pub evidence: Vec<ProtoSourceEvidence>,
    pub messages: Vec<NativeMessageSource>,
}

impl NativeSources {
    pub(super) fn extract(
        store: &GameDataStore,
        game_version: GameVersion,
        images: &[(GameLibrary, LibraryImage)],
    ) -> Result<Self, XtaskError> {
        let mut descriptors = Vec::new();
        let mut evidence = Vec::new();
        let mut messages = Vec::new();
        for (library, image) in images {
            let extracted =
                extract_proto_library(library.file_name(), image).map_err(|source| {
                    SchemaImportError::InvalidNativeProtoSet {
                        game_version,
                        source,
                    }
                })?;
            messages.push(
                extract_native_messages(library.file_name(), image, &extracted.source).map_err(
                    |source| SchemaImportError::InvalidNativeMessageSource {
                        game_version,
                        source,
                    },
                )?,
            );
            for descriptor in &extracted.descriptors {
                store.write_named(
                    NamedKind::ProtoDescriptor,
                    &NamedKind::proto_descriptor_name(&descriptor.name),
                    &descriptor.descriptor,
                )?;
            }
            if *library != GameLibrary::Engine {
                descriptors.extend(extracted.descriptors);
            }
            evidence.push(extracted.source);
        }
        Ok(Self {
            descriptors,
            evidence,
            messages,
        })
    }

    pub(super) fn write_messages(
        &self,
        store: &GameDataStore,
        game_version: GameVersion,
        message_ids: impl IntoIterator<Item = u32>,
    ) -> Result<(StoredFile, Vec<StoredFile>), XtaskError> {
        let catalog =
            MessageCatalog::from_sources(message_ids, &self.messages).map_err(|source| {
                SchemaImportError::InvalidMessageCatalog {
                    game_version,
                    source,
                }
            })?;
        let catalog = store.write(
            DataKind::MessageCatalog,
            canonical_json(&catalog)?.as_bytes(),
        )?;
        let sources = self
            .messages
            .iter()
            .map(|source| {
                Ok(store.write(DataKind::MessageSource, canonical_json(source)?.as_bytes())?)
            })
            .collect::<Result<_, XtaskError>>()?;
        Ok((catalog, sources))
    }
}
