#[cfg(test)]
mod tests;

use std::fmt;
use std::io::{Read, Seek};

use soular_bitstream::BITS_PER_BYTE;
use soular_demo::Demo;
use soular_demo::entities::EntityOptions;
use soular_demo::frames::{ContainerError, FrameReader, PREAMBLE_SIZE_BYTES};
use soular_demo::ids::MessageId;
use soular_demo::protos::{MessageAssociation, MessageLayout, ProtoSet};
use soular_demo::tables::StringTableLimits;

#[cfg(test)]
use super::state::MessageResolver;
use super::state::TraceState;
use super::wire::{bits, derived_buffer, to_u64};
use super::{
    AuditBatch, AuditBufferKind, AuditError, AuditLedger, AuditLimits, AuditPhysicalSource,
    AuditRegion, AuditRegionKind, AuditStatus, AuditTransform, AuditUnqualifiedReason,
};

#[derive(Debug, thiserror::Error)]
pub enum AuditReadError {
    #[error("cannot audit the batch at byte {offset_bytes}")]
    Ledger {
        offset_bytes: u64,
        /// The error that caused it.
        source: AuditError,
    },
    #[error(transparent)]
    Container(#[from] ContainerError),
    #[error(
        "the audit starts at byte {offset_bytes}, not at the first frame at byte {expected_offset_bytes}"
    )]
    InvalidStart {
        expected_offset_bytes: u64,
        offset_bytes: u64,
    },
    #[error(
        "the frame at byte {offset_bytes} does not start where the previous one ended, at byte {expected_offset_bytes}"
    )]
    FrameOffsetMismatch {
        expected_offset_bytes: u64,
        offset_bytes: u64,
    },
    #[error("an earlier read failed and left the audit state unknown")]
    AfterError,
}

#[derive(Debug, Clone, Default)]
pub struct AuditOptions {
    pub limits: AuditLimits,
    pub entities: EntityOptions,
    pub string_tables: StringTableLimits,
}

/// Streams bounded metadata batches. Batch IDs are source frame offsets, with 0 for the preamble.
pub struct AuditReader<R> {
    reader: FrameReader<R>,
    proto_set: ProtoSet,
    options: AuditOptions,
    state: TraceState,
    next_offset_bytes: u64,
    has_started: bool,
    has_failed: bool,
}

impl<R: Read + Seek> AuditReader<R> {
    /// Audits the demo from its first frame after the preamble, with the demo's proto set.
    pub fn from_demo(demo: Demo<R>, options: AuditOptions) -> Result<Self, AuditReadError> {
        let proto_set = demo.info().proto_set;
        Self::new(demo.into_frame_reader(), proto_set, options)
    }
}

impl<R: Read> AuditReader<R> {
    pub fn new(
        reader: FrameReader<R>,
        proto_set: ProtoSet,
        options: AuditOptions,
    ) -> Result<Self, AuditReadError> {
        if reader.offset_bytes() != PREAMBLE_SIZE_BYTES {
            return Err(AuditReadError::InvalidStart {
                expected_offset_bytes: PREAMBLE_SIZE_BYTES,
                offset_bytes: reader.offset_bytes(),
            });
        }
        let state = TraceState::new(proto_set, &options);
        Ok(Self {
            reader,
            proto_set,
            options,
            state,
            next_offset_bytes: PREAMBLE_SIZE_BYTES,
            has_started: false,
            has_failed: false,
        })
    }

    #[cfg(test)]
    fn with_resolver(
        reader: FrameReader<R>,
        proto_set: ProtoSet,
        options: AuditOptions,
        resolver: MessageResolver,
    ) -> Result<Self, AuditReadError> {
        let mut audit_reader = Self::new(reader, proto_set, options)?;
        audit_reader.state.set_resolver(resolver);
        Ok(audit_reader)
    }

    pub fn proto_set(&self) -> ProtoSet {
        self.proto_set
    }
    pub fn frame_reader(&self) -> &FrameReader<R> {
        &self.reader
    }

    pub fn next_batch(&mut self) -> Result<Option<AuditBatch>, AuditReadError> {
        if self.has_failed {
            return Err(AuditReadError::AfterError);
        }
        let result = self.read_batch();
        self.has_failed = result.is_err();
        result
    }

