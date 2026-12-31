use serde::{Deserialize, Serialize};

use soular_ids::Sha256;

use crate::{
    DataKind, DefinitionsError, GameDataStore, ProtoSourceEvidence, StoredFile, canonical_json,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProtoSourceBundle {
    /// Exact descriptors from this source, independent of the runtime semantic set.
    pub proto_set_sha256: Sha256,
    pub descriptor_options_sha256: Sha256,
    pub libraries: Vec<ProtoSourceEvidence>,
}

impl ProtoSourceBundle {
    pub fn from_store(store: &GameDataStore, sha256: &Sha256) -> Result<Self, DefinitionsError> {
        store.read_json(DataKind::ProtoSource, sha256)
    }

    pub fn write_to_store(&self, store: &GameDataStore) -> Result<StoredFile, DefinitionsError> {
        store.write(DataKind::ProtoSource, canonical_json(self)?.as_bytes())
    }
}
