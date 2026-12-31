use std::ops::Range;
use std::slice;

use soular_ids::{ClassId, EntityIndex, EntitySerial};

use crate::field_path::FieldPath;
use crate::value::OwnedFieldValue;
use crate::{EntityError, EntityLocation};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EntityChangeKind {
    Created,
    /// Only the fields in `paths` changed; every other field keeps its value.
    Updated,
    /// The entity is visible again with the same serial number and class, and any field may
    /// have changed. A create restarts its state from the class baseline, whether it was
    /// dormant or visible; an update of a dormant entity keeps its state.
    Entered,
    /// Retains state while dormant.
    Left,
    Deleted,
}

impl EntityChangeKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Created => "created",
            Self::Updated => "updated",
            Self::Entered => "entered",
            Self::Left => "left",
            Self::Deleted => "deleted",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChangeView<'entities> {
    change: &'entities EntityChange,
    paths: &'entities [FieldPath],
    previous_values: Option<&'entities [Option<OwnedFieldValue>]>,
}

impl<'entities> ChangeView<'entities> {
    pub fn entity_index(&self) -> EntityIndex {
        self.change.entity_index
    }

    pub fn serial_number(&self) -> EntitySerial {
        self.change.serial_number
    }

    pub fn class_id(&self) -> ClassId {
        self.change.class_id
    }

    pub fn kind(&self) -> EntityChangeKind {
        self.change.kind
    }

    /// In wire order.
    pub fn paths(&self) -> &'entities [FieldPath] {
        self.paths
    }

    /// Aligned with `paths`: a missing field has `None`. After a create they are the class
    /// baseline's values, after an update the values the entity held. The whole list is
    /// `None` unless previous values are kept.
    pub fn previous_values(&self) -> Option<&'entities [Option<OwnedFieldValue>]> {
        self.previous_values
    }
}

#[derive(Debug, Clone, Default)]
pub struct Changes<'entities> {
    remaining: slice::Iter<'entities, EntityChange>,
    paths: &'entities [FieldPath],
    previous_values: Option<&'entities [Option<OwnedFieldValue>]>,
}

impl<'entities> Changes<'entities> {
    pub(super) fn new(
        changes: &'entities [EntityChange],
        paths: &'entities [FieldPath],
        previous_values: Option<&'entities [Option<OwnedFieldValue>]>,
    ) -> Self {
        Self {
            remaining: changes.iter(),
            paths,
            previous_values,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.remaining.len() == 0
    }
}

impl<'entities> Iterator for Changes<'entities> {
    type Item = ChangeView<'entities>;

    fn next(&mut self) -> Option<Self::Item> {
        let change = self.remaining.next()?;
        Some(ChangeView {
            change,
            paths: self.paths.get(change.paths.clone()).unwrap_or_default(),
            previous_values: self
                .previous_values
                .map(|values| values.get(change.paths.clone()).unwrap_or_default()),
        })
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.remaining.size_hint()
    }
}

impl ExactSizeIterator for Changes<'_> {}

#[derive(Debug, Clone, PartialEq)]
pub struct SkippedEntity {
    pub location: EntityLocation,
    pub error: EntityError,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct EntityChange {
    pub(super) entity_index: EntityIndex,
    pub(super) serial_number: EntitySerial,
    pub(super) class_id: ClassId,
    pub(super) kind: EntityChangeKind,
    pub(super) paths: Range<usize>,
}
