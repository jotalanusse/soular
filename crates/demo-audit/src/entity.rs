#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet};

use soular_demo::entities::{
    Entities, EntityBufferId, EntityObservation, EntityObserver, EntityPayloadId, EntitySkipReason,
    EntitySpanKind, FieldValue,
};
use soular_demo::ids::ClassId;

#[cfg(test)]
use super::AuditObserver;
use super::wire::{ByteField, bits, derived_buffer, to_u64};
use super::{
    AuditBaselineOrigin, AuditBufferId, AuditBufferKind, AuditCheckpoint, AuditDiagnostic,
    AuditDiagnosticKind, AuditError, AuditLedger, AuditReference, AuditReferenceKind, AuditRegion,
    AuditRegionKind, AuditSourceRange, AuditStatus, AuditTransform, AuditUnqualifiedReason,
    AuditValueKind, InvalidObservationKind,
};

pub(super) struct BaselineOrigins {
    pub encoded: BTreeMap<ClassId, AuditSourceRange>,
    pub decoded: BTreeMap<ClassId, AuditSourceRange>,
}

impl BaselineOrigins {
    pub(super) fn new() -> Self {
        Self {
            encoded: BTreeMap::new(),
            decoded: BTreeMap::new(),
        }
    }
}

pub(super) struct EntityAudit<'audit> {
    pub ledger: &'audit mut AuditLedger,
    pub root: AuditBufferId,
    pub bytes_fields: &'audit [ByteField],
    pub origins: &'audit mut BaselineOrigins,
}

impl EntityAudit<'_> {
    pub(super) fn apply(self, entities: &mut Entities, body: &[u8]) -> Result<bool, AuditError> {
        Adapter::new(self).run(entities, body)
    }
}

#[cfg(test)]
impl<'audit> EntityAudit<'audit> {
    pub(super) fn apply_observed(
        self,
        entities: &mut Entities,
        body: &[u8],
        observer: &'audit mut dyn AuditObserver,
    ) -> Result<bool, AuditError> {
        let mut adapter = Adapter::new(self);
        adapter.observer = Some(observer);
        adapter.run(entities, body)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BaselineCache {
    Cached,
    Uncached,
}

struct Adapter<'audit> {
    audit: EntityAudit<'audit>,
    buffers: BTreeMap<EntityBufferId, AuditBufferId>,
    active: Option<(EntityPayloadId, AuditCheckpoint)>,
    failed: BTreeSet<EntityBufferId>,
    error: Option<AuditError>,
    #[cfg(test)]
    observer: Option<&'audit mut dyn AuditObserver>,
}

impl<'audit> Adapter<'audit> {
    fn new(audit: EntityAudit<'audit>) -> Self {
        Self {
            audit,
            buffers: BTreeMap::new(),
            active: None,
            failed: BTreeSet::new(),
            error: None,
            #[cfg(test)]
            observer: None,
        }
    }

    fn run(mut self, entities: &mut Entities, body: &[u8]) -> Result<bool, AuditError> {
        let result = entities.apply_with_observer(body, &mut self);
        if let Some(error) = self.error {
            return Err(error);
        }
        if result.is_err() {
            self.audit.ledger.add_diagnostic(AuditDiagnostic {
                buffer: self.audit.root,
                kind: AuditDiagnosticKind::EntityRejected,
            })?;
            self.failed.extend(self.buffers.keys().copied());
        }
        for local in &self.failed {
            if let Some(&buffer) = self.buffers.get(local) {
                self.audit.ledger.classify_uncovered(buffer)?;
            }
        }
        Ok(result.is_ok() && self.failed.is_empty())
    }

