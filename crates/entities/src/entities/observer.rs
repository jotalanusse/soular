use std::ops::Range;

use soular_ids::{ClassId, EntityIndex, EntitySerial};

use crate::{EntityError, FieldPath, FieldValue};

use super::packet::EntityEntryOperation;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum EntityBufferId {
    EntityData,
    PayloadSizes,
    Baseline(ClassId),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EntityBitSpan {
    pub buffer: EntityBufferId,
    pub start_bits: usize,
    pub end_bits: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EntityPayloadId {
    pub buffer: EntityBufferId,
    pub entity_index: EntityIndex,
    pub class_id: ClassId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntitySkipReason {
    ClassFiltered,
    UnavailableState,
    UndecodableClass,
    InvalidPayload,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EntityCreateHeader {
    pub class_id: ClassId,
    pub serial_number: EntitySerial,
    pub reserved_varint: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntitySpanKind {
    EntryHeader {
        entity_index: EntityIndex,
        operation: EntityEntryOperation,
        create: Option<EntityCreateHeader>,
    },
    PayloadSize {
        entity_index: EntityIndex,
        payload_index: usize,
    },
    FieldPaths {
        payload: EntityPayloadId,
    },
    Skipped {
        entity_index: EntityIndex,
        class_id: ClassId,
        reason: EntitySkipReason,
    },
    Alignment,
}

#[derive(Debug, Clone)]
pub enum EntityObservation<'value> {
    Begin,
    Buffer {
        buffer: EntityBufferId,
        bytes: &'value [u8],
        /// Byte range in the `PacketEntities` body; absent for a baseline buffer.
        body_range: Option<Range<usize>>,
    },
    Span {
        span: EntityBitSpan,
        kind: EntitySpanKind,
    },
    BaselineReference {
        entity_index: EntityIndex,
        class_id: ClassId,
        encoded: &'value [u8],
        was_cached: bool,
    },
    BeginPayload {
        payload: EntityPayloadId,
    },
    FieldValue {
        payload: EntityPayloadId,
        path: FieldPath,
        span: EntityBitSpan,
        /// The written value, including children hidden by an absent non-polymorphic pointer.
        value: Option<FieldValue<'value>>,
        /// Stored pointer selector: 0 absent, 1 primary, and 2+n alternative n.
        presence_selector: Option<u64>,
    },
    CommitPayload {
        payload: EntityPayloadId,
    },
    RollbackPayload {
        payload: EntityPayloadId,
        error: &'value EntityError,
    },
    End {
        result: Result<(), &'value EntityError>,
    },
}

/// Buffer IDs are scoped to one apply. Payload spans and values are provisional
/// until `CommitPayload`; `RollbackPayload` discards them before a lenient skip.
pub trait EntityObserver {
    /// False disables callbacks and value lookup for this observer type.
    const IS_ENABLED: bool = true;

    fn observe(&mut self, observation: EntityObservation<'_>);
}

pub(super) struct Unobserved;

impl EntityObserver for Unobserved {
    const IS_ENABLED: bool = false;

    fn observe(&mut self, _observation: EntityObservation<'_>) {}
}

pub(super) fn observe_span<Observer: EntityObserver>(
    observer: &mut Observer,
    buffer: EntityBufferId,
    range_bits: Range<usize>,
    kind: EntitySpanKind,
) {
    if Observer::IS_ENABLED && !(range_bits.is_empty() && matches!(kind, EntitySpanKind::Alignment))
    {
        observer.observe(EntityObservation::Span {
            span: EntityBitSpan {
                buffer,
                start_bits: range_bits.start,
                end_bits: range_bits.end,
            },
            kind,
        });
    }
}

pub(super) fn finish_payload<Observer: EntityObserver>(
    observer: &mut Observer,
    payload: EntityPayloadId,
    result: &Result<(), EntityError>,
) {
    if Observer::IS_ENABLED {
        observer.observe(match result {
            Ok(()) => EntityObservation::CommitPayload { payload },
            Err(error) => EntityObservation::RollbackPayload { payload, error },
        });
    }
}
