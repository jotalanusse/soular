#[derive(Clone, PartialEq, prost::Message)]
pub(crate) struct SendTables {
    #[prost(bytes = "vec", optional, tag = "1")]
    pub(crate) data: Option<Vec<u8>>,
}

#[derive(Clone, PartialEq, prost::Message)]
pub(crate) struct FlattenedSerializer {
    #[prost(message, repeated, tag = "1")]
    pub(crate) serializers: Vec<SerializerEntry>,
    #[prost(string, repeated, tag = "2")]
    pub(crate) symbols: Vec<String>,
    #[prost(message, repeated, tag = "3")]
    pub(crate) fields: Vec<SerializerField>,
    #[prost(message, optional, tag = "4")]
    pub(crate) coord_size_params: Option<CoordinateSizes>,
}

#[derive(Clone, PartialEq, prost::Message)]
pub(crate) struct SerializerEntry {
    #[prost(int32, optional, tag = "1")]
    pub(crate) serializer_name_sym: Option<i32>,
    #[prost(int32, optional, tag = "2")]
    pub(crate) serializer_version: Option<i32>,
    #[prost(int32, repeated, packed = "false", tag = "3")]
    pub(crate) fields_index: Vec<i32>,
}

#[derive(Clone, PartialEq, prost::Message)]
pub(crate) struct SerializerField {
    #[prost(int32, optional, tag = "1")]
    pub(crate) var_type_sym: Option<i32>,
    #[prost(int32, optional, tag = "2")]
    pub(crate) var_name_sym: Option<i32>,
    #[prost(int32, optional, tag = "3")]
    pub(crate) bit_count: Option<i32>,
    #[prost(float, optional, tag = "4")]
    pub(crate) low_value: Option<f32>,
    #[prost(float, optional, tag = "5")]
    pub(crate) high_value: Option<f32>,
    #[prost(int32, optional, tag = "6")]
    pub(crate) encode_flags: Option<i32>,
    #[prost(int32, optional, tag = "7")]
    pub(crate) field_serializer_name_sym: Option<i32>,
    #[prost(int32, optional, tag = "8")]
    pub(crate) field_serializer_version: Option<i32>,
    #[prost(int32, optional, tag = "9")]
    pub(crate) send_node_sym: Option<i32>,
    #[prost(int32, optional, tag = "10")]
    pub(crate) var_encoder_sym: Option<i32>,
    #[prost(message, repeated, tag = "11")]
    pub(crate) polymorphic_types: Vec<PolymorphicType>,
    #[prost(int32, optional, tag = "12")]
    pub(crate) var_serializer_sym: Option<i32>,
    #[prost(message, optional, tag = "13")]
    pub(crate) var_enum_info: Option<EnumInfo>,
}

#[derive(Clone, PartialEq, prost::Message)]
pub(crate) struct PolymorphicType {
    #[prost(int32, optional, tag = "1")]
    pub(crate) polymorphic_field_serializer_name_sym: Option<i32>,
    #[prost(int32, optional, tag = "2")]
    pub(crate) polymorphic_field_serializer_version: Option<i32>,
}

#[derive(Clone, PartialEq, prost::Message)]
pub(crate) struct EnumInfo {
    #[prost(bool, optional, tag = "1")]
    pub(crate) is_signed_enum: Option<bool>,
}

#[derive(Clone, PartialEq, prost::Message)]
pub(crate) struct CoordinateSizes {
    #[prost(int32, optional, tag = "1")]
    pub(crate) coord_integer_bits: Option<i32>,
    #[prost(int32, optional, tag = "2")]
    pub(crate) coord_fractional_bits: Option<i32>,
    #[prost(int32, optional, tag = "3")]
    pub(crate) coord_integer_bits_mp: Option<i32>,
    #[prost(int32, optional, tag = "4")]
    pub(crate) coord_fractional_bits_mp: Option<i32>,
    #[prost(int32, optional, tag = "5")]
    pub(crate) normal_fractional_bits: Option<i32>,
    #[prost(int32, optional, tag = "6")]
    pub(crate) angle_bits: Option<i32>,
}

#[derive(Clone, PartialEq, prost::Message)]
pub(crate) struct ClassInfo {
    #[prost(message, repeated, tag = "1")]
    pub(crate) classes: Vec<ClassEntry>,
}

#[derive(Clone, PartialEq, prost::Message)]
pub(crate) struct ClassEntry {
    #[prost(int32, optional, tag = "1")]
    pub(crate) class_id: Option<i32>,
    #[prost(string, optional, tag = "2")]
    pub(crate) network_name: Option<String>,
}
