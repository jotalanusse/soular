mod data;
mod decoder;
mod entities;
mod error;
mod field_path;
mod field_type;
mod layout;
mod quantized_float;
mod schema;
mod state;
mod storage;
mod value;
mod walk;

pub use entities::{
    ChangeView, Changes, ClassFilter, DecodeMode, Entities, EntityBitSpan, EntityBufferId,
    EntityChangeKind, EntityCreateHeader, EntityDifference, EntityEntryOperation, EntityLimits,
    EntityObservation, EntityObserver, EntityOptions, EntityPayloadId, EntitySkipReason,
    EntitySpanKind, EntityView, PreviousValues, SkippedEntity,
};
pub use error::{
    DecoderProblem, EntityError, EntityLimitKind, EntityLocation, FieldPathProblem, FieldProblem,
    FieldWriteProblem, QuantizedFloatProblem, ReferenceKind, SchemaError, SchemaLimitKind,
    UndecodableField, UnsupportedFeature,
};
pub use field_path::FieldPath;
pub use schema::{
    Class, CoordinateParameters, Field, FieldDefinition, FieldKey, FieldKind, LayoutFingerprint,
    LayoutFingerprintId, QuantizedFloatAlias, Schema, SendTables, Serializer, SerializerDefinition,
    SerializerId, SerializerReference, ServerSettings,
};
pub use storage::{FieldStorage, SerializerStorage, StoragePosition, ValueCursor};
pub use value::{FieldValue, Floats, OwnedFieldValue, ValueKind};

const _: () = assert!(
    usize::BITS == u64::BITS,
    "soular builds only for 64-bit targets"
);

#[expect(
    clippy::cast_possible_truncation,
    reason = "soular builds only for 64-bit targets"
)]
pub(crate) const fn usize_from_u64(value: u64) -> usize {
    value as usize
}
