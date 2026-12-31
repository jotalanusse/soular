mod builder_outputs;
mod data;
mod descriptor_index;
mod emitter;
mod error;
mod field_path_source;
mod gameplay;
mod message_catalog;
mod native_messages;
mod native_oracle;
mod normalize;
mod proto_extract;
mod proto_options;
mod proto_provenance;
mod proto_source;
mod proto_text;
mod send_tables;
mod store;
mod store_check;
mod type_set;
mod valve_names;

pub use builder_outputs::{
    ALIASES_FILE_NAME, BUILD_LOG_FILE_NAME, CLASS_INFO_FILE_NAME, ClassTypes,
    FIELD_TYPES_FILE_NAME, FieldType, FieldTypeFlags, FieldTypes, QuantizedFloatAlias,
    SEND_TABLES_FILE_NAME, TYPES_FILE_NAME, compare_class_names,
};
pub use data::{
    DataModule, GameData, OLDEST_SUPPORTED_GAME_VERSION, ProtoFileReference, ProtoSetBundle,
    ProtoSetModule, SchemaBundle, VersionEntry, VersionTable, module_name, version_path,
};
pub use descriptor_index::{
    ProtoMessageDeclaration, descriptor_message_postorder, visit_messages_postorder,
};
pub use emitter::Emitter;
pub use error::{DefinitionsError, ErrorChain, ProtoSetProblem, TypeSetProblem};
pub use field_path_source::{
    NativeFieldPathCodebook, NativeFieldPathOperation, NativeFieldPathRole,
};
pub use gameplay::{
    GameplayCoefficients, GameplayDefinition, GameplayHero, GameplayLowHealthRule,
    GameplayManifest, GameplayProperty, GameplayProvenance, GameplayRecordReference,
    GameplayScaling, GameplaySet, GameplayStore, GameplayValue, GameplayWeapon, StoredGameplay,
};
pub use message_catalog::{
    MessageCatalog, MessageCatalogEntry, MessageCatalogError, MessagePayloadType, MessageResolution,
};
pub use native_messages::{
    NativeMessageCandidate, NativeMessageIdGetter, NativeMessageLayout, NativeMessagePayload,
    NativeMessageProblem, NativeMessageRegistration, NativeMessageRtti, NativeMessageSource,
    NativeMessageSubobject, NativeMessageTransport, NativeProtobufBaseWitness,
    NativeTemplateArgument, ProtoPayloadWitness,
};
pub use native_oracle::{
    MAX_NATIVE_ORACLE_REQUEST_SIZE_BYTES, NATIVE_ORACLE_FILE_NAME, NativeLeafObservation,
    NativeOracleCase, NativeOracleMode, NativeOracleObservation, NativeOracleOutput,
    NativeOracleRequest, NativeOracleResult,
};
pub use normalize::{normalize, normalized_set_sha256};
pub use proto_extract::{ExtractedProtoFile, ExtractedProtoSet};
pub use proto_options::{
    DescriptorOption, DescriptorOptionContainer, DescriptorOptionScope, DescriptorOptionValue,
    DescriptorOptions, DescriptorOptionsError, DescriptorOptionsProblem, ProtoExtension,
};
pub use proto_provenance::ProtoSourceBundle;
pub use proto_source::{
    ProtoDescriptorConsumer, ProtoDescriptorEvidence, ProtoDescriptorLayout, ProtoSourceEvidence,
};
pub use proto_text::MAX_FIELD_NUMBER;
pub use send_tables::{
    CoordinateSettings, SerializerReference, StoredSendTables, StoredSerializer,
    StoredSerializerField,
};
pub use store::{
    DataKind, GameDataStore, NamedKind, StoreFileKind, StoredFile, canonical_json, workspace_stores,
};
pub use store_check::{StoreCheck, StoreProblem, StoreReference};
pub use type_set::{
    DeclaredEnum, DeclaredEnumValue, DeclaredField, DeclaredTypes, DeclaredWrapper, EnumType,
    EnumValue, ScalarType, TypeSet, WrapperType, rust_type_name,
};
pub use valve_names::ROOT_PROTO_FILES;

#[cfg(test)]
pub(crate) fn compile_set(
    directory: &std::path::Path,
) -> Result<prost_types::FileDescriptorSet, protox::Error> {
    let root_file_names: Vec<String> = ROOT_PROTO_FILES
        .iter()
        .map(|name| format!("{name}.proto"))
        .filter(|file_name| directory.join(file_name).exists())
        .collect();
    protox::compile(&root_file_names, [directory])
}