    fn read_batch(&mut self) -> Result<Option<AuditBatch>, AuditReadError> {
        if !self.has_started {
            self.has_started = true;
            return preamble_batch(self.options.limits)
                .map(Some)
                .map_err(|source| AuditReadError::Ledger {
                    offset_bytes: 0,
                    source,
                });
        }
        let Some(frame) = self.reader.next_frame()? else {
            return Ok(None);
        };
        if frame.offset_bytes != self.next_offset_bytes {
            return Err(AuditReadError::FrameOffsetMismatch {
                expected_offset_bytes: self.next_offset_bytes,
                offset_bytes: frame.offset_bytes,
            });
        }
        let body_offset_bytes = self.reader.offset_bytes();
        let body = self.reader.read_body()?;
        let batch = (|| {
            let end_offset_bytes = body_offset_bytes
                .checked_add(to_u64(frame.encoded_size_bytes)?)
                .ok_or(AuditError::CounterOverflow)?;
            let mut ledger = AuditLedger::new(frame.offset_bytes, self.options.limits);
            let source_size_bytes = end_offset_bytes - frame.offset_bytes;
            let source_size_bits = source_size_bytes
                .checked_mul(BITS_PER_BYTE as u64)
                .ok_or(AuditError::CounterOverflow)?;
            let header_size_bits = (body_offset_bytes - frame.offset_bytes)
                .checked_mul(BITS_PER_BYTE as u64)
                .ok_or(AuditError::CounterOverflow)?;
            let source = ledger.add_buffer(
                AuditBufferKind::FileFragment,
                source_size_bits,
                Some(AuditPhysicalSource {
                    offset_bytes: frame.offset_bytes,
                    size_bytes: source_size_bytes,
                }),
            )?;
            ledger.add_region(AuditRegion {
                buffer: source,
                range_bits: 0..header_size_bits,
                kind: AuditRegionKind::FrameHeader,
                status: AuditStatus::Interpreted,
            })?;
            ledger.add_region(AuditRegion {
                buffer: source,
                range_bits: header_size_bits..source_size_bits,
                kind: AuditRegionKind::EncodedFrameBody,
                status: AuditStatus::Delegated,
            })?;
            let source_range = ledger.source_range(source, header_size_bits..source_size_bits)?;
            let buffer = derived_buffer(
                &mut ledger,
                AuditBufferKind::FrameBody {
                    command: frame.kind,
                },
                bits(body.len())?,
                source_range,
                if frame.is_compressed {
                    AuditTransform::Snappy
                } else {
                    AuditTransform::Direct
                },
            )?;
            self.state.frame(&mut ledger, buffer, frame, body)?;
            Ok((end_offset_bytes, ledger.finish()?))
        })();
        let (end_offset_bytes, batch) = batch.map_err(|source| AuditReadError::Ledger {
            offset_bytes: frame.offset_bytes,
            source,
        })?;
        self.next_offset_bytes = end_offset_bytes;
        Ok(Some(batch))
    }
}

impl<R> fmt::Debug for AuditReader<R> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AuditReader")
            .field("proto_set", &self.proto_set)
            .field("next_offset_bytes", &self.next_offset_bytes)
            .field("has_started", &self.has_started)
            .field("has_failed", &self.has_failed)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum AuditMessageDisposition {
    Protobuf(&'static MessageLayout),
    Classified(AuditStatus),
}

pub(crate) fn resolve_message(
    proto_set: ProtoSet,
    message_id: MessageId,
) -> AuditMessageDisposition {
    let Some(description) = proto_set.describe_message(message_id) else {
        return AuditMessageDisposition::Classified(AuditStatus::Unknown);
    };
    match description.association {
        MessageAssociation::Protobuf => description
            .type_name
            .and_then(|name| proto_set.message_type(name))
            .map_or(
                AuditMessageDisposition::Classified(AuditStatus::Unsupported),
                |message| AuditMessageDisposition::Protobuf(message.layout),
            ),
        MessageAssociation::Adapter => {
            AuditMessageDisposition::Classified(AuditStatus::Unsupported)
        }
        MessageAssociation::Ambiguous => AuditMessageDisposition::Classified(
            AuditStatus::Unqualified(AuditUnqualifiedReason::AmbiguousAssociation),
        ),
        MessageAssociation::Unresolved => AuditMessageDisposition::Classified(
            AuditStatus::Unqualified(AuditUnqualifiedReason::UnresolvedAssociation),
        ),
    }
}

fn preamble_batch(limits: AuditLimits) -> Result<AuditBatch, AuditError> {
    let mut ledger = AuditLedger::new(0, limits);
    let buffer = ledger.add_buffer(
        AuditBufferKind::FileFragment,
        PREAMBLE_SIZE_BYTES * BITS_PER_BYTE as u64,
        Some(AuditPhysicalSource {
            offset_bytes: 0,
            size_bytes: PREAMBLE_SIZE_BYTES,
        }),
    )?;
    ledger.add_region(AuditRegion {
        buffer,
        range_bits: 0..PREAMBLE_SIZE_BYTES * BITS_PER_BYTE as u64,
        kind: AuditRegionKind::Preamble,
        status: AuditStatus::Interpreted,
    })?;
    ledger.finish()
}
