use soular_ids::{ClassId, EntityIndex, EntitySerial};

use super::Entity;
use crate::field_path::FieldPath;
use crate::schema::{Class, FieldKey, LayoutFingerprint, LayoutFingerprintId, Schema};
use crate::state::read_value;
use crate::storage::ValueCursor;
use crate::value::FieldValue;
use crate::walk::walk_values;

#[derive(Debug, Clone, Copy)]
pub struct EntityView<'entities> {
    pub(super) entity_index: EntityIndex,
    pub(super) entity: &'entities Entity,
    pub(super) class: &'entities Class,
    pub(super) schema: &'entities Schema,
}

impl<'entities> EntityView<'entities> {
    pub fn entity_index(&self) -> EntityIndex {
        self.entity_index
    }

    pub fn serial_number(&self) -> EntitySerial {
        self.entity.serial_number
    }

    pub fn class_id(&self) -> ClassId {
        self.class.class_id
    }

    pub fn class(&self) -> &'entities Class {
        self.class
    }

    pub fn class_name(&self) -> &'entities str {
        &self.class.name
    }

    #[inline]
    pub fn layout_fingerprint(&self) -> LayoutFingerprint {
        self.schema.layout_fingerprint()
    }

    #[inline]
    pub fn layout_fingerprint_id(&self) -> LayoutFingerprintId {
        self.schema.layout_fingerprint_id()
    }

    /// False while dormant, until the entity enters visibility again.
    pub fn is_visible(&self) -> bool {
        self.entity.is_visible
    }

    /// `None` when the entity's fields are not decoded.
    #[inline]
    pub fn cursor(&self) -> Option<ValueCursor<'entities>> {
        self.entity.state.as_ref().map(ValueCursor::new)
    }

    /// False for filtered or skipped classes.
    pub fn is_decoded(&self) -> bool {
        self.entity.state.is_some()
    }

    /// `None` for a different class, undecoded entity, absent struct or out-of-range vector element.
    pub fn value(&self, key: &FieldKey) -> Option<FieldValue<'entities>> {
        if key.class_id != self.entity.class_id {
            return None;
        }
        let state = self.entity.state.as_ref()?;
        let Some(Ok(layout)) = self.schema.class_layout(self.entity.class_id) else {
            return None;
        };
        read_value(self.schema, layout, state, &key.path, Some(key))
    }

    /// `None` for an undecoded class or a path without a stored value.
    pub fn value_at(&self, path: &FieldPath) -> Option<FieldValue<'entities>> {
        let state = self.entity.state.as_ref()?;
        let Some(Ok(layout)) = self.schema.class_layout(self.entity.class_id) else {
            return None;
        };
        read_value(self.schema, layout, state, path, None)
    }

    /// Allocates; fields are returned outermost first. Use `value` for individual reads.
    pub fn values(&self) -> Vec<(FieldPath, FieldValue<'entities>)> {
        let Some(state) = self.entity.state.as_ref() else {
            return Vec::new();
        };
        let Some(Ok(layout)) = self.schema.class_layout(self.entity.class_id) else {
            return Vec::new();
        };
        let mut values = Vec::new();
        walk_values(self.schema, layout, state, &mut values);
        values
    }
}
