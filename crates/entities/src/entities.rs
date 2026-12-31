mod change;
mod difference;
mod fields;
mod observer;
mod options;
mod packet;
mod view;

use std::sync::Arc;

use soular_bitstream::{BITS_PER_BYTE, BitReader};
use soular_ids::{ClassId, EntityHandle, EntityIndex, EntitySerial};

use crate::error::{EntityError, EntityLimitKind, EntityLocation, SchemaError};
use crate::field_path::FieldPath;
use crate::schema::Schema;
use crate::state::{Storage, ValueBlock};
use crate::value::OwnedFieldValue;

use change::EntityChange;
use observer::{Unobserved, observe_span};
use packet::{PayloadSizes, decode_packet_entities};

pub use change::{ChangeView, Changes, EntityChangeKind, SkippedEntity};
pub use difference::EntityDifference;
pub use observer::{
    EntityBitSpan, EntityBufferId, EntityCreateHeader, EntityObservation, EntityObserver,
    EntityPayloadId, EntitySkipReason, EntitySpanKind,
};
pub use options::{ClassFilter, DecodeMode, EntityLimits, EntityOptions, PreviousValues};
pub use packet::EntityEntryOperation;
pub use view::EntityView;

const SERIAL_NUMBER_BITS: usize = 17;

/// A failed message may partly change state. Later `apply` calls fail until `clear`;
/// entities skipped in lenient mode do not poison the state.
#[derive(Debug, Clone)]
pub struct Entities {
    schema: Arc<Schema>,
    options: EntityOptions,
    is_class_decoded: Vec<bool>,
    entities_by_index: Vec<Option<Entity>>,
    class_members: Vec<Vec<EntityIndex>>,
    baselines: Vec<Baseline>,
    changes: Vec<EntityChange>,
    paths: Vec<FieldPath>,
    previous_values: Vec<Option<OwnedFieldValue>>,
    skipped: Vec<SkippedEntity>,
    skipped_count: usize,
    baseline_paths: Vec<FieldPath>,
    storage: Storage,
    has_failed: bool,
}

impl Entities {
    /// Strict mode rejects schemas with undecodable classes.
    pub fn new(schema: Arc<Schema>, options: EntityOptions) -> Result<Self, EntityError> {
        let is_class_decoded = schema
            .classes()
            .iter()
            .map(|class| options.classes.includes_class(&schema, &class.name))
            .collect::<Vec<_>>();
        if options.mode == DecodeMode::Strict
            && let Some((class, undecodable_field)) = schema
                .undecodable_classes()
                .find(|(class, _)| is_class_decoded[class.class_id.as_usize()])
        {
            return Err(EntityError::Schema(SchemaError::UndecodableClass {
                class_name: class.name.clone(),
                source: Box::new(undecodable_field.clone()),
            }));
        }
        let storage = Storage::new(
            options.limits.max_vector_elements,
            options.limits.max_stored_values,
        );
        Ok(Self {
            storage,
            baselines: vec![Baseline::default(); schema.classes().len()],
            class_members: vec![Vec::new(); schema.classes().len()],
            schema,
            options,
            is_class_decoded,
            entities_by_index: vec![None; EntityIndex::COUNT],
            changes: Vec::new(),
            paths: Vec::new(),
            previous_values: Vec::new(),
            skipped: Vec::new(),
            skipped_count: 0,
            baseline_paths: Vec::new(),
            has_failed: false,
        })
    }

    /// Number of classes in this schema selected for field decoding.
    pub fn selected_class_count(&self) -> usize {
        self.is_class_decoded
            .iter()
            .filter(|&&selected| selected)
            .count()
    }

    pub fn schema(&self) -> &Arc<Schema> {
        &self.schema
    }

