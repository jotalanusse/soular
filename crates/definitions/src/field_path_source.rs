use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use soular_ids::Sha256;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NativeFieldPathOperation {
    pub id: u32,
    pub name: String,
    pub raw_weight: i32,
    pub code_bits: u32,
    pub code_size_bits: u8,
    pub encoder_rva: u32,
    pub decoder_rva: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NativeFieldPathCodebook {
    pub source_sha256: Sha256,
    pub family_sha256: Sha256,
    pub family_source_sha256: Sha256,
    pub name_table_rva: u32,
    pub handler_table_rva: u32,
    pub weight_initializer_rva: u32,
    pub max_depth: usize,
    pub functions: BTreeMap<NativeFieldPathRole, u32>,
    pub operations: Vec<NativeFieldPathOperation>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NativeFieldPathRole {
    Weights,
    Tree,
    Codewords,
    HeapInsert,
    HeapReheap,
    DecodeIndex,
    DecodeIndexRecursive,
    Reader,
    Writer,
    Classifier,
    Names,
    Ubitvar,
    Uvarint32,
    ReadError,
}

impl NativeFieldPathRole {
    pub const ALL: [Self; 14] = [
        Self::Weights,
        Self::Tree,
        Self::Codewords,
        Self::HeapInsert,
        Self::HeapReheap,
        Self::DecodeIndex,
        Self::DecodeIndexRecursive,
        Self::Reader,
        Self::Writer,
        Self::Classifier,
        Self::Names,
        Self::Ubitvar,
        Self::Uvarint32,
        Self::ReadError,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Weights => "weights",
            Self::Tree => "tree",
            Self::Codewords => "codewords",
            Self::HeapInsert => "heap_insert",
            Self::HeapReheap => "heap_reheap",
            Self::DecodeIndex => "decode_index",
            Self::DecodeIndexRecursive => "decode_index_recursive",
            Self::Reader => "reader",
            Self::Writer => "writer",
            Self::Classifier => "classifier",
            Self::Names => "names",
            Self::Ubitvar => "ubitvar",
            Self::Uvarint32 => "uvarint32",
            Self::ReadError => "read_error",
        }
    }
}
