use std::collections::BTreeMap;
use std::ops::Range;

use soular_bitstream::BITS_PER_BYTE;
use soular_entities::{
    EntityBitSpan, EntityBufferId, EntityObservation, EntityObserver, EntityPayloadId,
    EntitySpanKind, FieldValue, OwnedFieldValue,
};
use soular_ids::EntityIndex;

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Value {
    pub(super) payload: EntityPayloadId,
    pub(super) path: Vec<u16>,
    pub(super) span: EntityBitSpan,
    pub(super) value: Option<OwnedFieldValue>,
    pub(super) presence_selector: Option<u64>,
}

#[derive(Debug, Default)]
pub(super) struct Recording {
    pub(super) buffers: BTreeMap<EntityBufferId, (Vec<u8>, Option<Range<usize>>)>,
    pub(super) spans: Vec<(EntityBitSpan, EntitySpanKind)>,
    pub(super) values: Vec<Value>,
    pending_spans: Vec<(EntityBitSpan, EntitySpanKind)>,
    pending_values: Vec<Value>,
    active: Option<EntityPayloadId>,
    pub(super) commits: Vec<EntityPayloadId>,
    pub(super) rollbacks: Vec<(EntityPayloadId, usize, usize)>,
    pub(super) baseline_references: Vec<(EntityIndex, bool, Vec<u8>)>,
    pub(super) borrowed_addresses: Vec<usize>,
    pub(super) result: Option<bool>,
}

impl Recording {
    pub(super) fn assert_partition(&self, body: &[u8]) {
        for (buffer, (bytes, body_range)) in &self.buffers {
            if let Some(body_range) = body_range {
                assert_eq!(&body[body_range.clone()], bytes);
            }
            let mut ranges = self
                .spans
                .iter()
                .map(|(span, _)| span)
                .chain(self.values.iter().map(|value| &value.span))
                .filter(|span| span.buffer == *buffer)
                .map(|span| span.start_bits..span.end_bits)
                .collect::<Vec<_>>();
            ranges.sort_by_key(|range| (range.start, range.end));
            let mut position_bits = 0;
            for range in ranges {
                assert_eq!(range.start, position_bits, "{buffer:?}: {range:?}");
                assert!(range.start <= range.end);
                position_bits = range.end;
            }
            assert_eq!(position_bits, bytes.len() * BITS_PER_BYTE, "{buffer:?}");
        }
    }
}

impl EntityObserver for Recording {
    fn observe(&mut self, observation: EntityObservation<'_>) {
        match observation {
            EntityObservation::Begin => assert!(self.active.is_none()),
            EntityObservation::Buffer {
                buffer,
                bytes,
                body_range,
            } => {
                if let Some(previous) = self
                    .buffers
                    .insert(buffer, (bytes.to_vec(), body_range.clone()))
                {
                    assert_eq!(previous, (bytes.to_vec(), body_range));
                }
            }
            EntityObservation::Span { span, kind } => {
                if self.active.is_some() {
                    self.pending_spans.push((span, kind));
                } else {
                    self.spans.push((span, kind));
                }
            }
            EntityObservation::BaselineReference {
                entity_index,
                encoded,
                was_cached,
                ..
            } => {
                self.baseline_references
                    .push((entity_index, was_cached, encoded.to_vec()));
            }
            EntityObservation::BeginPayload { payload } => {
                assert!(self.active.replace(payload).is_none());
                assert_eq!(self.pending_spans, []);
                assert_eq!(self.pending_values, []);
            }
            EntityObservation::FieldValue {
                payload,
                path,
                span,
                value,
                presence_selector,
            } => {
                assert_eq!(self.active, Some(payload));
                if let Some(FieldValue::String(bytes) | FieldValue::Bytes(bytes)) = value {
                    self.borrowed_addresses.push(bytes.as_ptr().addr());
                }
                self.pending_values.push(Value {
                    payload,
                    path: path.components().to_vec(),
                    span,
                    value: value.map(FieldValue::to_owned_value),
                    presence_selector,
                });
            }
            EntityObservation::CommitPayload { payload } => {
                assert_eq!(self.active.take(), Some(payload));
                self.commits.push(payload);
                self.spans.append(&mut self.pending_spans);
                self.values.append(&mut self.pending_values);
            }
            EntityObservation::RollbackPayload { payload, .. } => {
                assert_eq!(self.active.take(), Some(payload));
                self.rollbacks
                    .push((payload, self.pending_spans.len(), self.pending_values.len()));
                self.pending_spans.clear();
                self.pending_values.clear();
            }
            EntityObservation::End { result } => {
                assert!(self.active.is_none());
                self.result = Some(result.is_ok());
            }
        }
    }
}

pub(super) fn ranges(recording: &Recording, buffer: EntityBufferId) -> Vec<Range<usize>> {
    let mut ranges = recording
        .spans
        .iter()
        .map(|(span, _)| span)
        .chain(recording.values.iter().map(|value| &value.span))
        .filter(|span| span.buffer == buffer)
        .map(|span| span.start_bits..span.end_bits)
        .collect::<Vec<_>>();
    ranges.sort_by_key(|range| (range.start, range.end));
    ranges
}