    /// Includes dormant entities.
    pub fn get(&self, entity_index: EntityIndex) -> Option<EntityView<'_>> {
        let entity = self
            .entities_by_index
            .get(entity_index.as_usize())?
            .as_ref()?;
        Some(EntityView {
            entity_index,
            entity,
            class: self.schema.class(entity.class_id)?,
            schema: &self.schema,
        })
    }

    /// `None` for an invalid handle or a serial mismatch.
    pub fn entity_by_handle(&self, handle: EntityHandle) -> Option<EntityView<'_>> {
        let view = self.get(handle.entity_index()?)?;
        handle
            .refers_to(view.entity_index, view.entity.serial_number)
            .then_some(view)
    }

    /// Includes dormant entities and scans every index; `entities_by_class` uses a per-class index.
    pub fn iter(&self) -> impl Iterator<Item = EntityView<'_>> {
        self.entities_by_index
            .iter()
            .enumerate()
            .filter_map(|(position, entry)| {
                let entity = entry.as_ref()?;
                Some(EntityView {
                    entity_index: EntityIndex::from_position(position)?,
                    entity,
                    class: self.schema.class(entity.class_id)?,
                    schema: &self.schema,
                })
            })
    }

    /// Includes dormant entities, in entity-index order.
    pub fn entities_by_class(&self, class_id: ClassId) -> impl Iterator<Item = EntityView<'_>> {
        self.class_members
            .get(class_id.as_usize())
            .map_or_default(Vec::as_slice)
            .iter()
            .filter_map(|entity_index| self.get(*entity_index))
    }

    /// In message order; retained until the next entity message.
    pub fn changes(&self) -> Changes<'_> {
        Changes::new(
            &self.changes,
            &self.paths,
            (self.options.previous_values == PreviousValues::Kept)
                .then_some(self.previous_values.as_slice()),
        )
    }

    /// Capped by [`EntityLimits::max_skipped_entities`].
    pub fn skipped(&self) -> &[SkippedEntity] {
        &self.skipped
    }

    /// Includes skips beyond the retained-record limit.
    pub fn skipped_count(&self) -> usize {
        self.skipped_count
    }

    /// `None` removes the baseline; creating that class then fails with `MissingBaseline`.
    pub fn set_instance_baseline(&mut self, class_id: ClassId, encoded: Option<Arc<[u8]>>) {
        if let Some(baseline) = self.baselines.get_mut(class_id.as_usize()) {
            *baseline = Baseline {
                encoded,
                decoded: None,
            };
        }
    }

    pub fn apply(&mut self, body: &[u8]) -> Result<(), EntityError> {
        self.apply_with_observer(body, &mut Unobserved)
    }

    /// Reports source-relative bit spans and borrowed values to the supplied observer.
    pub fn apply_with_observer<Observer: EntityObserver>(
        &mut self,
        body: &[u8],
        observer: &mut Observer,
    ) -> Result<(), EntityError> {
        if Observer::IS_ENABLED {
            observer.observe(EntityObservation::Begin);
        }
        self.changes.clear();
        self.paths.clear();
        self.previous_values.clear();
        let result = if self.has_failed {
            Err(EntityError::AfterError)
        } else {
            self.apply_entries(body, observer)
        };
        self.has_failed = result.is_err();
        if Observer::IS_ENABLED {
            observer.observe(EntityObservation::End {
                result: result.as_ref().copied(),
            });
        }
        result
    }

    /// Keeps schema and baselines; clears any earlier failure.
    pub fn clear(&mut self) {
        self.has_failed = false;
        self.entities_by_index
            .iter_mut()
            .for_each(|entry| *entry = None);
        self.class_members.iter_mut().for_each(Vec::clear);
        self.storage.stored_value_count = 0;
        self.changes.clear();
        self.paths.clear();
        self.previous_values.clear();
    }

    fn apply_entries<Observer: EntityObserver>(
        &mut self,
        body: &[u8],
        observer: &mut Observer,
    ) -> Result<(), EntityError> {
        let message = decode_packet_entities(body)?;
        if let Some(feature) = message.unsupported {
            return Err(EntityError::UnsupportedFeature { feature });
        }
        if message.updated_entry_count > self.options.limits.max_entries {
            return Err(EntityError::LimitExceeded {
                kind: EntityLimitKind::Entries,
                value: message.updated_entry_count,
                limit: self.options.limits.max_entries,
            });
        }
        let entity_data = &body[message.entity_data.clone()];
        let size_data = &body[message.payload_sizes.clone()];
        if Observer::IS_ENABLED {
            observer.observe(EntityObservation::Buffer {
                buffer: EntityBufferId::EntityData,
                bytes: entity_data,
                body_range: Some(message.entity_data),
            });
            observer.observe(EntityObservation::Buffer {
                buffer: EntityBufferId::PayloadSizes,
                bytes: size_data,
                body_range: Some(message.payload_sizes),
            });
        }
        let mut reader = BitReader::new(entity_data);
        let mut payload_sizes = PayloadSizes::new(BitReader::new(size_data));
        let mut is_mentioned = (!message.is_delta).then(|| vec![false; EntityIndex::COUNT]);
        let mut raw_entity_index: i64 = -1;
        for _ in 0..message.updated_entry_count {
            let header_start_bits = reader.position_bits();
            let entity_index = read_entity_index(&mut raw_entity_index, &mut reader)?;
            if let Some(is_mentioned) = &mut is_mentioned {
                is_mentioned[entity_index.as_usize()] = true;
            }
            let operation = EntityEntryOperation::read(&mut reader)?;
            match operation {
                EntityEntryOperation::Create => {
                    self.create(
                        entity_index,
                        header_start_bits,
                        &mut reader,
                        &mut payload_sizes,
                        observer,
                    )?;
                }
                EntityEntryOperation::Update => {
                    self.update(
                        entity_index,
                        header_start_bits,
                        &mut reader,
                        &mut payload_sizes,
                        observer,
                    )?;
                }
                EntityEntryOperation::Leave | EntityEntryOperation::Delete => {
                    observe_span(
                        observer,
                        EntityBufferId::EntityData,
                        header_start_bits..reader.position_bits(),
                        EntitySpanKind::EntryHeader {
                            entity_index,
                            operation,
                            create: None,
                        },
                    );
                    if operation == EntityEntryOperation::Leave {
                        self.leave(entity_index)?;
                    } else {
                        self.delete(entity_index)?;
                    }
                }
            }
        }
        let unread_size_bits = reader.remaining_bits();
        if unread_size_bits >= BITS_PER_BYTE {
            return Err(EntityError::TrailingEntityData { unread_size_bits });
        }
        payload_sizes.finish()?;
        observe_span(
            observer,
            EntityBufferId::EntityData,
            reader.position_bits()..reader.position_bits() + unread_size_bits,
            EntitySpanKind::Alignment,
        );
        if let Some(is_mentioned) = is_mentioned {
            for (position, was_mentioned) in is_mentioned.into_iter().enumerate() {
                if !was_mentioned
                    && self.entities_by_index[position].is_some()
                    && let Some(entity_index) = EntityIndex::from_position(position)
                {
                    self.delete(entity_index)?;
                }
            }
        }
        Ok(())
    }

    fn create<Observer: EntityObserver>(
        &mut self,
        entity_index: EntityIndex,
        header_start_bits: usize,
        reader: &mut BitReader<'_>,
        payload_sizes: &mut PayloadSizes<'_>,
        observer: &mut Observer,
    ) -> Result<(), EntityError> {
        let header_error = |source| EntityError::InvalidEntryHeader { source };
        let class_id_bits = self.schema.class_id_bits();
        let class_id = ClassId(reader.read_bits_u32(class_id_bits).map_err(header_error)?);
        let serial_number = EntitySerial(
            reader
                .read_bits_u32(SERIAL_NUMBER_BITS)
                .map_err(header_error)?,
        );
        let reserved_varint = reader.read_uvarint32().map_err(header_error)?;
        if self.schema.class(class_id).is_none() {
            return Err(EntityError::UnknownClassId { class_id });
        }
        let site = EntitySite {
            entity_index,
            class_id,
        };
        observe_span(
            observer,
            EntityBufferId::EntityData,
            header_start_bits..reader.position_bits(),
            EntitySpanKind::EntryHeader {
                entity_index,
                operation: EntityEntryOperation::Create,
                create: Some(EntityCreateHeader {
                    class_id,
                    serial_number,
                    reserved_varint,
                }),
            },
        );
        let payload_size_bits = payload_sizes.next_size_bits(entity_index, observer)?;
        let is_same_entity = self.entities_by_index[entity_index.as_usize()]
            .as_ref()
            .is_some_and(|entity| {
                entity.serial_number == serial_number && entity.class_id == class_id
            });
        let kind = if is_same_entity {
            EntityChangeKind::Entered
        } else {
            if self.entities_by_index[entity_index.as_usize()].is_some() {
                self.delete(entity_index)?;
            }
            EntityChangeKind::Created
        };
        if let Some(previous_state) = self.entities_by_index[entity_index.as_usize()]
            .as_mut()
            .and_then(|entity| entity.state.take())
        {
            self.storage.release(previous_state.value_count());
        }
        let state = if self.is_class_decoded[class_id.as_usize()] {
            match self.baseline_state(site, observer) {
                Ok(baseline) => Some(baseline),
                Err(error) if self.options.mode == DecodeMode::Lenient => {
                    self.record_skipped(site.location(&self.schema), error);
                    None
                }
                Err(error) => return Err(error),
            }
        } else {
            None
        };
        if kind == EntityChangeKind::Created {
            insert_sorted(&mut self.class_members[class_id.as_usize()], entity_index);
        }
        self.entities_by_index[entity_index.as_usize()] = Some(Entity {
            serial_number,
            class_id,
            is_visible: true,
            state,
        });
        let paths_start = self.paths.len();
        self.read_fields(site, reader, payload_size_bits, observer)?;
        self.record_change(entity_index, kind, paths_start);
        Ok(())
    }

    fn update<Observer: EntityObserver>(
        &mut self,
        entity_index: EntityIndex,
        header_start_bits: usize,
        reader: &mut BitReader<'_>,
        payload_sizes: &mut PayloadSizes<'_>,
        observer: &mut Observer,
    ) -> Result<(), EntityError> {
        let Some(entity) = self.entities_by_index[entity_index.as_usize()].as_mut() else {
            return Err(EntityError::UnknownEntity { entity_index });
        };
        let kind = if entity.is_visible {
            EntityChangeKind::Updated
        } else {
            entity.is_visible = true;
            EntityChangeKind::Entered
        };
        let site = EntitySite {
            entity_index,
            class_id: entity.class_id,
        };
        observe_span(
            observer,
            EntityBufferId::EntityData,
            header_start_bits..reader.position_bits(),
            EntitySpanKind::EntryHeader {
                entity_index,
                operation: EntityEntryOperation::Update,
                create: None,
            },
        );
        let payload_size_bits = payload_sizes.next_size_bits(entity_index, observer)?;
        let paths_start = self.paths.len();
        self.read_fields(site, reader, payload_size_bits, observer)?;
        self.record_change(entity_index, kind, paths_start);
        Ok(())
    }

    fn leave(&mut self, entity_index: EntityIndex) -> Result<(), EntityError> {
        let Some(entity) = self.entities_by_index[entity_index.as_usize()].as_mut() else {
            return Err(EntityError::UnknownEntity { entity_index });
        };
        entity.is_visible = false;
        self.record_change(entity_index, EntityChangeKind::Left, self.paths.len());
        Ok(())
    }

    fn delete(&mut self, entity_index: EntityIndex) -> Result<(), EntityError> {
        let Some(entity) = &self.entities_by_index[entity_index.as_usize()] else {
            return Err(EntityError::UnknownEntity { entity_index });
        };
        if let Some(state) = &entity.state {
            self.storage.release(state.value_count());
        }
        let class_members = &mut self.class_members[entity.class_id.as_usize()];
        if let Ok(position) = class_members.binary_search(&entity_index) {
            class_members.remove(position);
        }
        self.record_change(entity_index, EntityChangeKind::Deleted, self.paths.len());
        self.entities_by_index[entity_index.as_usize()] = None;
        Ok(())
    }

    fn record_change(
        &mut self,
        entity_index: EntityIndex,
        kind: EntityChangeKind,
        paths_start: usize,
    ) {
        let Some(entity) = &self.entities_by_index[entity_index.as_usize()] else {
            return;
        };
        self.changes.push(EntityChange {
            entity_index,
            serial_number: entity.serial_number,
            class_id: entity.class_id,
            kind,
            paths: paths_start..self.paths.len(),
        });
    }

    fn release_and_record_skipped(&mut self, location: EntityLocation, error: EntityError) {
        if let Some(state) = self.entities_by_index[location.entity_index.as_usize()]
            .as_mut()
            .and_then(|entity| entity.state.take())
        {
            self.storage.release(state.value_count());
        }
        self.record_skipped(location, error);
    }

    fn record_skipped(&mut self, location: EntityLocation, error: EntityError) {
        self.skipped_count += 1;
        if self.skipped.len() < self.options.limits.max_skipped_entities {
            self.skipped.push(SkippedEntity { location, error });
        }
    }
}