    fn apply(&mut self, observation: EntityObservation<'_>) -> Result<(), AuditError> {
        match observation {
            EntityObservation::Buffer {
                buffer: buffer @ (EntityBufferId::EntityData | EntityBufferId::PayloadSizes),
                bytes,
                body_range,
            } => self.buffer(buffer, bytes.len(), body_range.as_ref())?,
            EntityObservation::BaselineReference {
                entity_index,
                class_id,
                encoded,
                was_cached,
            } => self.baseline(
                entity_index,
                class_id,
                encoded.len(),
                if was_cached {
                    BaselineCache::Cached
                } else {
                    BaselineCache::Uncached
                },
            )?,
            EntityObservation::Span { span, kind } => {
                let buffer = self.mapped(span.buffer)?;
                let (kind, status) = match kind {
                    EntitySpanKind::EntryHeader { entity_index, .. } => (
                        AuditRegionKind::EntityHeader { entity_index },
                        AuditStatus::Interpreted,
                    ),
                    EntitySpanKind::PayloadSize { entity_index, .. } => (
                        AuditRegionKind::EntityPayloadSize { entity_index },
                        AuditStatus::Interpreted,
                    ),
                    EntitySpanKind::FieldPaths { payload } => (
                        AuditRegionKind::EntityFieldPaths {
                            entity_index: payload.entity_index,
                            class_id: payload.class_id,
                        },
                        AuditStatus::Interpreted,
                    ),
                    EntitySpanKind::Skipped { reason, .. } => (
                        AuditRegionKind::Payload,
                        match reason {
                            EntitySkipReason::ClassFiltered => AuditStatus::Filtered,
                            EntitySkipReason::UndecodableClass => AuditStatus::Unsupported,
                            EntitySkipReason::UnavailableState => {
                                AuditStatus::Unqualified(AuditUnqualifiedReason::MissingState)
                            }
                            EntitySkipReason::InvalidPayload => {
                                AuditStatus::Unqualified(AuditUnqualifiedReason::DecoderError)
                            }
                        },
                    ),
                    EntitySpanKind::Alignment => {
                        (AuditRegionKind::Alignment, AuditStatus::Interpreted)
                    }
                };
                self.audit.ledger.add_region(AuditRegion {
                    buffer,
                    range_bits: to_u64(span.start_bits)?..to_u64(span.end_bits)?,
                    kind,
                    status,
                })?;
            }
            EntityObservation::BeginPayload { payload } => {
                self.active = Some((payload, self.audit.ledger.checkpoint()));
            }
            EntityObservation::FieldValue {
                payload,
                path,
                span,
                value,
                presence_selector,
            } => self.value(payload, path, span, value, presence_selector)?,
            EntityObservation::CommitPayload { payload } => self.commit(payload)?,
            EntityObservation::RollbackPayload { payload, .. } => {
                if let Some((_, checkpoint)) = self.active.take() {
                    self.audit.ledger.rollback(checkpoint)?;
                }
                self.failed.insert(payload.buffer);
                self.audit.ledger.add_diagnostic(AuditDiagnostic {
                    buffer: self.audit.root,
                    kind: AuditDiagnosticKind::EntityRejected,
                })?;
            }
            EntityObservation::Begin
            | EntityObservation::Buffer {
                buffer: EntityBufferId::Baseline(_),
                ..
            }
            | EntityObservation::End { .. } => {}
        }
        Ok(())
    }

    fn commit(&mut self, payload: EntityPayloadId) -> Result<(), AuditError> {
        self.active = None;
        if let EntityBufferId::Baseline(class_id) = payload.buffer {
            let buffer = self.mapped(payload.buffer)?;
            let size_bits = self.audit.ledger.buffers()[buffer.0].size_bits;
            self.audit.origins.decoded.insert(
                class_id,
                self.audit.ledger.source_range(buffer, 0..size_bits)?,
            );
        }
        Ok(())
    }

    fn value(
        &mut self,
        payload: EntityPayloadId,
        path: soular_demo::entities::FieldPath,
        span: soular_demo::entities::EntityBitSpan,
        value: Option<FieldValue<'_>>,
        presence_selector: Option<u64>,
    ) -> Result<(), AuditError> {
        let buffer = self.mapped(span.buffer)?;
        let (value_kind, negative_zero_components, nonfinite_components) = value_shape(value);
        if value.is_none() {
            self.audit.ledger.add_diagnostic(AuditDiagnostic {
                buffer,
                kind: AuditDiagnosticKind::ValueUnavailable,
            })?;
        }
        self.audit.ledger.add_region(AuditRegion {
            buffer,
            range_bits: to_u64(span.start_bits)?..to_u64(span.end_bits)?,
            kind: AuditRegionKind::EntityValue {
                entity_index: payload.entity_index,
                class_id: payload.class_id,
                field_path: path.components().to_vec(),
                value_kind,
                negative_zero_components,
                nonfinite_components,
                presence_selector,
            },
            status: AuditStatus::Interpreted,
        })
    }

    fn mapped(&self, buffer: EntityBufferId) -> Result<AuditBufferId, AuditError> {
        self.buffers
            .get(&buffer)
            .copied()
            .ok_or(AuditError::InvalidObservation {
                buffer: self.audit.root,
                kind: InvalidObservationKind::UnannouncedEntityBuffer,
            })
    }

    fn buffer(
        &mut self,
        local: EntityBufferId,
        size_bytes: usize,
        body_range: Option<&std::ops::Range<usize>>,
    ) -> Result<(), AuditError> {
        if self.buffers.contains_key(&local) {
            return Ok(());
        }
        let kind = match local {
            EntityBufferId::EntityData => AuditBufferKind::EntityData,
            EntityBufferId::PayloadSizes => AuditBufferKind::EntityPayloadSizes,
            EntityBufferId::Baseline(class_id) => AuditBufferKind::InstanceBaseline { class_id },
        };
        let source = body_range
            .and_then(|range| {
                self.audit
                    .bytes_fields
                    .iter()
                    .find(|field| field.root_range_bytes == *range)
            })
            .map(|field| field.source.clone());
        let buffer = if let Some(source) = source {
            derived_buffer(
                self.audit.ledger,
                kind,
                bits(size_bytes)?,
                source,
                AuditTransform::Direct,
            )?
        } else {
            let buffer = self
                .audit
                .ledger
                .add_buffer(kind, bits(size_bytes)?, None)?;
            if size_bytes != 0 {
                self.audit.ledger.add_diagnostic(AuditDiagnostic {
                    buffer,
                    kind: AuditDiagnosticKind::SourceUnavailable,
                })?;
            }
            buffer
        };
        self.buffers.insert(local, buffer);
        Ok(())
    }

