use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use soular_ids::Sha256;

pub const MAX_NATIVE_ORACLE_REQUEST_SIZE_BYTES: usize = 134_217_728;
pub const NATIVE_ORACLE_FILE_NAME: &str = "native-protobuf-oracle.json";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeOracleRequest {
    pub mode: NativeOracleMode,
    pub libraries: BTreeMap<String, Sha256>,
    pub cases: Vec<NativeOracleCase>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NativeOracleMode {
    FactoryIdentity,
    CanonicalWire,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeOracleCase {
    pub name: String,
    pub library_name: String,
    pub message_id: u32,
    pub payload_type: String,
    pub wire: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NativeOracleOutput {
    pub mode: NativeOracleMode,
    pub libraries: BTreeMap<String, Sha256>,
    pub source_family_sha256: Sha256,
    pub cases: Vec<NativeOracleObservation>,
    pub leaf_codecs: Vec<NativeLeafObservation>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NativeLeafObservation {
    pub case_name: String,
    pub value_words: Vec<u32>,
    pub consumed_bits: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NativeOracleObservation {
    pub case_name: String,
    pub library_name: String,
    pub message_id: u32,
    pub payload_type: String,
    pub declared_payload_type: String,
    pub has_reflection_pointer: bool,
    pub result: NativeOracleResult,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum NativeOracleResult {
    FactoryIdentity,
    ParsedCanonicalWire { wire: Vec<u8> },
    ParseRejected,
}