#[derive(Debug, Clone)]
struct Entity {
    serial_number: EntitySerial,
    class_id: ClassId,
    is_visible: bool,
    state: Option<ValueBlock>,
}

#[derive(Debug, Clone, Default)]
struct Baseline {
    encoded: Option<Arc<[u8]>>,
    decoded: Option<DecodedBaseline>,
}

#[derive(Debug, Clone)]
struct DecodedBaseline {
    state: ValueBlock,
    stored_value_count: usize,
}

#[derive(Debug, Clone, Copy)]
struct EntitySite {
    entity_index: EntityIndex,
    class_id: ClassId,
}

impl EntitySite {
    fn payload(self, buffer: EntityBufferId) -> EntityPayloadId {
        EntityPayloadId {
            buffer,
            entity_index: self.entity_index,
            class_id: self.class_id,
        }
    }

    fn location(self, schema: &Schema) -> EntityLocation {
        EntityLocation {
            entity_index: self.entity_index,
            class_id: self.class_id,
            class_name: schema.class(self.class_id).map(|class| class.name.clone()),
        }
    }
}

fn insert_sorted(class_members: &mut Vec<EntityIndex>, entity_index: EntityIndex) {
    if let Err(position) = class_members.binary_search(&entity_index) {
        class_members.insert(position, entity_index);
    }
}

