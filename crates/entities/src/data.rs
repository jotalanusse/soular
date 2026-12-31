use std::collections::HashSet;
use std::sync::LazyLock;

use serde::Deserialize;

const TYPE_ENCODINGS_FILE_NAME: &str = "type-encodings.toml";
const TYPE_ENCODINGS_FILE: &str = include_str!("../data/type-encodings.toml");
const FIELDS_CHANGED_WITHOUT_UPDATES_FILE_NAME: &str = "fields-changed-without-updates.toml";
const FIELDS_CHANGED_WITHOUT_UPDATES_FILE: &str =
    include_str!("../data/fields-changed-without-updates.toml");

static TYPE_ENCODINGS: LazyLock<Option<TypeEncodings>> = LazyLock::new(|| {
    let file: TypeEncodingsFile = toml::from_str(TYPE_ENCODINGS_FILE).ok()?;
    Some(TypeEncodings {
        unsigned_type_corrections: file.type_corrections.unsigned.into_iter().collect(),
        signed_types: file.valve.signed.into_iter().collect(),
        unsigned_types: file
            .valve
            .unsigned
            .into_iter()
            .chain(file.observed.unsigned)
            .chain(file.type_sets.unsigned)
            .collect(),
        unsigned_field_overrides: file.field_overrides.unsigned.into_iter().collect(),
    })
});

static FIELDS_CHANGED_WITHOUT_UPDATES: LazyLock<Option<Vec<NamedField>>> = LazyLock::new(|| {
    toml::from_str::<FieldsChangedWithoutUpdatesFile>(FIELDS_CHANGED_WITHOUT_UPDATES_FILE)
        .ok()
        .map(|file| file.field)
});

#[derive(Debug)]
pub(crate) struct TypeEncodings {
    unsigned_type_corrections: HashSet<String>,
    signed_types: HashSet<String>,
    unsigned_types: HashSet<String>,
    unsigned_field_overrides: HashSet<String>,
}

impl TypeEncodings {
    pub(crate) fn integer_sign(&self, type_name: &str) -> Option<IntegerSign> {
        if self.unsigned_type_corrections.contains(type_name) {
            Some(IntegerSign::Unsigned)
        } else if self.signed_types.contains(type_name) {
            Some(IntegerSign::Signed)
        } else if self.unsigned_types.contains(type_name) {
            Some(IntegerSign::Unsigned)
        } else {
            None
        }
    }

