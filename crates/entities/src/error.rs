use std::fmt;

use soular_bitstream::BitError;
use soular_ids::{ClassId, EntityIndex};
use soular_protobuf::WireError;

use crate::FieldPath;
use crate::schema::MAX_VARIANT_REQUIREMENTS;

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum EntityError {
    #[error(transparent)]
    Schema(#[from] SchemaError),
    #[error("an earlier message failed and may have left entities partly changed")]
    AfterError,
    #[error("cannot decode the svc_PacketEntities body")]
    Decode {
        /// The error that caused it.
        source: WireError,
    },
    #[error("svc_PacketEntities uses {feature}, which is not supported")]
    UnsupportedFeature { feature: UnsupportedFeature },
    #[error("an entity entry header is malformed")]
    InvalidEntryHeader { source: BitError },
    #[error("entity index {raw_entity_index} is past the last entity index")]
    EntityIndexPastEnd { raw_entity_index: i64 },
    #[error("class id {class_id} is not in the class info")]
    UnknownClassId { class_id: ClassId },
    #[error("entity {entity_index} does not exist")]
    UnknownEntity { entity_index: EntityIndex },
    #[error("the class of {location} cannot be decoded")]
    UndecodableClass {
        location: EntityLocation,
        /// The error that caused it.
        source: Box<UndecodableField>,
    },
    #[error("the class of {location} has no serializer")]
    MissingSerializer { location: EntityLocation },
    #[error("the class of {location} has no instance baseline")]
    MissingBaseline { location: EntityLocation },
    #[error("the instance baseline of {location} has {unread_size_bits} unread bits")]
    BaselineSizeMismatch {
        location: EntityLocation,
        unread_size_bits: usize,
    },
    #[error("cannot write the field at path {path} of {location}")]
    Field {
        location: EntityLocation,
        path: FieldPath,
        /// The error that caused it.
        source: FieldWriteProblem,
    },
    #[error("cannot read the changed field paths of {location}")]
    FieldPaths {
        location: EntityLocation,
        /// The error that caused it.
        source: FieldPathProblem,
    },
    #[error(
        "the field data of {location} is {read_size_bits} bits, but the demo says {expected_size_bits}"
    )]
    PayloadSizeMismatch {
        location: EntityLocation,
        expected_size_bits: usize,
        read_size_bits: usize,
    },
    #[error("cannot read the payload size of entry {entry_index}")]
    InvalidPayloadSize {
        entry_index: usize,
        /// The error that caused it.
        source: BitError,
    },
    #[error("entity data has {unread_size_bits} unread bits")]
    TrailingEntityData { unread_size_bits: usize },
    #[error("the payload size list has {unread_size_bits} unread bits")]
    TrailingPayloadSizes { unread_size_bits: usize },
    #[error(
        "the {payload_size_bits} bits of field data of {location} go past the end of the message"
    )]
    PayloadPastEnd {
        location: EntityLocation,
        payload_size_bits: usize,
    },
    #[error("{kind} is {value}, over the limit of {limit}")]
    LimitExceeded {
        kind: EntityLimitKind,
        value: usize,
        limit: usize,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntityLocation {
    pub entity_index: EntityIndex,
    pub class_id: ClassId,
    /// The class's name; `None` when the schema does not know the class.
    pub class_name: Option<String>,
}

impl fmt::Display for EntityLocation {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.class_name {
            Some(class_name) => write!(formatter, "entity {} ({class_name})", self.entity_index),
            None => write!(
                formatter,
                "entity {} (class id {})",
                self.entity_index, self.class_id
            ),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UnsupportedFeature {
    UpdateBaseline,
    AlternateBaselines,
    VisibilityBits,
}

impl fmt::Display for UnsupportedFeature {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::UpdateBaseline => "update_baseline",
            Self::AlternateBaselines => "alternate_baselines",
            Self::VisibilityBits => "has_pvs_vis_bits",
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EntityLimitKind {
    Entries,
    FieldPaths,
    VectorElements,
    StoredValues,
}

impl fmt::Display for EntityLimitKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Entries => "the entry count of one message",
            Self::FieldPaths => "the changed field path count of one entity update",
            Self::VectorElements => "the element count of one vector",
            Self::StoredValues => "the stored value count of all entities",
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum FieldPathProblem {
    #[error(transparent)]
    Bits(#[from] BitError),
    #[error("a path is deeper than {} components", FieldPath::MAX_DEPTH)]
    DepthOutOfRange,
    #[error("a path popped past its root")]
    PopPastRoot,
    #[error("a path component does not fit a field index")]
    ComponentOutOfRange,
    #[error("{kind} is {value}, over the limit of {limit}")]
    LimitExceeded {
        kind: EntityLimitKind,
        value: usize,
        limit: usize,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum FieldWriteProblem {
    #[error(transparent)]
    Bits(#[from] BitError),
    #[error("the path names no field")]
    UnknownField,
    #[error("the path goes on past a value")]
    PathPastValue,
    #[error("the path ends at an array instead of a value")]
    PathEndsBeforeValue,
    #[error(
        "element index {element_index} is past the end of the fixed array's {element_count} elements"
    )]
    ElementIndexPastEnd {
        element_index: usize,
        element_count: usize,
    },
    #[error("{kind} is {value}, over the limit of {limit}")]
    LimitExceeded {
        kind: EntityLimitKind,
        value: usize,
        limit: usize,
    },
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum SchemaError {
    #[error("the send tables refer to the missing {kind} {raw_index}")]
    ReferencePastEnd { kind: ReferenceKind, raw_index: i64 },
    #[error(
        "field {field_name} refers to serializer {serializer_name} v{serializer_version}, which is not defined before it"
    )]
    UnknownSerializer {
        field_name: String,
        serializer_name: String,
        serializer_version: i32,
    },
    #[error("cannot parse the field type {field_type}")]
    InvalidFieldType { field_type: String },
    #[error("the class info lists class id {raw_class_id} twice")]
    DuplicateClassId { raw_class_id: i64 },
    #[error("the class info lists class id {raw_class_id}, past its {class_count} classes")]
    ClassIdPastEnd {
        raw_class_id: i64,
        class_count: usize,
    },
    #[error("no class is named {class_name}")]
    UnknownClass { class_name: String },
    #[error("{class_name} has no field {field_name}")]
    UnknownField {
        class_name: String,
        field_name: String,
    },
    #[error(
        "field {field_name} of {class_name} differs between the polymorphic types that have it"
    )]
    AmbiguousField {
        class_name: String,
        field_name: String,
    },
    #[error(
        "field {field_name} of {class_name} depends on more than {} polymorphic selections, which is not supported",
        MAX_VARIANT_REQUIREMENTS
    )]
    UnsupportedField {
        class_name: String,
        field_name: String,
    },
    #[error("soular's data file {file_name} does not parse")]
    InvalidDataFile { file_name: &'static str },
    #[error("{class_name} cannot be decoded")]
    UndecodableClass {
        class_name: String,
        /// The error that caused it.
        source: Box<UndecodableField>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ReferenceKind {
    Symbol,
    Field,
}

impl fmt::Display for ReferenceKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Symbol => "symbol",
            Self::Field => "field",
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error(
    "the field {serializer_name} v{serializer_version}.{field_name} ({field_type}) cannot be decoded"
)]
pub struct UndecodableField {
    pub serializer_name: String,
    pub serializer_version: i32,
    pub field_name: String,
    pub field_type: String,
    /// The error that caused it.
    pub source: FieldProblem,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum FieldProblem {
    #[error("{kind} is {value}, over the limit of {limit}")]
    LimitExceeded {
        kind: SchemaLimitKind,
        value: usize,
        limit: usize,
    },
    #[error(
        "the field is nested {depth} levels deep, but field paths reach {}",
        FieldPath::MAX_DEPTH
    )]
    NestingDepthOutOfRange { depth: usize },
    #[error("the serializer has more than {} fields", u16::MAX)]
    FieldCountOutOfRange,
    #[error("the vector has no element type")]
    MissingElementType,
    #[error(transparent)]
    Decoder(#[from] DecoderProblem),
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DecoderProblem {
    #[error("soular has no decoder for the type {type_name}")]
    UnknownType { type_name: String },
    #[error("the encoder {encoder_name} is unknown for this type")]
    UnknownEncoder { encoder_name: String },
    #[error("the quantized float cannot be used")]
    QuantizedFloat {
        /// The error that caused it.
        source: QuantizedFloatProblem,
    },
    #[error("soular's data file {file_name} does not parse")]
    InvalidDataFile { file_name: &'static str },
    #[error("a value of {float_count} floats is unsupported")]
    UnsupportedFloatCount { float_count: usize },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SchemaLimitKind {
    FixedArrayElements,
    StructValues,
    PolymorphicTypes,
}

impl fmt::Display for SchemaLimitKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::FixedArrayElements => "the element count of one fixed array",
            Self::StructValues => "the value count of one struct",
            Self::PolymorphicTypes => "the polymorphic type count of one pointer",
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum QuantizedFloatProblem {
    #[error("a width of {width_bits} bits is outside 1 to 31")]
    WidthOutOfRange { width_bits: usize },
    #[error("the flags round both up and down")]
    InvalidRoundingFlags,
    #[error("the range cannot be quantized")]
    InvalidRange,
    #[error("a width of {width_bits} bits with encode flags {encode_flags} is unsupported")]
    UnsupportedParameters {
        width_bits: usize,
        encode_flags: i32,
    },
}