fn read_entity_index(
    raw_entity_index: &mut i64,
    reader: &mut BitReader<'_>,
) -> Result<EntityIndex, EntityError> {
    *raw_entity_index += i64::from(
        reader
            .read_ubitvar()
            .map_err(|source| EntityError::InvalidEntryHeader { source })?,
    ) + 1;
    match u32::try_from(*raw_entity_index)
        .ok()
        .and_then(EntityIndex::new)
    {
        Some(entity_index) => Ok(entity_index),
        None => Err(EntityError::EntityIndexPastEnd {
            raw_entity_index: *raw_entity_index,
        }),
    }
}

#[cfg(test)]
mod tests {
    use soular_test_support::TestResult;

    use super::*;
    use crate::schema::{SendTables, ServerSettings};

    #[test]
    fn an_entity_of_an_unknown_class_is_located_by_its_class_id() -> TestResult {
        let schema = Schema::build(SendTables::default(), Vec::new(), ServerSettings::default())?;
        let site = EntitySite {
            entity_index: EntityIndex::new(5).ok_or("no entity index 5")?,
            class_id: ClassId(9),
        };
        let location = site.location(&schema);
        assert_eq!(location.class_name, None);
        assert_eq!(location.to_string(), "entity 5 (class id 9)");
        Ok(())
    }
}
