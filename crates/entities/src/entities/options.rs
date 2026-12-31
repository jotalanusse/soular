use std::collections::HashSet;

use soular_ids::EntityIndex;

#[cfg(doc)]
use crate::{ChangeView, Entities};

/// Checked before allocation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EntityLimits {
    pub max_field_paths: usize,
    pub max_vector_elements: usize,
    pub max_entries: usize,
    /// Counts every vector element across all entities.
    pub max_stored_values: usize,
    /// Later skips are counted but omitted from [`Entities::skipped`].
    pub max_skipped_entities: usize,
}

impl Default for EntityLimits {
    fn default() -> Self {
        Self {
            max_field_paths: 1 << 14,
            max_vector_elements: 1 << 14,
            max_entries: EntityIndex::COUNT,
            max_stored_values: 1 << 25,
            max_skipped_entities: 1 << 10,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct EntityOptions {
    /// Filtered classes retain index, serial and class; only their field data is skipped.
    pub classes: ClassFilter,
    pub mode: DecodeMode,
    pub previous_values: PreviousValues,
    pub limits: EntityLimits,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum ClassFilter {
    #[default]
    All,
    Only(HashSet<String>),
    NamesOrFields {
        names: HashSet<String>,
        fields: Vec<String>,
    },
}

impl ClassFilter {
    pub fn only<Name: Into<String>>(names: impl IntoIterator<Item = Name>) -> Self {
        Self::Only(names.into_iter().map(Into::into).collect())
    }

    /// Includes explicit names and classes with every requested readable field.
    pub fn names_or_fields<Name: Into<String>, Field: Into<String>>(
        names: impl IntoIterator<Item = Name>,
        fields: impl IntoIterator<Item = Field>,
    ) -> Self {
        Self::NamesOrFields {
            names: names.into_iter().map(Into::into).collect(),
            fields: fields.into_iter().map(Into::into).collect(),
        }
    }

    /// Reports a match by name alone.
    pub fn includes(&self, class_name: &str) -> bool {
        match self {
            Self::All => true,
            Self::Only(names) | Self::NamesOrFields { names, .. } => names.contains(class_name),
        }
    }

    pub(super) fn includes_class(&self, schema: &crate::Schema, name: &str) -> bool {
        self.includes(name)
            || matches!(self, Self::NamesOrFields { fields, .. }
                if !fields.is_empty() && fields.iter().all(|field| schema.field_key(name, field).is_ok()))
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum DecodeMode {
    #[default]
    Strict,
    /// Skips using the payload size, records the failure and continues decoding.
    Lenient,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PreviousValues {
    #[default]
    Dropped,
    /// Copies one value per change for [`ChangeView::previous_values`].
    Kept,
}
