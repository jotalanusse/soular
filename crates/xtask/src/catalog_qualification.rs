use std::collections::BTreeSet;

use soular_codegen::protocol_message_ids;
use soular_definitions::{
    DataKind, ExtractedProtoSet, GameData, MessageCatalog, NativeFieldPathCodebook,
    NativeMessagePayload, NativeMessageSource, ProtoSourceBundle,
};
use soular_demo::entities::FieldPath;
use soular_protos::ProtoSet;
use soular_test_support::TestResult;

use crate::paths::workspace_stores;

#[test]
fn every_version_joins_its_catalog_and_field_paths_to_exact_module_sources() -> TestResult {
    let data = GameData::from_directory(workspace_stores().root())?;
    for (&version, entry) in data.versions.entries() {
        let source = ProtoSourceBundle::from_store(&data.store, &entry.proto_source_sha256)?;
        let mut modules = BTreeSet::new();
        let mut messages = Vec::new();
        for hash in &entry.message_sources_sha256 {
            let message: NativeMessageSource =
                data.store.read_json(DataKind::MessageSource, hash)?;
            let library = source
                .libraries
                .iter()
                .find(|library| {
                    library.library_name == message.library_name
                        && library.library_sha256 == message.library_sha256
                })
                .ok_or("message source has no matching descriptor module")?;
            assert!(
                modules.insert(library.library_name.as_str()),
                "{version}: duplicate module"
            );
            for candidate in &message.candidates {
                let witness = match &candidate.payload {
                    NativeMessagePayload::Protobuf(witness) => witness,
                    NativeMessagePayload::Adapter { underlying, .. } => underlying,
                    NativeMessagePayload::Unresolved { .. } => continue,
                };
                assert!(
                    library.descriptors.iter().any(|descriptor| {
                        descriptor.table_rva == witness.descriptor_table_rva
                            && descriptor.descriptor_sha256 == witness.descriptor_sha256
                            && descriptor.file_name == witness.file_name
                    }),
                    "{version}: payload witness has no exact descriptor table"
                );
            }
            messages.push(message);
        }
        assert_eq!(
            modules,
            BTreeSet::from(["engine2.dll", "networksystem.dll", "server.dll"]),
            "{version}"
        );
        let descriptors = ExtractedProtoSet::from_store(&data.store, &source.proto_set_sha256)?
            .descriptor_set()?;
        let expected =
            MessageCatalog::from_sources(protocol_message_ids(&descriptors.file)?, &messages)?;
        let catalog_hash = entry.message_catalog_sha256;
        let actual: MessageCatalog = data
            .store
            .read_json(DataKind::MessageCatalog, &catalog_hash)?;
        assert_eq!(actual, expected, "{version}: persisted catalog projection");
        let runtime = ProtoSet::from_game_version(version).ok_or("missing runtime set")?;
        assert_eq!(runtime.sha256(), entry.proto_set_sha256);
        assert_eq!(runtime.message_catalog_sha256(), catalog_hash);
        let field_paths: NativeFieldPathCodebook = data
            .store
            .read_json(DataKind::FieldPathSource, &entry.field_path_source_sha256)?;
        let network = source
            .libraries
            .iter()
            .find(|library| library.library_name == "networksystem.dll")
            .ok_or("missing network source")?;
        assert_eq!(
            field_paths.source_sha256, network.library_sha256,
            "{version}"
        );
        assert_eq!(
            field_paths.operations.len(),
            FieldPath::OPERATION_COUNT,
            "{version}"
        );
        assert_eq!(field_paths.max_depth, FieldPath::MAX_DEPTH, "{version}");
    }
    Ok(())
}
