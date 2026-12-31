use std::cmp::Ordering;

use serde::{Deserialize, Serialize};

use soular_ids::Sha256;

use crate::store::compact_json;
use crate::{DataKind, DefinitionsError, Emitter, GameDataStore, StoredFile};

/// The send tables, as the body of a demo's `CDemoSendTables`: the builder's
/// `CSVCMsg_FlattenedSerializer` with the coordinate parameters added, length
/// prefixed.
pub const SEND_TABLES_FILE_NAME: &str = "send-tables.bin";

/// The class list, as the body of a demo's `CDemoClassInfo`.
pub const CLASS_INFO_FILE_NAME: &str = "class-info.bin";

/// Every quantized-float alias the libraries define, as JSON, sorted by name.
pub const ALIASES_FILE_NAME: &str = "aliases.json";

pub const FIELD_TYPES_FILE_NAME: &str = "field-types.json";

/// The enums and wrapper types the loaded libraries register with the schema
/// system, as JSON: `soular_definitions::DeclaredTypes`.
pub const TYPES_FILE_NAME: &str = "types.json";

pub const BUILD_LOG_FILE_NAME: &str = "build.log";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QuantizedFloatAlias {
    pub name: String,
    pub width_bits: i32,
    pub encode_flags: i32,
    pub low: f32,
    pub high: f32,
    /// Whether the encoder checks values against the range (stored as `validate`).
    #[serde(rename = "validate")]
    pub is_range_checked: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClassTypes {
    pub class_name: String,
    /// The direct base classes, in declaration order.
    pub parent_class_names: Vec<String>,
    /// The fields the class declares, in declaration order.
    pub fields: Vec<FieldType>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FieldType {
    pub field_name: String,
    /// The name the field is sent under, when it differs, as in `m_aPawns` for
    /// `CTeam::m_aPlayers` or `CBodyComponent` for `m_CBodyComponent`.
    pub network_name: Option<String>,
    /// The type as declared, as in `GameTime_t` or `int32[ECurrencyCount]`; `None`
    /// when the database has none (network vectors).
    pub type_name: Option<String>,
    /// The type with typedefs resolved, as in `int32[6]`.
    pub raw_type: Option<String>,
    /// The type the field is encoded as (the element type of arrays and vectors).
    pub encoded_type: Option<String>,
    /// The class of a struct, pointer or vector element field.
    pub nested_class_name: Option<String>,
    /// The type the field is sent as, when it differs, as in `float32`.
    pub type_override: Option<String>,
    /// The underlying type of a type-safe number, as in `uint32`.
    pub builtin_underlying_type: Option<String>,
    /// The length of a fixed array; 0 otherwise.
    pub fixed_array_length: i32,
    pub flags: FieldTypeFlags,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "the flags are Valve's, one per kind"
)]
pub struct FieldTypeFlags {
    /// Whether the type is atomic: it has its own encoder.
    #[serde(rename = "atomic")]
    pub is_atomic: bool,
    #[serde(rename = "built_in")]
    pub is_built_in: bool,
    #[serde(rename = "enumeration")]
    pub is_enumeration: bool,
    #[serde(rename = "handle")]
    pub is_handle: bool,
    #[serde(rename = "pointer")]
    pub is_pointer: bool,
    #[serde(rename = "vector")]
    pub is_vector: bool,
    #[serde(rename = "fixed_array")]
    pub is_fixed_array: bool,
    #[serde(rename = "type_safe_integer")]
    pub is_type_safe_integer: bool,
    #[serde(rename = "type_safe_float")]
    pub is_type_safe_float: bool,
    #[serde(rename = "strong_handle")]
    pub is_strong_handle: bool,
    #[serde(rename = "weak_handle")]
    pub is_weak_handle: bool,
    #[serde(rename = "modifier_handle")]
    pub is_modifier_handle: bool,
    #[serde(rename = "signed")]
    pub is_signed: bool,
    #[serde(rename = "network_array")]
    pub is_network_array: bool,
}

/// The field types of one game version's classes, as the store keeps them: one class
/// per line group, each field as one line of compact JSON.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldTypes(pub Vec<ClassTypes>);

impl FieldTypes {
    pub fn from_store(store: &GameDataStore, sha256: &Sha256) -> Result<Self, DefinitionsError> {
        Ok(Self(store.read_json(DataKind::FieldTypes, sha256)?))
    }

    pub fn to_json(&self) -> Result<String, DefinitionsError> {
        let mut emitter = Emitter::default();
        emitter.line("[");
        for (index, class) in self.0.iter().enumerate() {
            let class_name = compact_json(&class.class_name)?;
            let parent_class_names = compact_json(&class.parent_class_names)?;
            emitter.line(format_args!(
                "  {{\"class_name\": {class_name}, \"parent_class_names\": {parent_class_names}, \"fields\": ["
            ));
            for (field_index, field) in class.fields.iter().enumerate() {
                let separator = if field_index + 1 < class.fields.len() {
                    ","
                } else {
                    ""
                };
                let field = compact_json(field)?;
                emitter.line(format_args!("    {field}{separator}"));
            }
            let separator = if index + 1 < self.0.len() { "," } else { "" };
            emitter.line(format_args!("  ]}}{separator}"));
        }
        emitter.line("]");
        Ok(emitter.into_string())
    }

    pub fn write_to_store(&self, store: &GameDataStore) -> Result<StoredFile, DefinitionsError> {
        store.write(DataKind::FieldTypes, self.to_json()?.as_bytes())
    }
}

/// The order of class ids: class names compared ignoring ASCII case, as MSVC's
/// `_stricmp` does (both sides lowercased, so `_` sorts before letters).
pub fn compare_class_names(left: &str, right: &str) -> Ordering {
    left.bytes()
        .map(|byte| byte.to_ascii_lowercase())
        .cmp(right.bytes().map(|byte| byte.to_ascii_lowercase()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn class_names_compare_ignoring_case() {
        assert_eq!(
            compare_class_names("CBaseEntity", "Cbaseentity"),
            Ordering::Equal
        );
        assert_eq!(compare_class_names("CAbility", "Cabilityz"), Ordering::Less);
        assert_eq!(compare_class_names("CBody", "CB_Body"), Ordering::Greater);
        assert_eq!(compare_class_names("C_Z", "Ca"), Ordering::Less);
    }
}
