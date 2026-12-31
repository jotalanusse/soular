use serde::{Deserialize, Serialize};

use soular_ids::Sha256;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProtoSourceEvidence {
    pub library_name: String,
    pub library_sha256: Sha256,
    pub layout: ProtoDescriptorLayout,
    pub descriptors: Vec<ProtoDescriptorEvidence>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProtoDescriptorEvidence {
    pub file_name: String,
    pub table_rva: u32,
    pub descriptor_rva: u32,
    pub file_name_rva: u32,
    pub descriptor_size_bytes: usize,
    pub descriptor_sha256: Sha256,
    pub consumers: Vec<ProtoDescriptorConsumer>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProtoDescriptorLayout {
    MsvcProtobufX64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProtoDescriptorConsumer {
    pub reference_rva: u32,
    pub reference_function_rva: u32,
    pub consumer_function_rva: u32,
    pub length_load_rva: u32,
    pub pointer_load_rva: u32,
    pub parse_call_rva: u32,
    pub parser_function_rva: u32,
    pub call_path_rvas: Vec<u32>,
}
