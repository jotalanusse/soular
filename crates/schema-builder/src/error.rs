use std::collections::BTreeMap;
use std::fmt;
use std::path::PathBuf;

use soular_ids::Sha256;

use crate::address::Address;
use crate::image::Rva;
use crate::library::GameLibrary;

#[derive(Debug, thiserror::Error)]
pub enum SchemaBuilderError {
    #[error("{library} is not loaded by the isolated schema builder")]
    LibraryNotLoaded { library: GameLibrary },
    #[error("cannot read {path}")]
    FileUnreadable {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("cannot write {path}")]
    FileUnwritable {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("{path} cannot be written as JSON")]
    JsonUnwritable {
        path: PathBuf,
        source: serde_json::Error,
    },
    #[error("{path} cannot be read as native-oracle JSON")]
    JsonUnreadable {
        path: PathBuf,
        source: serde_json::Error,
    },
    #[error("the native-oracle pilot cannot be read")]
    NativeOraclePilotUnreadable { source: serde_json::Error },
    #[error("native-oracle case {case_name:?}: {problem}")]
    NativeOracle {
        case_name: String,
        problem: NativeOracleProblem,
    },
    #[error("native-oracle request: {problem}")]
    NativeOracleRequest { problem: NativeOracleProblem },
    #[error("native-oracle descriptor qualification failed for {library_name}")]
    NativeOracleDescriptors {
        library_name: String,
        source: Box<crate::native_descriptors::NativeProtoError>,
    },
    #[error("native-oracle message qualification failed for {library_name}")]
    NativeOracleMessages {
        library_name: String,
        source: Box<crate::native_messages::NativeMessageError>,
    },
    #[error("line {line_number} of the stub's export list is not `library function`: {line:?}")]
    InvalidStubExport { line_number: usize, line: String },
    #[error("{path} is not a usable Windows library: {problem}")]
    InvalidImage {
        path: PathBuf,
        problem: ImageProblem,
    },
    #[error("{anchor} was found {match_count} times in {path}, expected once")]
    AnchorNotFound {
        path: PathBuf,
        anchor: Anchor,
        match_count: usize,
    },
    #[error("the two anchors of {anchor} disagree in {path}")]
    AnchorsDisagree { path: PathBuf, anchor: Anchor },
    #[error("{layout} was found {candidate_count} times, expected once")]
    LayoutNotFound {
        layout: Layout,
        candidate_count: usize,
    },
    #[error("{layout} has conflicting candidate interpretations: {candidates:?}")]
    ConflictingLayouts {
        layout: Layout,
        candidates: Vec<LayoutCandidateEvidence>,
    },
    #[error(
        "the schema builder runs only on Windows; run it with cargo xtask game-data build-schema"
    )]
    NotWindows,
    #[error("cannot load {path} (Windows error {code})")]
    LibraryUnloadable { path: PathBuf, code: u32 },
    /// A Steam library in the process is not soular's stub, or Steam's client
    /// library is loaded. Nothing of the game ran after it was found.
    #[error("{path} is loaded and is not soular's Steam stub")]
    SteamLibraryNotStub { path: PathBuf },
    #[error("the Steam stubs from {directory} are not both loaded")]
    MissingStubs { directory: PathBuf },
    #[error("cannot list the process's libraries (Windows error {code})")]
    ModuleListUnreadable { code: u32 },
    /// Windows gave a library of the process an empty or cut file name, so the
    /// library check cannot tell what it is.
    #[error("cannot read the whole file name of a library in the process (read {name:?})")]
    ModuleNameUnreadable { name: String },
    #[error("{library} does not export {name}")]
    MissingExport {
        library: GameLibrary,
        name: &'static str,
    },
    #[error("{library} has no interface {name}")]
    MissingInterface {
        library: GameLibrary,
        name: &'static str,
    },
    #[error("{data} at {address:#x} does not have the expected shape")]
    UnexpectedData { data: ValveData, address: Address },
    #[error("{kind} is {value}, over the limit of {limit}")]
    LimitExceeded {
        kind: SchemaBuilderLimitKind,
        value: usize,
        limit: usize,
    },
    #[error("the flags of {class_name}.{field_name} break the rule that {rule}")]
    InvalidFieldFlags {
        class_name: String,
        field_name: String,
        rule: FieldFlagRule,
    },
    #[error("no entity class has a network registration")]
    NoNetworkedClasses,
    #[error("the build gave no networked class a serializer")]
    NothingBuilt,
    #[error("no address is free for an inert interface object")]
    InertObjectUnallocatable,
    #[error("{call} failed")]
    CallFailed { call: ValveCall },
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum NativeOracleProblem {
    #[error("the exact five-library input hashes are required")]
    LibraryHashes,
    #[error("at least one fixture case is required")]
    EmptyCases,
    #[error("a payload type name is empty or too long")]
    PayloadName,
    #[error("factory-identity mode does not consume wire bytes")]
    IdentityHasWire,
    #[error("a case name is empty, too long, or repeated")]
    CaseName,
    #[error("{library_name} is not available in the isolated host")]
    UnsupportedLibrary { library_name: String },
    #[error("the requested source library hash differs")]
    SourceMismatch,
    #[error("this exact source set has no qualified native-oracle lifecycle profile")]
    MissingOracleProfile,
    #[error("no qualified network transport is available")]
    MissingTransport,
    #[error("found {candidate_count} qualified payload candidates, expected one")]
    Candidates { candidate_count: usize },
    #[error("found {factory_count} qualified factory addresses, expected one")]
    Factories { factory_count: usize },
    #[error("a returned native object or metadata pair differs from its qualified identity")]
    RuntimeIdentity,
    #[error("native serialization changed a protected buffer guard")]
    BufferGuard,
    #[error("the native leaf codec returned an invalid result or cursor")]
    LeafRead,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayoutCandidateEvidence {
    pub offsets_bytes: BTreeMap<&'static str, usize>,
    pub observed_element_count: usize,
    pub interpretation_sha256: Sha256,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ImageProblem {
    #[error("the type descriptor at {name_rva:?} is invalid")]
    InvalidTypeDescriptor { name_rva: Rva },
    #[error("the complete object locator at {locator:?} is invalid")]
    InvalidObjectLocator { locator: Rva },
    #[error("the class hierarchy at {hierarchy:?} is invalid")]
    InvalidClassHierarchy { hierarchy: Rva },
    #[error("the type descriptor at {type_descriptor:?} has no valid vtable")]
    MissingRttiVtable { type_descriptor: Rva },
    #[error("the vtable at {vtable:?} exceeds its bound")]
    InvalidRttiVtable { vtable: Rva },
    #[error("machine {machine:#x} is not x86-64")]
    UnsupportedMachine { machine: u16 },
    #[error("the image size {size_bytes} is outside 1..={limit}")]
    InvalidImageSize { size_bytes: usize, limit: usize },
    #[error("it is not a Windows library")]
    NotWindowsLibrary,
    #[error("it is not a 64-bit library")]
    Not64Bit,
    #[error("a header or table is truncated")]
    Truncated,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Anchor {
    CodegenDatabaseLog,
    EntityClassList,
    NetworkClassList,
    EntitySystemInit,
    EntitySystemCreate,
    EntityNetworking,
    BuildFilterVtable,
    BuildEntityNetworking,
    AliasRegistrations,
    FlattenedSerializerVtable,
    FlattenedSerializersVtable,
    SerializerMessageVtables,
    WriteSerializerInfos,
    NetworkMessagesVtable,
    CoordinateEncoding,
    CodegenFieldNetworkName,
    SchemaDeclaredClass,
    HeroDefaults,
}

impl fmt::Display for Anchor {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::CodegenDatabaseLog => {
                "the codegen database log line (builds before 6127 have none)"
            }
            Self::EntityClassList => "the entity class list",
            Self::NetworkClassList => "the network class registrations",
            Self::EntitySystemInit => "the entity system init",
            Self::EntitySystemCreate => "the entity system create function",
            Self::EntityNetworking => "the entity networking step",
            Self::BuildFilterVtable => "the build filter vtable",
            Self::BuildEntityNetworking => "the entity networking build function",
            Self::AliasRegistrations => "the alias registrations",
            Self::FlattenedSerializerVtable => "the flattened serializer message vtable",
            Self::FlattenedSerializersVtable => "the flattened serializers vtable",
            Self::SerializerMessageVtables => "the serializer message vtables",
            Self::WriteSerializerInfos => "the serializer infos writer",
            Self::NetworkMessagesVtable => "the network messages vtable",
            Self::CoordinateEncoding => "the coordinate encoding getter",
            Self::CodegenFieldNetworkName => "the native field network-name member",
            Self::HeroDefaults => "the hero schema and its default constructor",
            Self::SchemaDeclaredClass => "the native schema declared-class relation",
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layout {
    EntityClasses,
    ClassNames,
    FlattenedSerializer,
    CodegenFieldName,
    CodegenFieldFlags,
    SchemaClass,
    CodegenClasses,
}

impl fmt::Display for Layout {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::EntityClasses => "the entity class layout",
            Self::ClassNames => "the class name offsets",
            Self::FlattenedSerializer => "the flattened serializer",
            Self::CodegenFieldName => "the codegen field name",
            Self::CodegenFieldFlags => "the codegen field flags",
            Self::SchemaClass => "the schema class layout",
            Self::CodegenClasses => "the codegen class layout",
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValveData {
    EntityClass,
    NetworkClassRegistration,
    ClassInfo,
    SchemaTypeInfo,
    FieldInfo,
    QuantizedFloatAlias,
    CoordinateEncoding,
    Vtable,
    SendTablesMessage,
    OracleMessage,
    OracleMetadata,
}

impl fmt::Display for ValveData {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::EntityClass => "an entity class",
            Self::NetworkClassRegistration => "a network class registration",
            Self::ClassInfo => "a codegen class info",
            Self::SchemaTypeInfo => "a schema enum or class info",
            Self::FieldInfo => "a codegen field info",
            Self::QuantizedFloatAlias => "a quantized-float alias",
            Self::CoordinateEncoding => "the coordinate encoding state",
            Self::Vtable => "an interface vtable",
            Self::OracleMessage => "a native-oracle message",
            Self::OracleMetadata => "native-oracle metadata",
            Self::SendTablesMessage => "the send tables message",
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldFlagRule {
    FixedArray,
    Composite,
    Handle,
    StrongHandle,
    Pointer,
    Vector,
    SignedEnum,
    OneKind,
    TypeSafeFloat,
    TypeSafeInteger,
    BuiltIn,
    /// The weak-handle, modifier-handle and network-array flags are never set; no
    /// stored version sets them, so their meaning is unchecked.
    NeverSet,
}

impl fmt::Display for FieldFlagRule {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::FixedArray => "the fixed-array flag is set exactly when the length is positive",
            Self::Composite => "a field has a nested class exactly when it is not atomic, built-in, an enum or a boxed number",
            Self::Handle => "the handle flag is set exactly when the encoded type is a CHandle",
            Self::StrongHandle => "the strong-handle flag is set exactly when the encoded type ends with Strong, never with the handle flag",
            Self::Pointer => "the pointer flag is set exactly when the raw type ends with *",
            Self::Vector => "the vector flag is set exactly when the raw and encoded types differ and the field is neither a pointer nor a fixed array",
            Self::SignedEnum => "only an enum is signed",
            Self::OneKind => "at most one of the atomic, built-in, enum and pointer flags is set",
            Self::TypeSafeFloat => "a boxed float's underlying type is a float",
            Self::TypeSafeInteger => "a boxed integer's underlying type is an integer",
            Self::BuiltIn => "a built-in type is bool, char, an integer or a float",
            Self::NeverSet => "the weak-handle, modifier-handle and network-array flags are never set",
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SchemaBuilderLimitKind {
    CodegenClasses,
    Fields,
    Parents,
    Aliases,
    EnumValues,
    VectorElements,
    OracleCases,
    OracleBytes,
    ProcessModules,
    SendTablesBytes,
}

impl fmt::Display for SchemaBuilderLimitKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::CodegenClasses => "the codegen class count",
            Self::Fields => "the field count of a codegen class",
            Self::Parents => "the parent count of a codegen class",
            Self::Aliases => "the quantized-float alias count",
            Self::EnumValues => "the value count of a schema enum",
            Self::OracleCases => "the native-oracle case count",
            Self::OracleBytes => "the native-oracle byte count",
            Self::ProcessModules => "the library count of the builder's process",
            Self::SendTablesBytes => "the byte size of the send tables message",
            Self::VectorElements => "the element count of a vector passed to Valve's code",
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValveCall {
    SchemaSystemConnect,
    SchemaSystemInit,
    ServerConnect,
    MessageCreate,
    WriteSerializerInfos,
}

impl fmt::Display for ValveCall {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::SchemaSystemConnect => "connecting the schema system",
            Self::SchemaSystemInit => "initializing the schema system",
            Self::ServerConnect => "connecting the server",
            Self::MessageCreate => "creating the send tables message",
            Self::WriteSerializerInfos => "writing the serializer infos",
        })
    }
}
