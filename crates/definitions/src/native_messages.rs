use serde::{Deserialize, Serialize};

use soular_ids::Sha256;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NativeMessageSource {
    pub library_name: String,
    pub library_sha256: Sha256,
    pub layout: NativeMessageLayout,
    pub family_sha256: Sha256,
    pub family_source_sha256: Sha256,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transport: Option<NativeMessageTransport>,
    pub candidates: Vec<NativeMessageCandidate>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NativeMessageLayout {
    MsvcNetMessageProtobufX64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NativeMessageCandidate {
    pub message_id: u32,
    pub template_name: String,
    pub declared_payload_type: String,
    pub template_arguments: Vec<NativeTemplateArgument>,
    pub rtti: NativeMessageRtti,
    pub id_getter: NativeMessageIdGetter,
    pub registrations: Vec<NativeMessageRegistration>,
    pub payload: NativeMessagePayload,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum NativeTemplateArgument {
    Integer(i64),
    Type(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NativeMessageRtti {
    pub type_descriptor_rva: u32,
    pub name_rva: u32,
    pub hierarchy_rvas: Vec<u32>,
    pub base_type_names: Vec<String>,
    pub subobjects: Vec<NativeMessageSubobject>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NativeMessageSubobject {
    pub locator_rva: u32,
    pub offset_bytes: u32,
    pub constructor_displacement_bytes: u32,
    pub vtable_rva: u32,
    pub functions: Vec<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NativeMessageIdGetter {
    pub vtable_slot: usize,
    pub function_rva: u32,
    pub jump_chain_rvas: Vec<u32>,
    pub value: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NativeMessageRegistration {
    pub function_rva: u32,
    pub call_rva: u32,
    pub interface_vtable_offset_bytes: usize,
    pub message_id: u32,
    pub factory_rva: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum NativeMessagePayload {
    Protobuf(ProtoPayloadWitness),
    Adapter {
        adapter_type: String,
        underlying: ProtoPayloadWitness,
        protobuf_base: NativeProtobufBaseWitness,
    },
    Unresolved {
        problem: NativeMessageProblem,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProtoPayloadWitness {
    pub type_name: String,
    pub file_name: String,
    pub descriptor_sha256: Sha256,
    pub descriptor_table_rva: u32,
    pub message_indices: Vec<usize>,
    pub postorder_index: usize,
    pub factory_rvas: Vec<u32>,
    pub primary_vtable_rva: u32,
    pub protobuf_vtable_rva: u32,
    pub protobuf_offset_bytes: u32,
    pub proto_getter_rva: u32,
    pub const_proto_getter_rva: u32,
    pub type_name_getter_rva: u32,
    pub metadata_getter_rva: u32,
    pub metadata_helper_rva: u32,
    pub metadata_consumer_rva: u32,
    pub metadata_postorder_rva: u32,
    pub metadata_tls_directory_rva: u32,
    pub metadata_tls_index_rva: u32,
    pub metadata_tls_offset_bytes: u32,
    pub metadata_array_rva: u32,
    pub metadata_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum NativeMessageProblem {
    MissingProtobufSubobject,
    UnsupportedProtoGetter {
        function_rva: u32,
    },
    UnsupportedFactory {
        function_rva: u32,
    },
    UnsupportedTypeNameGetter {
        function_rva: u32,
    },
    UnsupportedMetadataGetter {
        function_rva: u32,
    },
    MissingDescriptorTable,
    MetadataCountMismatch {
        native_count: usize,
        descriptor_count: usize,
    },
    DescriptorIndexPastEnd {
        index: usize,
        message_count: usize,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NativeProtobufBaseWitness {
    pub type_name: String,
    pub type_descriptor_rva: u32,
    pub vtable_rva: u32,
    pub equivalent_slots: Vec<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NativeMessageTransport {
    pub qualification_source_sha256: Sha256,
    pub type_descriptor_rva: u32,
    pub vtable_rva: u32,
    pub reader_slot: usize,
    pub reader_rva: u32,
    pub writer_slot: usize,
    pub writer_rva: u32,
    pub parse_helper_rva: u32,
    pub serialize_helper_rva: u32,
}
