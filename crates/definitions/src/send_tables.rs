use std::path::Path;

use serde::{Deserialize, Serialize};

use soular_ids::Sha256;

use crate::store::{DataKind, GameDataStore, StoredFile, compact_json};
use crate::{DefinitionsError, Emitter};

/// The send tables of an entity schema as stored in `stores/definitions/replay/send-tables/`:
/// what a demo's send tables and class list say about how entities are encoded,
/// normalized so that equal content gives an equal file. Serializers are sorted by
/// name and version, fields keep the order they are sent in, classes keep their
/// class id order with the ids left out, and symbol tables are resolved.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StoredSendTables {
    /// The coordinate bit widths; `None` when the send tables carry none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coordinate_settings: Option<CoordinateSettings>,
    pub classes: Vec<String>,
    pub serializers: Vec<StoredSerializer>,
}

impl StoredSendTables {
    /// A normalized schema: serializers sorted by name and version; everything else
    /// is kept in the order given.
    pub fn new(
        coordinate_settings: Option<CoordinateSettings>,
        classes: Vec<String>,
        mut serializers: Vec<StoredSerializer>,
    ) -> Self {
        serializers.sort_by(|left, right| {
            (left.name.as_str(), left.version).cmp(&(right.name.as_str(), right.version))
        });
        Self {
            coordinate_settings,
            classes,
            serializers,
        }
    }

    pub fn from_store(store: &GameDataStore, sha256: &Sha256) -> Result<Self, DefinitionsError> {
        let schema: Self = store.read_json(DataKind::SendTables, sha256)?;
        Ok(Self::new(
            schema.coordinate_settings,
            schema.classes,
            schema.serializers,
        ))
    }

    /// Reads a schema from its JSON text; `path` names it in errors.
    pub fn from_json(path: &Path, text: &str) -> Result<Self, DefinitionsError> {
        let schema: Self =
            serde_json::from_str(text).map_err(|source| DefinitionsError::InvalidDataFile {
                path: path.to_path_buf(),
                source,
            })?;
        Ok(Self::new(
            schema.coordinate_settings,
            schema.classes,
            schema.serializers,
        ))
    }

