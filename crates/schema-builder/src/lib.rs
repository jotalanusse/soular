mod address;
mod anchors;
mod code;
#[cfg(any(windows, test))]
mod codegen_layout;
#[cfg(any(windows, test))]
mod codegen_reader;
#[cfg(any(windows, test))]
mod declared_types;
#[cfg(any(windows, test))]
mod entity_classes;
mod error;
#[cfg(any(windows, test))]
mod field_flags;
#[cfg(windows)]
mod harness;
mod hero_defaults;
mod image;
mod image_analysis;
#[cfg(any(windows, test))]
mod layout;
mod library;
#[cfg(any(windows, test))]
mod memory;
#[cfg(any(windows, test))]
mod messages;
#[cfg(any(windows, test))]
mod module_list;
mod native_descriptors;
mod native_field_path;
mod native_layout;
mod native_messages;
#[cfg(any(windows, test))]
mod native_oracle;
mod native_oracle_pilot;
#[cfg(any(windows, test))]
mod schema_layout;
mod search;
mod source_family;
mod stub;
mod valve_names;

pub use address::Address;
pub use anchors::{NetworkSystemAnchors, ServerAnchors, VtableSlot};
pub use error::{
    Anchor, FieldFlagRule, ImageProblem, Layout, LayoutCandidateEvidence, SchemaBuilderError,
    SchemaBuilderLimitKind, ValveCall, ValveData,
};
#[cfg(windows)]
pub use harness::{BuildOutputs, build, run_native_oracle};
pub use hero_defaults::hero_float_defaults;
pub use image::{DataSection, Import, LibraryImage, Rva};
pub use library::{GameLibrary, STEAM_LIBRARY_NAMES};
pub use native_descriptors::{
    NativeProtoError, NativeProtoExtraction, NativeProtoLibrary, NativeProtoProblem,
    extract_proto_library, extract_proto_set,
};
pub use native_field_path::{NativeFieldPathError, qualify_field_path_codebook};
pub use native_layout::{EntityClassLink, NetworkFieldNames, SchemaClassSource};
pub use native_messages::{NativeMessageError, extract_native_messages};
pub use native_oracle_pilot::NativeOraclePilot;
pub use stub::missing_stub_exports;
pub use valve_names::COORDINATE_PARAMETERS_CLASS_NAME;
