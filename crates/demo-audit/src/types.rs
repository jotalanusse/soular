use std::fmt;
use std::ops::Range;

use soular_demo::frames::CommandKind;
use soular_demo::ids::{ClassId, EntityIndex, MessageId, RowIndex, TableId};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AuditError {
    #[error("{kind} is {value}, over the limit of {limit}")]
    LimitExceeded {
        kind: AuditLimitKind,
        value: usize,
        limit: usize,
    },
    #[error("a bit count, offset or revision of the audit does not fit in 64 bits")]
    CounterOverflow,
    #[error("cannot read the protobuf field at byte {position_bytes} of {buffer}")]
    InvalidProtobuf {
        buffer: AuditBufferId,
        position_bytes: usize,
    },
    #[error("cannot read the packet message at bit {position_bits} of {buffer}")]
    InvalidPacket {
        buffer: AuditBufferId,
        position_bits: usize,
    },
    #[error("a message classification claims interpretation without a protobuf layout")]
    InvalidDisposition,
    #[error("the proto set has no message type {message_name}")]
    MissingMessageType { message_name: &'static str },
    #[error("message type {message_name} has no message field {field_name}")]
    MissingLayoutField {
        message_name: &'static str,
        field_name: &'static str,
    },
    #[error("the decoder's observations of {buffer} break the observer protocol: {kind}")]
    InvalidObservation {
        buffer: AuditBufferId,
        kind: InvalidObservationKind,
    },
    #[error("{buffer} does not exist")]
    UnknownBuffer { buffer: AuditBufferId },
    #[error(
        "the range {start_bits}..{end_bits} does not fit in {buffer}, which has {size_bits} bits"
    )]
    InvalidRange {
        buffer: AuditBufferId,
        start_bits: u64,
        end_bits: u64,
        size_bits: u64,
    },
    #[error("no region covers bits {start_bits}..{end_bits} of {buffer}")]
    MissingRegion {
        buffer: AuditBufferId,
        start_bits: u64,
        end_bits: u64,
    },
    #[error("two ranges of {buffer} overlap at bit {position_bits}")]
    OverlappingRanges {
        buffer: AuditBufferId,
        position_bits: u64,
    },
    #[error("two file fragments overlap at byte {offset_bytes}")]
    OverlappingFragments { offset_bytes: u64 },
    #[error("the sources of {buffer} do not match its size")]
    SourceSizeMismatch { buffer: AuditBufferId },
    #[error("{buffer} has neither a source link nor an explicitly unqualified origin")]
    MissingSource { buffer: AuditBufferId },
    #[error("the delegated range {start_bits}..{end_bits} of {buffer} has no child source link")]
    MissingDelegation {
        buffer: AuditBufferId,
        start_bits: u64,
        end_bits: u64,
    },
    #[error("the source link of {buffer} names the buffer itself or a later one")]
    SourceCycle { buffer: AuditBufferId },
    #[error("the checkpoint belongs to another batch or to a discarded branch")]
    InvalidCheckpoint,
    #[error("a source in batch {batch_id} names the later batch {source_batch_id}")]
    FutureSourceBatch { source_batch_id: u64, batch_id: u64 },
    #[error("a source names a discarded revision of {buffer}")]
    SourceIdentityMismatch { buffer: AuditBufferId },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AuditLimitKind {
    Buffers,
    Regions,
    SourceLinks,
    References,
    Diagnostics,
    RowOrigins,
    Depth,
}

impl fmt::Display for AuditLimitKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Buffers => "the buffer count of one batch",
            Self::Regions => "the region count of one batch",
            Self::SourceLinks => "the source link count of one batch",
            Self::References => "the reference count of one batch",
            Self::Diagnostics => "the diagnostic count of one batch",
            Self::RowOrigins => "the row origin count of the string tables",
            Self::Depth => "the nesting depth of a protobuf message",
        })
    }
}

/// A way the entity or string-table decoder's observations can break the order the audit
/// relies on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum InvalidObservationKind {
    UnannouncedEntityBuffer,
    UnannouncedTableBuffer,
    TableBufferBeforeTableId,
    KeyWithoutSuffix,
    CommitWithoutRow,
    CommitForOtherRow,
}

impl fmt::Display for InvalidObservationKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::UnannouncedEntityBuffer => "a span names an entity buffer never announced",
            Self::UnannouncedTableBuffer => "a span names a string-table buffer never announced",
            Self::TableBufferBeforeTableId => "a string-table buffer arrives before its table id",
            Self::KeyWithoutSuffix => "a written key has no key-suffix span",
            Self::CommitWithoutRow => "a row is committed without being begun",
            Self::CommitForOtherRow => "the committed row is not the row begun",
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AuditLimits {
    pub max_buffers: usize,
    pub max_regions: usize,
    pub max_source_links: usize,
    pub max_references: usize,
    pub max_diagnostics: usize,
    /// Bounds the retained row origins of the string tables and the row origins of one snapshot.
    pub max_row_origins: usize,
    pub max_depth: usize,
}