    fn baseline(
        &mut self,
        entity_index: soular_demo::ids::EntityIndex,
        class_id: ClassId,
        size_bytes: usize,
        cache: BaselineCache,
    ) -> Result<(), AuditError> {
        let was_cached = cache == BaselineCache::Cached;
        let decoded = self.audit.origins.decoded.get(&class_id).cloned();
        let encoded = self.audit.origins.encoded.get(&class_id).cloned();
        let origin = if !was_cached {
            AuditBaselineOrigin::Encoded
        } else if decoded.is_some() {
            AuditBaselineOrigin::Decoded
        } else {
            AuditBaselineOrigin::Unobserved
        };
        let source = if was_cached {
            decoded.or_else(|| encoded.clone())
        } else {
            encoded.clone()
        };
        self.audit.ledger.add_reference(AuditReference {
            consumer: self.audit.root,
            kind: AuditReferenceKind::Baseline {
                entity_index,
                class_id,
                was_cached,
                origin,
            },
            source,
        })?;
        if was_cached {
            if origin == AuditBaselineOrigin::Unobserved {
                self.audit.ledger.add_diagnostic(AuditDiagnostic {
                    buffer: self.audit.root,
                    kind: AuditDiagnosticKind::CachedBaselineUnobserved,
                })?;
            }
        } else if !self
            .buffers
            .contains_key(&EntityBufferId::Baseline(class_id))
        {
            let kind = AuditBufferKind::InstanceBaseline { class_id };
            let buffer = if let Some(source) = encoded {
                derived_buffer(
                    self.audit.ledger,
                    kind,
                    bits(size_bytes)?,
                    source,
                    AuditTransform::PriorState,
                )?
            } else {
                let buffer = self
                    .audit
                    .ledger
                    .add_buffer(kind, bits(size_bytes)?, None)?;
                self.audit.ledger.add_diagnostic(AuditDiagnostic {
                    buffer,
                    kind: AuditDiagnosticKind::SourceUnavailable,
                })?;
                buffer
            };
            self.buffers
                .insert(EntityBufferId::Baseline(class_id), buffer);
        }
        Ok(())
    }
}

impl EntityObserver for Adapter<'_> {
    fn observe(&mut self, observation: EntityObservation<'_>) {
        if self.error.is_some() {
            return;
        }
        #[cfg(test)]
        if let Some(observer) = &mut self.observer {
            match self.audit.ledger.source_range(
                self.audit.root,
                0..self.audit.ledger.buffers()[self.audit.root.0].size_bits,
            ) {
                Ok(source) => observer.observe_entity(source.buffer, &observation),
                Err(error) => {
                    self.error = Some(error);
                    return;
                }
            }
        }
        self.error = self.apply(observation).err();
    }
}

fn value_shape(value: Option<FieldValue<'_>>) -> (AuditValueKind, usize, usize) {
    let mut negative_zeros = 0;
    let mut nonfinite = 0;
    let kind = match value {
        None => AuditValueKind::Unavailable,
        Some(FieldValue::Bool(_)) => AuditValueKind::Bool,
        Some(FieldValue::Signed(_)) => AuditValueKind::Signed64,
        Some(FieldValue::Unsigned(_)) => AuditValueKind::Unsigned64,
        Some(FieldValue::Float(value)) => {
            negative_zeros = usize::from(is_negative_zero(value));
            nonfinite = usize::from(!value.is_finite());
            AuditValueKind::Float32
        }
        Some(FieldValue::Floats(values)) => {
            for value in values.as_slice() {
                negative_zeros += usize::from(is_negative_zero(*value));
                nonfinite += usize::from(!value.is_finite());
            }
            AuditValueKind::Floats32 {
                component_count: values.as_slice().len(),
            }
        }
        Some(FieldValue::String(_)) => AuditValueKind::String,
        Some(FieldValue::Bytes(_)) => AuditValueKind::Bytes,
        Some(FieldValue::Presence(_)) => AuditValueKind::Presence,
        Some(FieldValue::ElementCount(_)) => AuditValueKind::ElementCount,
    };
    (kind, negative_zeros, nonfinite)
}

fn is_negative_zero(value: f32) -> bool {
    value == 0.0 && value.is_sign_negative()
}