    /// The stored text: JSON with one class and one field per line, so a diff shows
    /// what changed.
    pub fn to_json(&self) -> Result<String, DefinitionsError> {
        let mut emitter = Emitter::default();
        emitter.line("{");
        if let Some(coordinate_settings) = &self.coordinate_settings {
            let settings = compact_json(coordinate_settings)?;
            emitter.line(format_args!("  \"coordinate_settings\": {settings},"));
        }
        emitter.line("  \"classes\": [");
        for (index, class) in self.classes.iter().enumerate() {
            let separator = if index + 1 < self.classes.len() {
                ","
            } else {
                ""
            };
            let class = compact_json(class)?;
            emitter.line(format_args!("    {class}{separator}"));
        }
        emitter.line(
            "  ],
  \"serializers\": [",
        );
        for (index, serializer) in self.serializers.iter().enumerate() {
            let name = compact_json(&serializer.name)?;
            let version = serializer.version;
            emitter.line(format_args!(
                "    {{\"name\": {name}, \"version\": {version}, \"fields\": ["
            ));
            for (field_index, field) in serializer.fields.iter().enumerate() {
                let separator = if field_index + 1 < serializer.fields.len() {
                    ","
                } else {
                    ""
                };
                let field = compact_json(field)?;
                emitter.line(format_args!("      {field}{separator}"));
            }
            let separator = if index + 1 < self.serializers.len() {
                ","
            } else {
                ""
            };
            emitter.line(format_args!("    ]}}{separator}"));
        }
        emitter.line(
            "  ]
}",
        );
        Ok(emitter.into_string())
    }

    pub fn sha256(&self) -> Result<Sha256, DefinitionsError> {
        Ok(Sha256::from_content(self.to_json()?.as_bytes()))
    }

    pub fn write_to_store(&self, store: &GameDataStore) -> Result<StoredFile, DefinitionsError> {
        store.write(DataKind::SendTables, self.to_json()?.as_bytes())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoordinateSettings {
    pub coordinate_integer_bits: i32,
    pub coordinate_fractional_bits: i32,
    pub multiplayer_integer_bits: i32,
    pub multiplayer_fractional_bits: i32,
    pub normal_fractional_bits: i32,
    pub angle_bits: i32,
}

/// One serializer: a name, a version (one per set of overrides, not history) and
/// its fields in the order they are sent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StoredSerializer {
    pub name: String,
    pub version: i32,
    pub fields: Vec<StoredSerializerField>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StoredSerializerField {
    pub name: String,
    /// The send node it sits under, as in `m_Collision`; `None` at the top.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub send_node: Option<String>,
    /// Valve's type (stored as `var_type`), as in
    /// `CNetworkUtlVectorBase< CHandle< CBaseEntity > >`.
    #[serde(rename = "var_type")]
    pub field_type: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub serializer: Option<SerializerReference>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub encoder: Option<String>,
    #[serde(rename = "bit_count", default, skip_serializing_if = "Option::is_none")]
    pub width_bits: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub low: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub high: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub encode_flags: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value_serializer: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub polymorphic_types: Vec<SerializerReference>,
    /// Whether an enum field is signed; `None` when the send tables say nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signed_enum: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct SerializerReference {
    pub name: String,
    pub version: i32,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field(name: &str) -> StoredSerializerField {
        StoredSerializerField {
            name: name.to_owned(),
            send_node: None,
            field_type: "int32".to_owned(),
            serializer: None,
            encoder: None,
            width_bits: None,
            low: None,
            high: None,
            encode_flags: None,
            value_serializer: None,
            polymorphic_types: Vec::new(),
            signed_enum: None,
        }
    }

    fn serializer(name: &str, version: i32, fields: &[&str]) -> StoredSerializer {
        StoredSerializer {
            name: name.to_owned(),
            version,
            fields: fields.iter().map(|name| field(name)).collect(),
        }
    }

    fn schema(serializers: Vec<StoredSerializer>) -> StoredSendTables {
        StoredSendTables::new(
            Some(CoordinateSettings {
                coordinate_integer_bits: 14,
                coordinate_fractional_bits: 5,
                multiplayer_integer_bits: 11,
                multiplayer_fractional_bits: 3,
                normal_fractional_bits: 11,
                angle_bits: 20,
            }),
            vec!["CB".to_owned(), "CA".to_owned()],
            serializers,
        )
    }

    #[test]
    fn serializers_are_sorted_by_name_and_version() {
        let schema = schema(vec![
            serializer("CB", 0, &[]),
            serializer("CA", 1, &[]),
            serializer("CA", 0, &[]),
        ]);
        let order: Vec<(&str, i32)> = schema
            .serializers
            .iter()
            .map(|serializer| (serializer.name.as_str(), serializer.version))
            .collect();
        assert_eq!(order, [("CA", 0), ("CA", 1), ("CB", 0)]);
    }

    #[test]
    fn the_order_serializers_come_in_does_not_change_the_sha256() -> Result<(), DefinitionsError> {
        let forward = schema(vec![
            serializer("CA", 0, &["m_a"]),
            serializer("CB", 0, &["m_b"]),
        ]);
        let backward = schema(vec![
            serializer("CB", 0, &["m_b"]),
            serializer("CA", 0, &["m_a"]),
        ]);
        assert_eq!(forward.sha256()?, backward.sha256()?);
        Ok(())
    }

    #[test]
    fn field_order_changes_the_sha256() -> Result<(), DefinitionsError> {
        let sent = schema(vec![serializer("CA", 0, &["m_a", "m_b"])]);
        let swapped = schema(vec![serializer("CA", 0, &["m_b", "m_a"])]);
        assert_ne!(sent.sha256()?, swapped.sha256()?);
        Ok(())
    }

    #[test]
    fn class_order_is_kept_and_changes_the_sha256() -> Result<(), DefinitionsError> {
        let mut reordered = schema(Vec::new());
        assert_eq!(reordered.classes, ["CB", "CA"]);
        let original = reordered.sha256()?;
        reordered.classes.reverse();
        assert_ne!(reordered.sha256()?, original);
        Ok(())
    }

    #[test]
    fn an_encoding_detail_changes_the_sha256() -> Result<(), DefinitionsError> {
        let original = schema(vec![serializer("CA", 0, &["m_a"])]);
        let mut changed = original.clone();
        changed.serializers[0].fields[0].width_bits = Some(8);
        assert_ne!(original.sha256()?, changed.sha256()?);
        Ok(())
    }

    #[test]
    fn the_stored_text_reads_back_to_the_same_text() -> Result<(), DefinitionsError> {
        let mut original = schema(vec![
            serializer("CA", 0, &["m_a", "m_b"]),
            serializer("CB", 2, &[]),
        ]);
        original.serializers[0].fields[0].low = Some(-0.5);
        original.serializers[0].fields[0].polymorphic_types = vec![SerializerReference {
            name: "CB".to_owned(),
            version: 2,
        }];
        let text = original.to_json()?;
        let read = StoredSendTables::from_json(Path::new("schema.json"), &text)?;
        assert_eq!(read, original);
        assert_eq!(read.to_json()?, text);
        assert_eq!(
            text.lines()
                .filter(|line| line.contains("\"var_type\""))
                .count(),
            2
        );
        Ok(())
    }
}
