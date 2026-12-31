use std::fmt;

pub struct MessageLayout {
    pub name: &'static str,
    /// Fields in ascending field-number order.
    pub fields: &'static [FieldLayout],
    pub is_map_entry: bool,
    /// Whether this message or a reachable message declares a required field.
    pub has_required_fields: bool,
}

impl MessageLayout {
    pub fn field(&self, number: u32) -> Option<&'static FieldLayout> {
        self.fields
            .binary_search_by_key(&number, |field| field.number)
            .ok()
            .map(|index| &self.fields[index])
    }
}

impl fmt::Debug for MessageLayout {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("MessageLayout")
            .field("name", &self.name)
            .field("field_count", &self.fields.len())
            .field("is_map_entry", &self.is_map_entry)
            .field("has_required_fields", &self.has_required_fields)
            .finish()
    }
}

#[derive(Debug, Clone, Copy)]
pub struct FieldLayout {
    pub number: u32,
    pub name: &'static str,
    pub kind: ProtobufFieldKind,
    pub cardinality: FieldCardinality,
    pub oneof_index: Option<usize>,
}

impl FieldLayout {
    /// A field that is not in a oneof.
    pub const fn new(
        number: u32,
        name: &'static str,
        kind: ProtobufFieldKind,
        cardinality: FieldCardinality,
    ) -> Self {
        Self {
            number,
            name,
            kind,
            cardinality,
            oneof_index: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldCardinality {
    Optional,
    Required,
    Repeated,
}

#[derive(Debug, Clone, Copy)]
pub enum ProtobufFieldKind {
    Double,
    Float,
    Int64,
    Uint64,
    Int32,
    Fixed64,
    Fixed32,
    Bool,
    String,
    Group(&'static MessageLayout),
    Message(&'static MessageLayout),
    Bytes,
    Uint32,
    Enum(&'static EnumLayout),
    Sfixed32,
    Sfixed64,
    Sint32,
    Sint64,
}

impl ProtobufFieldKind {
    pub(crate) fn message(self) -> Option<&'static MessageLayout> {
        match self {
            Self::Message(layout) | Self::Group(layout) => Some(layout),
            Self::Double
            | Self::Float
            | Self::Int64
            | Self::Uint64
            | Self::Int32
            | Self::Fixed64
            | Self::Fixed32
            | Self::Bool
            | Self::String
            | Self::Bytes
            | Self::Uint32
            | Self::Enum(_)
            | Self::Sfixed32
            | Self::Sfixed64
            | Self::Sint32
            | Self::Sint64 => None,
        }
    }
}

#[derive(Debug)]
pub struct EnumLayout {
    pub values: &'static [i32],
    pub is_closed: bool,
}
