#[cfg(windows)]
use std::ffi::CStr;

pub(crate) const CODEGEN_DATABASE_STRING: &str =
    "BUG:  %s couldn't look up codegen info for CEntityClass(%s)\n";
pub(crate) const ENTITY_SYSTEM_INIT_STRING: &str = "EntitySystem - Class Tables";
pub(crate) const ENTITY_NETWORKING_STRING: &str = "EntitySystem - Entity Networking - start";
pub(crate) const BUILD_FILTER_CLASS_NAME: &str = "CNetworkSerializerBindingBuildFilter";
pub(crate) const ALIAS_REGISTRATION_LIBRARY: &str = "tier0.dll";
pub(crate) const ALIAS_REGISTRATION_FUNCTION: &str = "FindOrCreateQuantizedFloatEncoderAlias";
pub(crate) const FLATTENED_SERIALIZER_MESSAGE_CLASS_NAME: &str = "CSVCMsg_FlattenedSerializer";
pub(crate) const FLATTENED_SERIALIZERS_CLASS_NAME: &str = "CFlattenedSerializers";
pub(crate) const SERIALIZER_MESSAGE_CLASS_NAMES: [&str; 2] = [
    "ProtoFlattenedSerializer_t",
    "ProtoFlattenedSerializerField_t",
];
pub(crate) const NETWORK_MESSAGES_CLASS_NAME: &str = "CNetworkMessages";
pub const COORDINATE_PARAMETERS_CLASS_NAME: &str = "ProtoCoordSizeParams_t";

#[cfg(windows)]
pub(crate) const CREATE_INTERFACE_EXPORT: &CStr = c"CreateInterface";
#[cfg(windows)]
pub(crate) const INSTALL_SCHEMA_BINDINGS_EXPORT: &CStr = c"InstallSchemaBindings";
#[cfg(windows)]
pub(crate) const ALIAS_COUNT_EXPORT: &CStr = c"GetQuantizedFloatEncoderAliasCount";
#[cfg(windows)]
pub(crate) const ALIAS_EXPORT: &CStr = c"GetQuantizedFloatEncoderAlias";
#[cfg(windows)]
pub(crate) const CVAR_INTERFACE: &CStr = c"VEngineCvar007";
#[cfg(windows)]
pub(crate) const SCHEMA_SYSTEM_INTERFACE: &CStr = c"SchemaSystem_001";
#[cfg(windows)]
pub(crate) const NETWORK_MESSAGES_INTERFACE: &CStr = c"NetworkMessagesVersion001";
#[cfg(windows)]
pub(crate) const FLATTENED_SERIALIZERS_INTERFACE: &CStr = c"FlattenedSerializersVersion001";
#[cfg(windows)]
pub(crate) const NETWORK_SYSTEM_INTERFACES: [&CStr; 4] = [
    NETWORK_MESSAGES_INTERFACE,
    c"NetworkSystemVersion001",
    FLATTENED_SERIALIZERS_INTERFACE,
    c"SerializedEntitiesVersion001",
];
#[cfg(windows)]
pub(crate) const SERVER_INTERFACE: &CStr = c"Source2Server001";
#[cfg(windows)]
pub(crate) const SERVER_CONFIG_INTERFACE: &CStr = c"Source2ServerConfig001";
pub(crate) const DECLARED_CLASS_TYPE: &str = "CSchemaType_DeclaredClass";
#[cfg(windows)]
pub(crate) const ENTITY_SYSTEM_NAME: &CStr = c"server_entities";

#[cfg(any(windows, test))]
pub(crate) const METADATA_NAME_PREFIX: char = 'M';
#[cfg(any(windows, test))]
pub(crate) const WRAPPER_METADATA_PREFIX: &str = "MIsBoxed";
