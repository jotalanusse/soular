use soular_bitstream::{BITS_PER_BYTE, BitReader};

use crate::error::{EntityError, EntityLimitKind, FieldWriteProblem};
use crate::field_path::{FieldPath, read_field_paths};
use crate::layout::Layout;
use crate::schema::Schema;
use crate::state::{Storage, ValueBlock, read_value, read_written_value, write_value};
use crate::value::{FieldValue, OwnedFieldValue};

use super::observer::{finish_payload, observe_span};
use super::{
    DecodeMode, DecodedBaseline, Entities, EntityBitSpan, EntityBufferId, EntityLimits,
    EntityObservation, EntityObserver, EntitySite, EntitySkipReason, EntitySpanKind,
    PreviousValues,
};

impl Entities {
    pub(super) fn baseline_state<Observer: EntityObserver>(
        &mut self,
        site: EntitySite,
        observer: &mut Observer,
    ) -> Result<ValueBlock, EntityError> {
        let class_position = site.class_id.as_usize();
        if Observer::IS_ENABLED
            && let Some(encoded) = self.baselines[class_position].encoded.as_deref()
        {
            observer.observe(EntityObservation::Buffer {
                buffer: EntityBufferId::Baseline(site.class_id),
                bytes: encoded,
                body_range: None,
            });
            observer.observe(EntityObservation::BaselineReference {
                entity_index: site.entity_index,
                class_id: site.class_id,
                encoded,
                was_cached: self.baselines[class_position].decoded.is_some(),
            });
        }
        let baseline = if let Some(baseline) = &self.baselines[class_position].decoded {
            baseline
        } else {
            let decoded = self.read_baseline(site, observer)?;
            self.baselines[class_position].decoded.insert(decoded)
        };
        self.storage.grow(baseline.stored_value_count)?;
        Ok(baseline.state.clone())
    }

    fn read_baseline<Observer: EntityObserver>(
        &mut self,
        site: EntitySite,
        observer: &mut Observer,
    ) -> Result<DecodedBaseline, EntityError> {
        let Self {
            schema,
            baselines,
            baseline_paths,
            options,
            ..
        } = self;
        let layout = class_layout(schema, site)?;
        let mut state = ValueBlock::with_storage_counts(layout.storage_counts);
        let encoded = baselines[site.class_id.as_usize()]
            .encoded
            .as_deref()
            .ok_or_else(|| EntityError::MissingBaseline {
                location: site.location(schema),
            })?;
        let mut reader = BitReader::new(encoded);
        baseline_paths.clear();
        let field_decoder = FieldDecoder {
            schema,
            layout,
            site,
            limits: options.limits,
            buffer: EntityBufferId::Baseline(site.class_id),
        };
        let payload = site.payload(field_decoder.buffer);
        if Observer::IS_ENABLED {
            observer.observe(EntityObservation::BeginPayload { payload });
        }
        let mut storage = Storage::new(
            options.limits.max_vector_elements,
            options.limits.max_stored_values,
        );
        storage.stored_value_count = state.value_count();
        let result = field_decoder.read_field_values(
            &mut state,
            &mut reader,
            FieldChanges {
                paths: baseline_paths,
                previous_values: None,
            },
            &mut storage,
            observer,
        );
        baseline_paths.clear();
        let result = result.and_then(|()| {
            if reader.remaining_bits() >= BITS_PER_BYTE {
                return Err(EntityError::BaselineSizeMismatch {
                    location: site.location(schema),
                    unread_size_bits: reader.remaining_bits(),
                });
            }
            observe_span(
                observer,
                field_decoder.buffer,
                reader.position_bits()..reader.position_bits() + reader.remaining_bits(),
                EntitySpanKind::Alignment,
            );
            Ok(())
        });
        finish_payload(observer, payload, &result);
        result?;
        Ok(DecodedBaseline {
            stored_value_count: storage.stored_value_count,
            state,
        })
    }

    #[expect(
        clippy::inline_always,
        reason = "reuses the caller's retained-state lookup; measured on 2026-11-29: plain `inline` costs 5.9% more instructions in the entity_headers_no_classes stage and 1.1% in entity_headers_players"
    )]
    #[inline(always)]
    pub(super) fn read_fields<Observer: EntityObserver>(
        &mut self,
        site: EntitySite,
        reader: &mut BitReader<'_>,
        payload_size_bits: usize,
        observer: &mut Observer,
    ) -> Result<(), EntityError> {
        let schema: &Schema = &self.schema;
        let Some(state) = self.entities_by_index[site.entity_index.as_usize()]
            .as_mut()
            .and_then(|entity| entity.state.as_mut())
        else {
            let reason = if Observer::IS_ENABLED && self.is_class_decoded[site.class_id.as_usize()]
            {
                EntitySkipReason::UnavailableState
            } else {
                EntitySkipReason::ClassFiltered
            };
            return skip_payload(schema, site, reader, payload_size_bits, reason, observer);
        };
        let Some(Ok(layout)) = schema.class_layout(site.class_id) else {
            return skip_payload(
                schema,
                site,
                reader,
                payload_size_bits,
                EntitySkipReason::UndecodableClass,
                observer,
            );
        };
        let start_position_bits = reader.position_bits();
        let paths_start = self.paths.len();
        let previous_values = (self.options.previous_values == PreviousValues::Kept)
            .then_some(&mut self.previous_values);
        let field_decoder = FieldDecoder {
            schema,
            layout,
            site,
            limits: self.options.limits,
            buffer: EntityBufferId::EntityData,
        };
        let payload = site.payload(field_decoder.buffer);
        if Observer::IS_ENABLED {
            observer.observe(EntityObservation::BeginPayload { payload });
        }
        let result = field_decoder
            .read_field_values(
                state,
                reader,
                FieldChanges {
                    paths: &mut self.paths,
                    previous_values,
                },
                &mut self.storage,
                observer,
            )
            .and_then(|()| {
                let read_size_bits = reader.position_bits() - start_position_bits;
                if read_size_bits == payload_size_bits {
                    Ok(())
                } else {
                    Err(EntityError::PayloadSizeMismatch {
                        location: site.location(schema),
                        expected_size_bits: payload_size_bits,
                        read_size_bits,
                    })
                }
            });
        finish_payload(observer, payload, &result);
        let Err(error) = result else {
            return Ok(());
        };
        if self.options.mode == DecodeMode::Strict {
            return Err(error);
        }
        let location = site.location(schema);
        reader
            .set_position_bits(start_position_bits)
            .map_err(|_| EntityError::PayloadPastEnd {
                location: location.clone(),
                payload_size_bits,
            })?;
        self.paths.truncate(paths_start);
        self.previous_values.truncate(paths_start);
        skip_payload(
            &self.schema,
            site,
            reader,
            payload_size_bits,
            EntitySkipReason::InvalidPayload,
            observer,
        )?;
        self.release_and_record_skipped(location, error);
        Ok(())
    }
}

