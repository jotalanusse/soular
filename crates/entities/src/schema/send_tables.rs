/// Serializers must be in dependency order: each referenced serializer precedes its users.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SendTables {
    pub serializers: Vec<SerializerDefinition>,
    pub coordinate_parameters: Option<CoordinateParameters>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SerializerDefinition {
    pub name: String,
    pub version: i32,
    /// In field-path order.
    pub fields: Vec<FieldDefinition>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FieldDefinition {
    pub name: String,
    pub field_type: String,
    /// The embedded struct this field was flattened out of.
    pub send_node: Option<String>,
    pub serializer: Option<SerializerReference>,
    pub polymorphic_types: Vec<SerializerReference>,
    pub encoder: Option<String>,
    pub value_serializer: Option<String>,
    pub width_bits: Option<i32>,
    pub low: Option<f32>,
    pub high: Option<f32>,
    pub encode_flags: Option<i32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SerializerReference {
    pub name: String,
    pub version: i32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CoordinateParameters {
    pub coordinate_integer_bits: Option<i32>,
    pub coordinate_fractional_bits: Option<i32>,
    pub normal_fractional_bits: Option<i32>,
    pub angle_bits: Option<i32>,
}
