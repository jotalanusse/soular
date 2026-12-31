use std::ops::Range;

use soular_bitstream::BitReader;
use soular_ids::EntityIndex;
use soular_protobuf::{WireFields, WireValue};

use crate::error::UnsupportedFeature;
use crate::{EntityError, usize_from_u64};

use super::observer::{
    EntityBitSpan, EntityBufferId, EntityObservation, EntityObserver, EntitySpanKind,
};

const UPDATED_ENTRIES_FIELD_NUMBER: u32 = 2;
const IS_DELTA_FIELD_NUMBER: u32 = 3;
const UPDATE_BASELINE_FIELD_NUMBER: u32 = 4;
const ENTITY_DATA_FIELD_NUMBER: u32 = 7;
const PAYLOAD_SIZES_FIELD_NUMBER: u32 = 13;
const ALTERNATE_BASELINES_FIELD_NUMBER: u32 = 15;
const VISIBILITY_BITS_FIELD_NUMBER: u32 = 16;
const OPERATION_BITS: usize = 2;
const OPERATION_UPDATE: u64 = 0b00;
const OPERATION_LEAVE: u64 = 0b01;
const OPERATION_CREATE: u64 = 0b10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntityEntryOperation {
    Update,
    Leave,
    Create,
    Delete,
}

impl EntityEntryOperation {
    pub(super) fn read(reader: &mut BitReader<'_>) -> Result<Self, EntityError> {
        let operation_bits = reader
            .read_bits(OPERATION_BITS)
            .map_err(|source| EntityError::InvalidEntryHeader { source })?;
        Ok(match operation_bits {
            OPERATION_UPDATE => Self::Update,
            OPERATION_LEAVE => Self::Leave,
            OPERATION_CREATE => Self::Create,
            _ => Self::Delete,
        })
    }
}

pub(super) struct PacketEntities {
    pub(super) updated_entry_count: usize,
    pub(super) is_delta: bool,
    pub(super) entity_data: Range<usize>,
    pub(super) payload_sizes: Range<usize>,
    pub(super) unsupported: Option<UnsupportedFeature>,
}

pub(super) struct PayloadSizes<'bytes> {
    reader: BitReader<'bytes>,
    next_entry_index: usize,
}

impl<'bytes> PayloadSizes<'bytes> {
    pub(super) fn new(reader: BitReader<'bytes>) -> Self {
        Self {
            reader,
            next_entry_index: 0,
        }
    }

    pub(super) fn next_size_bits<Observer: EntityObserver>(
        &mut self,
        entity_index: EntityIndex,
        observer: &mut Observer,
    ) -> Result<usize, EntityError> {
        let start_bits = self.reader.position_bits();
        let entry_index = self.next_entry_index;
        self.next_entry_index += 1;
        let payload_size_bits =
            self.reader
                .read_uvarint32()
                .map_err(|source| EntityError::InvalidPayloadSize {
                    entry_index,
                    source,
                })? as usize;
        if Observer::IS_ENABLED {
            observer.observe(EntityObservation::Span {
                span: EntityBitSpan {
                    buffer: EntityBufferId::PayloadSizes,
                    start_bits,
                    end_bits: self.reader.position_bits(),
                },
                kind: EntitySpanKind::PayloadSize {
                    entity_index,
                    payload_index: entry_index,
                },
            });
        }
        Ok(payload_size_bits)
    }

    pub(super) fn finish(self) -> Result<(), EntityError> {
        let unread_size_bits = self.reader.remaining_bits();
        if unread_size_bits != 0 {
            return Err(EntityError::TrailingPayloadSizes { unread_size_bits });
        }
        Ok(())
    }
}

pub(super) fn decode_packet_entities(body: &[u8]) -> Result<PacketEntities, EntityError> {
    let mut message = PacketEntities {
        updated_entry_count: 0,
        is_delta: false,
        entity_data: 0..0,
        payload_sizes: 0..0,
        unsupported: None,
    };
    for field in WireFields::new(body) {
        let field = field.map_err(|source| EntityError::Decode { source })?;
        match (field.number, field.value) {
            (UPDATED_ENTRIES_FIELD_NUMBER, WireValue::Varint(updated_entry_count)) => {
                message.updated_entry_count = usize_from_u64(updated_entry_count);
            }
            (IS_DELTA_FIELD_NUMBER, WireValue::Varint(is_delta)) => {
                message.is_delta = is_delta != 0;
            }
            (UPDATE_BASELINE_FIELD_NUMBER, WireValue::Varint(update_baseline))
                if update_baseline != 0 =>
            {
                message.unsupported = Some(UnsupportedFeature::UpdateBaseline);
            }
            (ENTITY_DATA_FIELD_NUMBER, WireValue::LengthDelimited(range)) => {
                message.entity_data = range;
            }
            (PAYLOAD_SIZES_FIELD_NUMBER, WireValue::LengthDelimited(range)) => {
                message.payload_sizes = range;
            }
            (ALTERNATE_BASELINES_FIELD_NUMBER, _) => {
                message.unsupported = Some(UnsupportedFeature::AlternateBaselines);
            }
            (VISIBILITY_BITS_FIELD_NUMBER, WireValue::Varint(has_visibility_bits))
                if has_visibility_bits != 0 =>
            {
                message.unsupported = Some(UnsupportedFeature::VisibilityBits);
            }
            _ => {}
        }
    }
    Ok(message)
}
