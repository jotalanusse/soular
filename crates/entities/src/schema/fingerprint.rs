use std::fmt;
use std::sync::{Mutex, PoisonError};

use soular_ids::{Sha256, Sha256Hasher};

use super::{Schema, SerializerId};
use crate::storage::{FieldStorage, StoragePosition};
use crate::value::ValueKind;

/// Equal fingerprints permit the same generated reads, independent of serializer order:
/// the same classes, and in every serializer the same field names with the same storage.
/// Uses fixed-width little-endian input for host/target agreement. May change between Soular versions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LayoutFingerprint(Sha256);

impl LayoutFingerprint {
    pub const fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(Sha256::from_bytes(bytes))
    }

    pub const fn as_bytes(&self) -> &[u8; 32] {
        self.0.as_bytes()
    }

    pub fn id(&self) -> LayoutFingerprintId {
        static SEEN: Mutex<Vec<LayoutFingerprint>> = Mutex::new(Vec::new());
        let mut seen = SEEN.lock().unwrap_or_else(PoisonError::into_inner);
        let position = seen
            .iter()
            .position(|fingerprint| fingerprint == self)
            .unwrap_or_else(|| {
                seen.push(*self);
                seen.len() - 1
            });
        LayoutFingerprintId(position)
    }
}

impl fmt::Display for LayoutFingerprint {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(formatter)
    }
}

/// Process-local interned ID; never persist or transmit it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct LayoutFingerprintId(usize);

#[derive(Default)]
struct FingerprintWriter(Sha256Hasher);

impl FingerprintWriter {
    fn tag(&mut self, tag: u8) {
        self.0.update(&[tag]);
    }

    fn count(&mut self, value: usize) {
        self.0.update(&(value as u64).to_le_bytes());
    }

    fn integer(&mut self, value: i32) {
        self.0.update(&value.to_le_bytes());
    }

    fn index(&mut self, index: u32) {
        self.0.update(&index.to_le_bytes());
    }

    fn name(&mut self, name: &str) {
        self.count(name.len());
        self.0.update(name.as_bytes());
    }

    fn position(&mut self, position: StoragePosition) {
        self.index(position.word_index);
        self.index(position.blob_index);
        self.index(position.vector_index);
    }

    fn kind(&mut self, kind: ValueKind) {
        let (tag, float_count) = match kind {
            ValueKind::Bool => (0, 0),
            ValueKind::Signed => (1, 0),
            ValueKind::Unsigned => (2, 0),
            ValueKind::Float => (3, 0),
            ValueKind::Floats { float_count } => (4, float_count),
            ValueKind::String => (5, 0),
            ValueKind::Bytes => (6, 0),
        };
        self.tag(tag);
        self.count(float_count);
    }

    fn reference(&mut self, reference: Option<(&str, i32)>) {
        match reference {
            Some((name, version)) => {
                self.tag(1);
                self.name(name);
                self.integer(version);
            }
            None => self.tag(0),
        }
    }
}

pub(super) fn layout_fingerprint(schema: &Schema) -> LayoutFingerprint {
    let mut writer = FingerprintWriter::default();
    let reference = |serializer_id: SerializerId| {
        schema
            .serializers
            .get(serializer_id.as_usize())
            .map(|serializer| (serializer.name.as_str(), serializer.version))
    };
    writer.count(schema.classes.len());
    for class in &schema.classes {
        writer.name(&class.name);
        writer.reference(class.serializer_id.and_then(reference));
    }
    let mut serializers: Vec<(&str, i32, SerializerId)> = (0..schema.serializers.len())
        .map(SerializerId::from_position)
        .filter_map(|serializer_id| {
            let (name, version) = reference(serializer_id)?;
            Some((name, version, serializer_id))
        })
        .collect();
    serializers.sort_unstable();
    writer.count(serializers.len());
    for (name, version, serializer_id) in serializers {
        writer.name(name);
        writer.integer(version);
        match schema.serializer_storage(serializer_id) {
            Some(Ok(storage)) => {
                writer.tag(1);
                writer.position(storage.size);
                writer.count(storage.fields.len());
                let fields = &schema.serializers[serializer_id.as_usize()].fields;
                for (field, field_storage) in fields.iter().zip(&storage.fields) {
                    writer.name(field.full_name());
                    write_storage(field_storage, &reference, &mut writer);
                }
            }
            Some(Err(_)) | None => writer.tag(0),
        }
    }
    LayoutFingerprint(writer.0.into_sha256())
}

fn write_storage<'schema>(
    storage: &FieldStorage,
    reference: &impl Fn(SerializerId) -> Option<(&'schema str, i32)>,
    writer: &mut FingerprintWriter,
) {
    match storage {
        FieldStorage::Words {
            kind,
            word_index,
            word_count,
        } => {
            writer.tag(0);
            writer.kind(*kind);
            writer.index(*word_index);
            writer.index(*word_count);
        }
        FieldStorage::Blob { kind, blob_index } => {
            writer.tag(1);
            writer.kind(*kind);
            writer.index(*blob_index);
        }
        FieldStorage::Struct {
            presence_word_index,
            position,
            serializer_id,
            alternative_serializer_ids,
        } => {
            writer.tag(2);
            writer.index(*presence_word_index);
            writer.position(*position);
            writer.reference(reference(*serializer_id));
            writer.count(alternative_serializer_ids.len());
            for alternative in alternative_serializer_ids {
                writer.reference(reference(*alternative));
            }
        }
        FieldStorage::FixedArray {
            element_count,
            position,
            stride,
            element,
        } => {
            writer.tag(3);
            writer.index(*element_count);
            writer.position(*position);
            writer.position(*stride);
            write_storage(element, reference, writer);
        }
        FieldStorage::Vector {
            vector_index,
            stride,
            element,
        } => {
            writer.tag(4);
            writer.index(*vector_index);
            writer.position(*stride);
            write_storage(element, reference, writer);
        }
        FieldStorage::StructVector {
            vector_index,
            stride,
            serializer_id,
        } => {
            writer.tag(5);
            writer.index(*vector_index);
            writer.position(*stride);
            writer.reference(reference(*serializer_id));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equal_fingerprints_get_the_same_id_and_others_another() {
        let fingerprint = |byte| LayoutFingerprint::from_bytes([byte; 32]);
        let first = fingerprint(0xf1).id();
        assert_eq!(fingerprint(0xf1).id(), first);
        assert_ne!(fingerprint(0xf2).id(), first);
        assert_eq!(fingerprint(0xf1).id(), first);
    }
}
