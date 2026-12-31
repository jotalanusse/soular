use soular_definitions::ScalarType;
use soular_entities::StoragePosition;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub(crate) struct Location {
    pub(crate) position: StoragePosition,
    pub(crate) presence_word_index: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum MathType {
    Vector,
    VectorWS,
    QAngle,
    Vector2D,
    Vector4D,
    Quaternion,
    CTransform,
}

impl MathType {
    const ALL: [Self; 7] = [
        Self::Vector,
        Self::VectorWS,
        Self::QAngle,
        Self::Vector2D,
        Self::Vector4D,
        Self::Quaternion,
        Self::CTransform,
    ];

    pub(crate) fn from_valve_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|math| math.name() == name)
    }

    pub(crate) fn name(self) -> &'static str {
        self.entry().0
    }

    pub(crate) fn float_count(self) -> u32 {
        self.entry().1
    }

    fn entry(self) -> (&'static str, u32) {
        match self {
            Self::Vector => ("Vector", 3),
            Self::VectorWS => ("VectorWS", 3),
            Self::QAngle => ("QAngle", 3),
            Self::Vector2D => ("Vector2D", 2),
            Self::Vector4D => ("Vector4D", 4),
            Self::Quaternion => ("Quaternion", 4),
            Self::CTransform => ("CTransform", 6),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct TypeId(pub(crate) usize);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct NumberId(pub(crate) usize);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct NestedId(pub(crate) usize);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct BlockId(pub(crate) usize);

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum Value {
    Bool,
    Integer(ScalarType),
    Float,
    Math(MathType),
    Enum {
        type_id: TypeId,
        scalar: ScalarType,
    },
    IntegerWrapper {
        type_id: TypeId,
        scalar: ScalarType,
    },
    FloatWrapper {
        type_id: TypeId,
        scalar: ScalarType,
    },
    Number {
        number_id: NumberId,
        scalar: ScalarType,
    },
    Handle {
        family: String,
    },
    StrongHandle {
        kind: String,
    },
    StringToken,
    Color,
    String,
    Bytes,
    Struct {
        nested_id: NestedId,
        is_pointer: bool,
    },
    Array {
        element: Box<Element>,
        element_count: u32,
        stride: StoragePosition,
    },
    Vector {
        element: Box<Element>,
        stride: StoragePosition,
    },
    StructVector {
        nested_id: NestedId,
        stride: StoragePosition,
    },
}

impl Value {
    pub(crate) fn borrows_entity(&self) -> bool {
        matches!(
            self,
            Self::String
                | Self::Bytes
                | Self::Struct { .. }
                | Self::Array { .. }
                | Self::Vector { .. }
                | Self::StructVector { .. }
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct Element {
    pub(crate) value: Value,
    pub(crate) location: Location,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct FieldName {
    pub(crate) send_node: Option<String>,
    pub(crate) name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct BlockField {
    pub(crate) name: FieldName,
    pub(crate) field_type: String,
    pub(crate) value: Value,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct Block {
    pub(crate) class_name: String,
    pub(crate) fields: Vec<BlockField>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct NestedField {
    pub(crate) name: FieldName,
    pub(crate) field_type: String,
    pub(crate) value: Value,
    pub(crate) location: Location,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct Nested {
    pub(crate) serializer_name: String,
    pub(crate) fields: Vec<NestedField>,
}

#[derive(Debug, Clone)]
pub(crate) struct ClassLayout {
    pub(crate) class_id: u32,
    pub(crate) name: String,
    pub(crate) blocks: Vec<BlockId>,
    pub(crate) row: Vec<Location>,
    pub(crate) chain: Vec<String>,
    pub(crate) fields: Vec<ClassField>,
}

#[derive(Debug, Clone)]
pub(crate) struct ClassField {
    pub(crate) name: String,
    pub(crate) column: u32,
    pub(crate) value: Value,
}
