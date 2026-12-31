use std::fmt;

use soular_ids::ClassId;

use crate::decoder::FieldEncoding;
use crate::field_path::FieldPath;
use crate::field_type::FieldType;
use crate::value::ValueKind;

const DEFAULT_MAX_COORDINATE_UNITS: f32 = 16384.0;
const CELL_WIDTH_UNITS: f32 = 512.0;
pub(crate) const MAX_VARIANT_REQUIREMENTS: usize = 4;
pub(crate) const MAX_POLYMORPHIC_TYPES: usize = 62;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldKind {
    Value,
    /// The next path component is the element index.
    FixedArray {
        element_count: usize,
    },
    /// A path ending here sets presence; the next component selects a struct field.
    Pointer {
        serializer_id: SerializerId,
    },
    /// A path ending here sets length; the next component selects an element.
    Vector,
    /// The next path components select an element, then a struct field.
    StructVector {
        serializer_id: SerializerId,
    },
}

impl FieldKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Value => "value",
            Self::FixedArray { .. } => "fixed_array",
            Self::Pointer { .. } => "pointer",
            Self::Vector => "vector",
            Self::StructVector { .. } => "struct_vector",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SerializerId(pub(crate) usize);

impl SerializerId {
    pub fn from_position(position: usize) -> Self {
        Self(position)
    }

    pub fn as_usize(self) -> usize {
        self.0
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Field {
    pub name: String,
    /// The embedded struct this field was flattened out of; `None` when it was not flattened.
    pub send_node: Option<String>,
    pub field_type: String,
    pub encoder: Option<String>,
    pub kind: FieldKind,
    pub(super) full_name: String,
    pub(super) parsed_field_type: FieldType,
    pub(super) encoding: FieldEncoding,
    pub(super) polymorphic_serializer_ids: Vec<SerializerId>,
}

impl Field {
    pub fn full_name(&self) -> &str {
        &self.full_name
    }

    /// Unwraps the extra network-variable vector declaration used by some send tables;
    /// the declared value can still be a vector.
    pub fn declared_type(&self) -> &str {
        &self.parsed_field_type.text
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Serializer {
    pub name: String,
    pub version: i32,
    /// In field-path order.
    pub fields: Vec<Field>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Class {
    pub class_id: ClassId,
    pub name: String,
    pub(super) serializer_id: Option<SerializerId>,
}

impl Class {
    /// The newest serializer with the class's name, or `None` when the send tables have none.
    pub fn serializer_id(&self) -> Option<SerializerId> {
        self.serializer_id
    }
}

impl fmt::Display for Class {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{} ({})", self.name, self.class_id)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FieldKey {
    pub(crate) class_id: ClassId,
    pub(crate) path: FieldPath,
    pub(crate) kind: FieldKeyKind,
    pub(crate) variants: [VariantRequirement; MAX_VARIANT_REQUIREMENTS],
    pub(crate) variant_count: u8,
}

impl FieldKey {
    pub fn path(&self) -> FieldPath {
        self.path
    }

    pub fn class_id(&self) -> ClassId {
        self.class_id
    }

    pub(crate) fn variants(&self) -> &[VariantRequirement] {
        &self.variants[..usize::from(self.variant_count)]
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct QuantizedFloatAlias {
    pub name: String,
    pub width_bits: Option<i32>,
    pub low: Option<f32>,
    pub high: Option<f32>,
    pub encode_flags: Option<i32>,
}

/// Defaults match omitted server settings: no class count, engine-default world size and no
/// aliases.
#[derive(Debug, Clone, PartialEq)]
pub struct ServerSettings {
    /// The number of classes the server declares, which sets the encoded class-id width;
    /// `None` when the server info gives none or a negative one.
    pub class_count: Option<usize>,
    /// Half the world width, used to convert cell coordinates.
    pub max_coordinate_units: f32,
    pub aliases: Vec<QuantizedFloatAlias>,
}

impl ServerSettings {
    pub fn world_coordinate(&self, cell: u16, offset_units: f32) -> f32 {
        f32::from(cell) * CELL_WIDTH_UNITS - self.max_coordinate_units + offset_units
    }
}

impl Default for ServerSettings {
    fn default() -> Self {
        Self {
            class_count: None,
            max_coordinate_units: DEFAULT_MAX_COORDINATE_UNITS,
            aliases: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum FieldKeyKind {
    Value(ValueKind),
    Presence,
    ElementCount,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub(crate) struct VariantRequirement {
    pub(crate) depth: u8,
    pub(crate) presence_mask: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings_with_max_coordinate_units(max_coordinate_units: f32) -> ServerSettings {
        ServerSettings {
            max_coordinate_units,
            ..ServerSettings::default()
        }
    }

    #[test]
    fn cells_and_offsets_combine_into_world_coordinates() {
        assert_eq!(
            settings_with_max_coordinate_units(16384.0).world_coordinate(32, 0.0),
            0.0
        );
        assert_eq!(
            settings_with_max_coordinate_units(32768.0).world_coordinate(64, 0.0),
            0.0
        );
        assert_eq!(
            settings_with_max_coordinate_units(32768.0).world_coordinate(66, 320.0),
            1344.0
        );
    }
}