impl Default for AuditLimits {
    fn default() -> Self {
        Self {
            max_buffers: 1 << 16,
            max_regions: 1 << 20,
            max_source_links: 1 << 18,
            max_references: 1 << 18,
            max_diagnostics: 1 << 18,
            max_row_origins: 1 << 18,
            max_depth: 100,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AuditBufferId(pub usize);

impl fmt::Display for AuditBufferId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "buffer {}", self.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AuditBufferKey {
    pub batch_id: u64,
    pub buffer: AuditBufferId,
    /// Distinguishes a local ID reused after rollback.
    pub revision: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuditBufferKind {
    FileFragment,
    FrameBody {
        command: CommandKind,
    },
    Protobuf {
        message_name: &'static str,
    },
    NetworkMessage {
        message_id: MessageId,
        message_name: Option<&'static str>,
    },
    PacketMessages,
    EntityData,
    EntityPayloadSizes,
    InstanceBaseline {
        class_id: ClassId,
    },
    StringTableEntries {
        table_id: TableId,
    },
    StringTableKey {
        table_id: TableId,
        row_index: RowIndex,
    },
    StringTableValue {
        table_id: TableId,
        row_index: RowIndex,
    },
    Opaque,
}

impl AuditBufferKind {
    /// The kind's name in the qualification report, without the buffer's identifiers.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::FileFragment => "file_fragment",
            Self::FrameBody { .. } => "frame",
            Self::Protobuf { .. } => "protobuf",
            Self::NetworkMessage { .. } => "network",
            Self::PacketMessages => "packet_messages",
            Self::EntityData => "entity_data",
            Self::EntityPayloadSizes => "entity_payload_sizes",
            Self::InstanceBaseline { .. } => "instance_baseline",
            Self::StringTableEntries { .. } => "string_table_entries",
            Self::StringTableKey { .. } => "string_table_key",
            Self::StringTableValue { .. } => "string_table_value",
            Self::Opaque => "opaque",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AuditPhysicalSource {
    pub offset_bytes: u64,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditBuffer {
    pub key: AuditBufferKey,
    pub kind: AuditBufferKind,
    pub size_bits: u64,
    pub physical_source: Option<AuditPhysicalSource>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
/// Classifies consumed syntax or an exclusion; it does not certify independent value checks.
pub enum AuditStatus {
    Interpreted,
    Delegated,
    Opaque,
    Unknown,
    Filtered,
    Unsupported,
    Unqualified(AuditUnqualifiedReason),
}

impl AuditStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Interpreted => "interpreted",
            Self::Delegated => "delegated",
            Self::Opaque => "opaque",
            Self::Unknown => "unknown",
            Self::Filtered => "filtered",
            Self::Unsupported => "unsupported",
            Self::Unqualified(reason) => match reason {
                AuditUnqualifiedReason::PacketResidual => "unqualified_packet_residual",
                AuditUnqualifiedReason::DecoderError => "unqualified_decoder_error",
                AuditUnqualifiedReason::MissingState => "unqualified_missing_state",
                AuditUnqualifiedReason::MissingOrigin => "unqualified_missing_origin",
                AuditUnqualifiedReason::AmbiguousAssociation => "unqualified_ambiguous_association",
                AuditUnqualifiedReason::UnresolvedAssociation => {
                    "unqualified_unresolved_association"
                }
                AuditUnqualifiedReason::Residual => "unqualified_residual",
            },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum AuditUnqualifiedReason {
    PacketResidual,
    DecoderError,
    MissingState,
    MissingOrigin,
    AmbiguousAssociation,
    UnresolvedAssociation,
    Residual,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuditRegionKind {
    Preamble,
    FrameHeader,
    EncodedFrameBody,
    ProtobufField {
        message_name: &'static str,
        number: u32,
    },
    ProtobufFieldHeader {
        message_name: &'static str,
        number: u32,
    },
    ProtobufGroupEnd {
        message_name: &'static str,
        number: u32,
    },
    PacketHeader {
        message_id: MessageId,
    },
    PacketBody {
        message_id: MessageId,
    },
    EntityHeader {
        entity_index: EntityIndex,
    },
    EntityPayloadSize {
        entity_index: EntityIndex,
    },
    EntityFieldPaths {
        entity_index: EntityIndex,
        class_id: ClassId,
    },
    EntityValue {
        entity_index: EntityIndex,
        class_id: ClassId,
        field_path: Vec<u16>,
        value_kind: AuditValueKind,
        negative_zero_components: usize,
        nonfinite_components: usize,
        presence_selector: Option<u64>,
    },
    StringTableHeader {
        table_id: TableId,
        row_index: RowIndex,
    },
    StringTableKey {
        table_id: TableId,
        row_index: RowIndex,
    },
    StringTableValue {
        table_id: TableId,
        row_index: RowIndex,
    },
    Alignment,
    Residual,
    Payload,
}

impl AuditRegionKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Preamble => "preamble",
            Self::FrameHeader => "frame_header",
            Self::EncodedFrameBody => "encoded_frame_body",
            Self::ProtobufField { .. } => "protobuf_field",
            Self::ProtobufFieldHeader { .. } => "protobuf_field_header",
            Self::ProtobufGroupEnd { .. } => "protobuf_group_end",
            Self::PacketHeader { .. } => "packet_header",
            Self::PacketBody { .. } => "packet_body",
            Self::EntityHeader { .. } => "entity_header",
            Self::EntityPayloadSize { .. } => "entity_payload_size",
            Self::EntityFieldPaths { .. } => "entity_field_paths",
            Self::EntityValue { .. } => "entity_value",
            Self::StringTableHeader { .. } => "string_table_header",
            Self::StringTableKey { .. } => "string_table_key",
            Self::StringTableValue { .. } => "string_table_value",
            Self::Alignment => "alignment",
            Self::Residual => "residual",
            Self::Payload => "payload",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuditValueKind {
    Bool,
    Signed64,
    Unsigned64,
    Float32,
    Floats32 { component_count: usize },
    String,
    Bytes,
    Presence,
    ElementCount,
    Unavailable,
}

impl AuditValueKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Bool => "bool",
            Self::Signed64 => "signed64",
            Self::Unsigned64 => "unsigned64",
            Self::Float32 => "float32",
            Self::Floats32 { .. } => "floats32",
            Self::String => "string",
            Self::Bytes => "bytes",
            Self::Presence => "presence",
            Self::ElementCount => "element_count",
            Self::Unavailable => "unavailable",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuditDiagnosticKind {
    ProtobufRejected,
    EntityRejected,
    StringTableRejected,
    ServerInfoRejected,
    SchemaUnbuildable,
    StateUnusable,
    MissingLayout,
    UnknownFrame,
    UnknownMessage,
    SourceUnavailable,
    ValueUnavailable,
    UnclassifiedSuffix,
    CachedBaselineUnobserved,
    AssociationMismatch,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditDiagnostic {
    pub buffer: AuditBufferId,
    pub kind: AuditDiagnosticKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditRegion {
    pub buffer: AuditBufferId,
    pub range_bits: Range<u64>,
    pub kind: AuditRegionKind,
    pub status: AuditStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuditTransform {
    Direct,
    BitCopy,
    Snappy,
    Dictionary,
    PriorState,
    /// The fixed-value byte view rounds its bit width up to whole bytes.
    BitPacking,
}

impl AuditTransform {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Direct => "direct",
            Self::BitCopy => "bit_copy",
            Self::Snappy => "snappy",
            Self::Dictionary => "dictionary",
            Self::PriorState => "prior_state",
            Self::BitPacking => "bit_packing",
        }
    }
}

/// Prior-batch claims require the caller's sealed origin registry. This ledger
/// authenticates current-batch identities and bounds, and rejects future batches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditSourceRange {
    pub buffer: AuditBufferKey,
    pub buffer_size_bits: u64,
    pub range_bits: Range<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditSourceLink {
    pub buffer: AuditBufferId,
    pub target_range_bits: Range<u64>,
    pub source: AuditSourceRange,
    pub transform: AuditTransform,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuditReferenceKind {
    Baseline {
        entity_index: EntityIndex,
        class_id: ClassId,
        was_cached: bool,
        origin: AuditBaselineOrigin,
    },
    StringTableKey {
        table_id: TableId,
        row_index: RowIndex,
    },
    StringTableValue {
        table_id: TableId,
        row_index: RowIndex,
    },
    DictionaryKey {
        table_id: TableId,
        row_index: RowIndex,
        source_entry_index: Option<usize>,
        requested_prefix_size_bytes: usize,
        used_prefix_size_bytes: usize,
    },
}

impl AuditReferenceKind {
    /// A baseline is named by whether it was cached and, if so, whether its decode was observed.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Baseline {
                was_cached: false, ..
            } => "baseline_encoded",
            Self::Baseline {
                origin: AuditBaselineOrigin::Decoded,
                ..
            } => "baseline_cached_observed",
            Self::Baseline { .. } => "baseline_cached_unobserved",
            Self::StringTableKey { .. } => "inherited_string_table_key",
            Self::StringTableValue { .. } => "string_table_value",
            Self::DictionaryKey { .. } => "dictionary_key",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuditBaselineOrigin {
    Encoded,
    Decoded,
    Unobserved,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditReference {
    pub consumer: AuditBufferId,
    pub kind: AuditReferenceKind,
    pub source: Option<AuditSourceRange>,
}
