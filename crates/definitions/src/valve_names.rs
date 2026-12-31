use crate::ScalarType;

pub(crate) const C_TYPE_SUFFIX: &str = "_t";

pub(crate) const BOXED_FLOAT_ANNOTATION: &str = "MIsBoxedFloatType";

pub(crate) const BOXED_INTEGER_ANNOTATION: &str = "MIsBoxedIntegerType";

pub(crate) const WRAPPED_FIELD_NAME: &str = "m_Value";

pub(crate) const SCALAR_TYPE_NAMES: [(&str, ScalarType); 10] = [
    ("int8", ScalarType::Int8),
    ("int16", ScalarType::Int16),
    ("int32", ScalarType::Int32),
    ("int64", ScalarType::Int64),
    ("uint8", ScalarType::Uint8),
    ("uint16", ScalarType::Uint16),
    ("uint32", ScalarType::Uint32),
    ("uint64", ScalarType::Uint64),
    ("float32", ScalarType::Float32),
    ("float64", ScalarType::Float64),
];

/// The proto files soular compiles; every other file of a set is one of their
/// imports.
pub const ROOT_PROTO_FILES: [&str; 12] = [
    "demo",
    "netmessages",
    "networkbasetypes",
    "usermessages",
    "gameevents",
    "te",
    "citadel_usermessages",
    "citadel_gameevents",
    "citadel_usercmd",
    "usercmd",
    "base_modifier",
    "citadel_gcmessages_common",
];