struct FieldChanges<'changes> {
    paths: &'changes mut Vec<FieldPath>,
    previous_values: Option<&'changes mut Vec<Option<OwnedFieldValue>>>,
}

struct FieldDecoder<'schema> {
    schema: &'schema Schema,
    layout: &'schema Layout,
    site: EntitySite,
    limits: EntityLimits,
    buffer: EntityBufferId,
}

impl FieldDecoder<'_> {
    fn read_field_values<Observer: EntityObserver>(
        &self,
        state: &mut ValueBlock,
        reader: &mut BitReader<'_>,
        changes: FieldChanges<'_>,
        storage: &mut Storage,
        observer: &mut Observer,
    ) -> Result<(), EntityError> {
        let FieldChanges {
            paths,
            mut previous_values,
        } = changes;
        let field_paths_start_bits = reader.position_bits();
        let paths_start = paths.len();
        read_field_paths(self.limits.max_field_paths, reader, paths).map_err(|source| {
            EntityError::FieldPaths {
                location: self.site.location(self.schema),
                source,
            }
        })?;
        let payload = self.site.payload(self.buffer);
        observe_span(
            observer,
            self.buffer,
            field_paths_start_bits..reader.position_bits(),
            EntitySpanKind::FieldPaths { payload },
        );
        for path in &paths[paths_start..] {
            let value_start_bits = reader.position_bits();
            if let Some(previous_values) = previous_values.as_deref_mut() {
                previous_values.push(
                    read_value(self.schema, self.layout, state, path, None)
                        .map(FieldValue::to_owned_value),
                );
            }
            write_value(self.schema, self.layout, state, path, reader, storage).map_err(
                |source| {
                    if let FieldWriteProblem::LimitExceeded {
                        kind: kind @ EntityLimitKind::StoredValues,
                        value,
                        limit,
                    } = source
                    {
                        EntityError::LimitExceeded { kind, value, limit }
                    } else {
                        EntityError::Field {
                            location: self.site.location(self.schema),
                            path: *path,
                            source,
                        }
                    }
                },
            )?;
            if Observer::IS_ENABLED {
                let value = read_written_value::<false>(self.schema, self.layout, state, path);
                let presence_selector = if matches!(value, Some(FieldValue::Presence(_))) {
                    read_written_value::<true>(self.schema, self.layout, state, path)
                        .and_then(|value| value.as_unsigned())
                } else {
                    None
                };
                observer.observe(EntityObservation::FieldValue {
                    payload,
                    path: *path,
                    span: EntityBitSpan {
                        buffer: self.buffer,
                        start_bits: value_start_bits,
                        end_bits: reader.position_bits(),
                    },
                    value,
                    presence_selector,
                });
            }
        }
        Ok(())
    }
}

fn class_layout(schema: &Schema, site: EntitySite) -> Result<&Layout, EntityError> {
    match schema.class_layout(site.class_id) {
        Some(Ok(layout)) => Ok(layout),
        Some(Err(undecodable_field)) => Err(EntityError::UndecodableClass {
            location: site.location(schema),
            source: Box::new(undecodable_field.clone()),
        }),
        None => Err(EntityError::MissingSerializer {
            location: site.location(schema),
        }),
    }
}

fn skip_payload<Observer: EntityObserver>(
    schema: &Schema,
    site: EntitySite,
    reader: &mut BitReader<'_>,
    payload_size_bits: usize,
    reason: EntitySkipReason,
    observer: &mut Observer,
) -> Result<(), EntityError> {
    let start_bits = reader.position_bits();
    reader
        .skip_bits(payload_size_bits)
        .map_err(|_| EntityError::PayloadPastEnd {
            location: site.location(schema),
            payload_size_bits,
        })?;
    observe_span(
        observer,
        EntityBufferId::EntityData,
        start_bits..reader.position_bits(),
        EntitySpanKind::Skipped {
            entity_index: site.entity_index,
            class_id: site.class_id,
            reason,
        },
    );
    Ok(())
}