    pub(crate) fn sends_field_as_unsigned(&self, field_name: &str) -> bool {
        self.unsigned_field_overrides.contains(field_name)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum IntegerSign {
    Signed,
    Unsigned,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct NamedField {
    pub(crate) class_name: String,
    pub(crate) field_name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct InvalidDataFile {
    pub(crate) file_name: &'static str,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct TypeEncodingsFile {
    valve: SignedAndUnsignedTypes,
    observed: UnsignedNames,
    type_sets: UnsignedNames,
    field_overrides: UnsignedNames,
    type_corrections: UnsignedNames,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SignedAndUnsignedTypes {
    signed: Vec<String>,
    unsigned: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct UnsignedNames {
    unsigned: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FieldsChangedWithoutUpdatesFile {
    field: Vec<NamedField>,
}

pub(crate) fn type_encodings() -> Result<&'static TypeEncodings, InvalidDataFile> {
    TYPE_ENCODINGS.as_ref().ok_or(InvalidDataFile {
        file_name: TYPE_ENCODINGS_FILE_NAME,
    })
}

pub(crate) fn fields_changed_without_updates() -> Result<&'static [NamedField], InvalidDataFile> {
    FIELDS_CHANGED_WITHOUT_UPDATES
        .as_deref()
        .ok_or(InvalidDataFile {
            file_name: FIELDS_CHANGED_WITHOUT_UPDATES_FILE_NAME,
        })
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeSet, HashMap};

    use soular_test_support::TestResult;

    use super::*;
    use crate::field_type::FieldType;

    fn is_sorted_without_duplicates(names: &[String]) -> bool {
        names.windows(2).all(|pair| pair[0] < pair[1])
    }

    #[test]
    fn every_data_file_parses() {
        if let Err(error) = toml::from_str::<TypeEncodingsFile>(TYPE_ENCODINGS_FILE) {
            panic!("{TYPE_ENCODINGS_FILE_NAME}: {error}");
        }
        if let Err(error) =
            toml::from_str::<FieldsChangedWithoutUpdatesFile>(FIELDS_CHANGED_WITHOUT_UPDATES_FILE)
        {
            panic!("{FIELDS_CHANGED_WITHOUT_UPDATES_FILE_NAME}: {error}");
        }
    }

    #[test]
    fn a_data_file_with_an_unknown_key_does_not_parse() {
        let misspelled =
            FIELDS_CHANGED_WITHOUT_UPDATES_FILE.replacen("field_name", "feild_name", 1);
        assert!(toml::from_str::<FieldsChangedWithoutUpdatesFile>(&misspelled).is_err());
        let extra_section = format!("{TYPE_ENCODINGS_FILE}\n[unknown]\nunsigned = []\n");
        assert!(toml::from_str::<TypeEncodingsFile>(&extra_section).is_err());
    }

    #[test]
    fn every_type_list_is_sorted_without_duplicates() -> TestResult {
        let file = toml::from_str::<TypeEncodingsFile>(TYPE_ENCODINGS_FILE)?;
        for (list_name, names) in [
            ("valve.signed", &file.valve.signed),
            ("valve.unsigned", &file.valve.unsigned),
            ("observed.unsigned", &file.observed.unsigned),
            ("type_sets.unsigned", &file.type_sets.unsigned),
            ("field_overrides.unsigned", &file.field_overrides.unsigned),
            ("type_corrections.unsigned", &file.type_corrections.unsigned),
        ] {
            assert!(
                is_sorted_without_duplicates(names),
                "{TYPE_ENCODINGS_FILE_NAME}: {list_name} is not sorted or has a duplicate"
            );
        }
        Ok(())
    }

    #[test]
    fn no_field_is_listed_twice() -> TestResult {
        let fields = fields_changed_without_updates().map_err(|error| error.file_name)?;
        let distinct: HashSet<(&str, &str)> = fields
            .iter()
            .map(|field| (field.class_name.as_str(), field.field_name.as_str()))
            .collect();
        assert_eq!(distinct.len(), fields.len(), "a field is listed twice");
        Ok(())
    }

    #[test]
    fn no_type_is_both_signed_and_unsigned() -> TestResult {
        let encodings = type_encodings().map_err(|error| error.file_name)?;
        assert!(
            encodings
                .signed_types
                .is_disjoint(&encodings.unsigned_types)
        );
        Ok(())
    }

    #[test]
    fn integer_signs_and_unsigned_fields_are_looked_up_by_name() -> TestResult {
        let encodings = type_encodings().map_err(|error| error.file_name)?;
        assert_eq!(encodings.integer_sign("int32"), Some(IntegerSign::Signed));
        assert_eq!(encodings.integer_sign("uint8"), Some(IntegerSign::Unsigned));
        assert_eq!(encodings.integer_sign("Vector"), None);
        assert!(encodings.sends_field_as_unsigned("m_flSimulationTime"));
        Ok(())
    }

    #[test]
    fn a_type_correction_wins_over_valves_list() -> TestResult {
        let encodings = type_encodings().map_err(|error| error.file_name)?;
        assert!(encodings.signed_types.contains("HeroID_t"));
        assert_eq!(
            encodings.integer_sign("HeroID_t"),
            Some(IntegerSign::Unsigned)
        );
        Ok(())
    }

    fn stored_signs(
        game_data: &soular_definitions::GameData,
        schema: &soular_definitions::DataModule,
    ) -> TestResult<HashMap<String, IntegerSign>> {
        use soular_definitions::{ClassTypes, DataKind, SchemaBundle, TypeSet};

        let mut signs = HashMap::new();
        for builtin in ["int8", "int16", "int32", "int64", "char"] {
            signs.insert(builtin.to_owned(), IntegerSign::Signed);
        }
        for builtin in ["uint8", "uint16", "uint32", "uint64"] {
            signs.insert(builtin.to_owned(), IntegerSign::Unsigned);
        }
        let bundle = SchemaBundle::from_store(&game_data.store, &schema.sha256)?;
        let field_types: Vec<ClassTypes> = game_data
            .store
            .read_json(DataKind::FieldTypes, &bundle.field_types_sha256)?;
        for field in field_types.iter().flat_map(|class| &class.fields) {
            if let (true, Some(type_name)) = (field.flags.is_enumeration, &field.encoded_type) {
                let sign = if field.flags.is_signed {
                    IntegerSign::Signed
                } else {
                    IntegerSign::Unsigned
                };
                signs.insert(type_name.clone(), sign);
            }
        }
        let first_game_version = schema.game_versions[0];
        let type_set_module = game_data
            .type_sets
            .iter()
            .find(|module| module.game_versions.contains(&first_game_version))
            .ok_or("no type set")?;
        let type_set = TypeSet::from_store(&game_data.store, &type_set_module.sha256)?;
        for wrapper in &type_set.wrappers {
            if wrapper.value_type.is_float() {
                continue;
            }
            let sign = if wrapper.value_type.rust_name().starts_with('i') {
                IntegerSign::Signed
            } else {
                IntegerSign::Unsigned
            };
            signs.insert(wrapper.name.clone(), sign);
        }
        Ok(signs)
    }

    fn leaf_type_name(field_type_text: &str, field_name: &str) -> Option<String> {
        let mut field_type = FieldType::parse(field_type_text)
            .ok()?
            .without_repeated_declaration(field_name);
        while field_type.is_vector() {
            field_type = *field_type.template_argument?;
        }
        Some(field_type.name)
    }

    #[test]
    fn every_integer_type_of_every_stored_schema_has_the_sign_the_game_data_gives() -> TestResult {
        let game_data = soular_definitions::GameData::from_directory(
            soular_definitions::workspace_stores().root(),
        )?;
        let encodings = type_encodings().map_err(|_| "the data file does not parse")?;
        let mut disagreements = BTreeSet::new();
        assert!(!game_data.schemas.is_empty(), "schemas were checked");
        for schema in &game_data.schemas {
            let mut compared_types = BTreeSet::new();
            let signs = stored_signs(&game_data, schema)?;
            let bundle =
                soular_definitions::SchemaBundle::from_store(&game_data.store, &schema.sha256)?;
            let send_tables = soular_definitions::StoredSendTables::from_store(
                &game_data.store,
                &bundle.send_tables_sha256,
            )?;
            for field in send_tables
                .serializers
                .iter()
                .flat_map(|serializer| &serializer.fields)
            {
                if field.serializer.is_some() || encodings.sends_field_as_unsigned(&field.name) {
                    continue;
                }
                let Some(type_name) = leaf_type_name(&field.field_type, &field.name) else {
                    continue;
                };
                let Some(data_sign) = signs.get(&type_name) else {
                    continue;
                };
                compared_types.insert(type_name.clone());
                if encodings.integer_sign(&type_name) != Some(*data_sign) {
                    disagreements.insert(format!(
                        "{}: {type_name}: decoder {:?}, game data {data_sign:?}",
                        schema.module_name,
                        encodings.integer_sign(&type_name),
                    ));
                }
            }
            assert!(
                !compared_types.is_empty(),
                "{}: no integer types were checked",
                schema.module_name
            );
        }
        assert!(
            disagreements.is_empty(),
            "{TYPE_ENCODINGS_FILE_NAME} disagrees with the stored data: {disagreements:?}"
        );
        Ok(())
    }
}
