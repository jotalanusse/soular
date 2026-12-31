use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use soular_ids::Sha256;

use crate::store::{DataKind, GameDataStore, StoredFile, canonical_json};
use crate::valve_names::{
    BOXED_FLOAT_ANNOTATION, BOXED_INTEGER_ANNOTATION, C_TYPE_SUFFIX, SCALAR_TYPE_NAMES,
    WRAPPED_FIELD_NAME,
};
use crate::{DefinitionsError, Emitter, TypeSetProblem};

const SCOPE_SEPARATOR: &str = "::";
const RUST_SCOPE_SEPARATOR: &str = "__";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ScalarType {
    Int8,
    Int16,
    Int32,
    Int64,
    Uint8,
    Uint16,
    Uint32,
    Uint64,
    Float32,
    Float64,
}

impl ScalarType {
    /// The type of a dump's name for it, with or without C's `_t` suffix (`uint16`,
    /// `uint16_t`); `None` for any other name.
    pub fn from_valve_name(name: &str) -> Option<Self> {
        let name = name.strip_suffix(C_TYPE_SUFFIX).unwrap_or(name);
        SCALAR_TYPE_NAMES
            .iter()
            .find(|(valve_name, _)| *valve_name == name)
            .map(|(_, scalar_type)| *scalar_type)
    }

    pub fn rust_name(self) -> &'static str {
        match self {
            Self::Int8 => "i8",
            Self::Int16 => "i16",
            Self::Int32 => "i32",
            Self::Int64 => "i64",
            Self::Uint8 => "u8",
            Self::Uint16 => "u16",
            Self::Uint32 => "u32",
            Self::Uint64 => "u64",
            Self::Float32 => "f32",
            Self::Float64 => "f64",
        }
    }

    pub fn is_float(self) -> bool {
        match self {
            Self::Float32 | Self::Float64 => true,
            Self::Int8
            | Self::Int16
            | Self::Int32
            | Self::Int64
            | Self::Uint8
            | Self::Uint16
            | Self::Uint32
            | Self::Uint64 => false,
        }
    }

    pub fn width_bits(self) -> u32 {
        match self {
            Self::Int8 | Self::Uint8 => 8,
            Self::Int16 | Self::Uint16 => 16,
            Self::Int32 | Self::Uint32 | Self::Float32 => 32,
            Self::Int64 | Self::Uint64 | Self::Float64 => 64,
        }
    }

    pub fn is_signed_integer(self) -> bool {
        match self {
            Self::Int8 | Self::Int16 | Self::Int32 | Self::Int64 => true,
            Self::Uint8
            | Self::Uint16
            | Self::Uint32
            | Self::Uint64
            | Self::Float32
            | Self::Float64 => false,
        }
    }

    fn stored_integer(self, value: i128) -> Option<i128> {
        if self.is_float() {
            return None;
        }
        let (width_bits, is_signed) = (self.width_bits(), self.is_signed_integer());
        let modulus = 1_i128 << width_bits;
        if value < -(modulus / 2) || value >= modulus {
            return None;
        }
        let unsigned = value.rem_euclid(modulus);
        if is_signed && unsigned >= modulus / 2 {
            Some(unsigned - modulus)
        } else {
            Some(unsigned)
        }
    }
}

/// Valve's enums and wrapper types of one or more game versions, as the libraries
/// declare them, each sorted by name.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TypeSet {
    pub enums: Vec<EnumType>,
    pub wrappers: Vec<WrapperType>,
}

impl TypeSet {
    /// The type set of the types the game libraries register with Valve's schema
    /// system: every enum, stored as the unsigned integer of its alignment, and every
    /// wrapper type (one field, `m_Value`, of a number type). A type declared by
    /// several projects is kept once when every declaration is identical, and is an
    /// error otherwise.
    pub fn from_declared_types(declared: &DeclaredTypes) -> Result<Self, DefinitionsError> {
        let mut types: BTreeMap<String, (ValveType, &str)> = BTreeMap::new();
        let enums = declared.enums.iter().map(|declared_enum| {
            Ok::<_, DefinitionsError>((enum_type(declared_enum)?, declared_enum.project.as_str()))
        });
        let wrappers = declared.wrappers.iter().map(|declared_wrapper| {
            Ok((
                wrapper_type(declared_wrapper)?,
                declared_wrapper.project.as_str(),
            ))
        });
        for result in enums.chain(wrappers) {
            let (valve_type, project): (ValveType, &str) = result?;
            match types.get(valve_type.name()) {
                Some((existing, _)) if *existing == valve_type => {}
                Some((_, first_project)) => {
                    return Err(DefinitionsError::from(
                        TypeSetProblem::TypeDefinitionMismatch {
                            type_name: valve_type.name().to_owned(),
                            first_library_name: (*first_project).to_owned(),
                            second_library_name: project.to_owned(),
                        },
                    ));
                }
                None => {
                    types.insert(valve_type.name().to_owned(), (valve_type, project));
                }
            }
        }
        let mut type_set = Self::default();
        for (valve_type, _) in types.into_values() {
            match valve_type {
                ValveType::Enum(enum_type) => type_set.enums.push(enum_type),
                ValveType::Wrapper(wrapper_type) => type_set.wrappers.push(wrapper_type),
            }
        }
        Ok(type_set)
    }

    pub fn from_store(store: &GameDataStore, sha256: &Sha256) -> Result<Self, DefinitionsError> {
        store.read_json(DataKind::TypeSet, sha256)
    }

    pub fn to_json(&self) -> Result<String, DefinitionsError> {
        canonical_json(self)
    }

    /// The SHA-256 of [`to_json`](Self::to_json): the name of the
    /// stored set.
    pub fn sha256(&self) -> Result<Sha256, DefinitionsError> {
        Ok(Sha256::from_content(self.to_json()?.as_bytes()))
    }

    pub fn write_to_store(&self, store: &GameDataStore) -> Result<StoredFile, DefinitionsError> {
        store.write(DataKind::TypeSet, self.to_json()?.as_bytes())
    }
}

/// One of Valve's enums: its name, the integer type it is stored as, and its values
/// in declaration order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnumType {
    /// Valve's name, with `::` for a type declared inside a class
    /// (`CCitadel_Ability_Baba_BubblingBrew::EState`).
    pub name: String,
    pub integer_type: ScalarType,
    pub values: Vec<EnumValue>,
}

impl EnumType {
    pub fn canonical_text(&self) -> String {
        let mut emitter = Emitter::default();
        emitter.line(format_args!("enum {} {:?}", self.name, self.integer_type));
        for value in &self.values {
            emitter.line(format_args!("{} {}", value.name, value.value));
        }
        emitter.into_string()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnumValue {
    pub name: String,
    /// The value as the enum's integer type stores it: a dump's `-1` in a `uint16`
    /// enum is `65535`.
    pub value: i128,
}

/// One of Valve's wrapper types: a class that holds one number to give it a meaning,
/// such as `GameTime_t` holding a `float32`. Valve marks them `MIsBoxedFloatType`
/// or `MIsBoxedIntegerType`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WrapperType {
    pub name: String,
    pub value_type: ScalarType,
}

impl WrapperType {
    pub fn canonical_text(&self) -> String {
        format!("wrapper {} {:?}\n", self.name, self.value_type)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeclaredTypes {
    pub enums: Vec<DeclaredEnum>,
    /// Every class Valve marks as a wrapper type (`MIsBoxed…`), in the order found.
    pub wrappers: Vec<DeclaredWrapper>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeclaredEnum {
    pub name: String,
    pub project: String,
    pub library: String,
    pub size_bytes: u8,
    /// Its alignment in bytes, which gives its stored integer type.
    pub alignment_bytes: u8,
    /// Every value, in declaration order.
    pub values: Vec<DeclaredEnumValue>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeclaredEnumValue {
    pub name: String,
    pub value: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeclaredWrapper {
    pub name: String,
    pub project: String,
    pub library: String,
    pub boxed_kind: String,
    /// Its fields, in declaration order.
    pub fields: Vec<DeclaredField>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeclaredField {
    pub name: String,
    pub type_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ValveType {
    Enum(EnumType),
    Wrapper(WrapperType),
}

impl ValveType {
    fn name(&self) -> &str {
        match self {
            Self::Enum(enum_type) => &enum_type.name,
            Self::Wrapper(wrapper_type) => &wrapper_type.name,
        }
    }
}

/// The Rust name of one of Valve's types: `::` becomes `__`, as in the dumps' file
/// names (`CCitadel_Ability_Baba_BubblingBrew__EState`).
pub fn rust_type_name(valve_name: &str) -> String {
    valve_name.replace(SCOPE_SEPARATOR, RUST_SCOPE_SEPARATOR)
}

fn enum_type(declared: &DeclaredEnum) -> Result<ValveType, DefinitionsError> {
    let invalid = || {
        DefinitionsError::from(TypeSetProblem::InvalidTypeDeclaration {
            type_name: declared.name.clone(),
        })
    };
    let integer_type = match declared.alignment_bytes {
        1 => ScalarType::Uint8,
        2 => ScalarType::Uint16,
        4 => ScalarType::Uint32,
        8 => ScalarType::Uint64,
        _ => return Err(invalid()),
    };
    if !is_valve_type_name(&declared.name) {
        return Err(invalid());
    }
    let values = declared
        .values
        .iter()
        .map(|value| {
            if !is_identifier(&value.name) {
                return Err(invalid());
            }
            let stored = integer_type
                .stored_integer(i128::from(value.value))
                .ok_or_else(|| {
                    DefinitionsError::from(TypeSetProblem::InvalidEnumValue {
                        type_name: declared.name.clone(),
                        value_name: value.name.clone(),
                    })
                })?;
            Ok(EnumValue {
                name: value.name.clone(),
                value: stored,
            })
        })
        .collect::<Result<_, _>>()?;
    Ok(ValveType::Enum(EnumType {
        name: declared.name.clone(),
        integer_type,
        values,
    }))
}

fn wrapper_type(declared: &DeclaredWrapper) -> Result<ValveType, DefinitionsError> {
    let invalid = || {
        DefinitionsError::from(TypeSetProblem::InvalidTypeDeclaration {
            type_name: declared.name.clone(),
        })
    };
    let is_float = match declared.boxed_kind.as_str() {
        BOXED_FLOAT_ANNOTATION => true,
        BOXED_INTEGER_ANNOTATION => false,
        _ => return Err(invalid()),
    };
    let [field] = declared.fields.as_slice() else {
        return Err(invalid());
    };
    let value_type = (field.name == WRAPPED_FIELD_NAME)
        .then(|| ScalarType::from_valve_name(&field.type_name))
        .flatten()
        .filter(|scalar_type| scalar_type.is_float() == is_float)
        .ok_or_else(invalid)?;
    if !is_valve_type_name(&declared.name) {
        return Err(invalid());
    }
    Ok(ValveType::Wrapper(WrapperType {
        name: declared.name.clone(),
        value_type,
    }))
}

fn is_valve_type_name(name: &str) -> bool {
    name.split(SCOPE_SEPARATOR).all(is_identifier)
}

fn is_identifier(name: &str) -> bool {
    let mut characters = name.chars();
    characters
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && characters.all(|character| character.is_ascii_alphanumeric() || character == '_')
}

#[cfg(test)]
mod tests {
    use soular_test_support::{TemporaryDirectory, TestResult};

    use super::*;

    fn ability_slots(project: &str) -> DeclaredEnum {
        DeclaredEnum {
            name: "EAbilitySlots_t".to_owned(),
            project: project.to_owned(),
            library: "server.dll".to_owned(),
            size_bytes: 2,
            alignment_bytes: 2,
            values: [
                ("ESlot_Invalid", -1),
                ("ESlot_Signature_First", 0),
                ("ESlot_Signature_1", 0),
                ("EMaxAbilitySlots", 23),
            ]
            .iter()
            .map(|(name, value)| DeclaredEnumValue {
                name: (*name).to_owned(),
                value: *value,
            })
            .collect(),
        }
    }

    fn game_time() -> DeclaredWrapper {
        DeclaredWrapper {
            name: "GameTime_t".to_owned(),
            project: "entity2".to_owned(),
            library: "server.dll".to_owned(),
            boxed_kind: BOXED_FLOAT_ANNOTATION.to_owned(),
            fields: vec![DeclaredField {
                name: WRAPPED_FIELD_NAME.to_owned(),
                type_name: "float32".to_owned(),
            }],
        }
    }

    fn declared(enums: Vec<DeclaredEnum>, wrappers: Vec<DeclaredWrapper>) -> DeclaredTypes {
        DeclaredTypes { enums, wrappers }
    }

    #[test]
    fn an_enum_keeps_its_values_in_order_with_negative_values_stored_unsigned() -> TestResult {
        let type_set =
            TypeSet::from_declared_types(&declared(vec![ability_slots("server")], Vec::new()))?;
        let enum_type = &type_set.enums[0];
        assert_eq!(enum_type.integer_type, ScalarType::Uint16);
        let values: Vec<(&str, i128)> = enum_type
            .values
            .iter()
            .map(|value| (value.name.as_str(), value.value))
            .collect();
        assert_eq!(
            values,
            [
                ("ESlot_Invalid", 65535),
                ("ESlot_Signature_First", 0),
                ("ESlot_Signature_1", 0),
                ("EMaxAbilitySlots", 23),
            ]
        );
        Ok(())
    }

    #[test]
    fn a_boxed_class_is_a_wrapper_of_its_value_type() -> TestResult {
        let type_set = TypeSet::from_declared_types(&declared(Vec::new(), vec![game_time()]))?;
        assert_eq!(
            type_set.wrappers,
            [WrapperType {
                name: "GameTime_t".to_owned(),
                value_type: ScalarType::Float32,
            }]
        );
        Ok(())
    }

    #[test]
    fn a_wrapper_whose_field_does_not_match_its_kind_is_an_error() {
        let mut integer_kind = game_time();
        integer_kind.boxed_kind = BOXED_INTEGER_ANNOTATION.to_owned();
        let mut two_fields = game_time();
        two_fields.fields.push(two_fields.fields[0].clone());
        for wrapper in [integer_kind, two_fields] {
            assert!(matches!(
                TypeSet::from_declared_types(&declared(Vec::new(), vec![wrapper])),
                Err(DefinitionsError::TypeSet(
                    TypeSetProblem::InvalidTypeDeclaration { .. }
                ))
            ));
        }
    }

    #[test]
    fn identical_declarations_in_two_projects_are_one_type() -> TestResult {
        let type_set = TypeSet::from_declared_types(&declared(
            vec![ability_slots("server"), ability_slots("animlib")],
            Vec::new(),
        ))?;
        assert_eq!(type_set.enums.len(), 1);
        Ok(())
    }

    #[test]
    fn different_declarations_in_two_projects_are_an_error() {
        let mut changed = ability_slots("animlib");
        changed.values[3].value = 24;
        assert!(matches!(
            TypeSet::from_declared_types(&declared(vec![ability_slots("server"), changed], Vec::new())),
            Err(DefinitionsError::TypeSet(TypeSetProblem::TypeDefinitionMismatch { ref type_name, ref first_library_name, ref second_library_name }))
                if type_name == "EAbilitySlots_t" && first_library_name == "server" && second_library_name == "animlib"
        ));
    }

    #[test]
    fn an_alignment_that_is_no_integer_is_an_error() {
        let mut odd = ability_slots("server");
        odd.alignment_bytes = 3;
        assert!(matches!(
            TypeSet::from_declared_types(&declared(vec![odd], Vec::new())),
            Err(DefinitionsError::TypeSet(
                TypeSetProblem::InvalidTypeDeclaration { .. }
            ))
        ));
    }

    #[test]
    fn a_stored_type_set_reads_back_the_same() -> TestResult {
        let directory = TemporaryDirectory::new("definitions-types")?;
        let store = GameDataStore::new(directory.path());
        let type_set = TypeSet::from_declared_types(&declared(
            vec![ability_slots("server")],
            vec![game_time()],
        ))?;
        let stored = type_set.write_to_store(&store)?;
        assert_eq!(stored.sha256, type_set.sha256()?);
        assert_eq!(TypeSet::from_store(&store, &stored.sha256)?, type_set);
        Ok(())
    }

    #[test]
    fn the_sha256_changes_with_any_value() -> TestResult {
        let original =
            TypeSet::from_declared_types(&declared(vec![ability_slots("server")], Vec::new()))?;
        let mut renamed_declaration = ability_slots("server");
        renamed_declaration.values[2].name = "ESlot_Signature_One".to_owned();
        let mut renumbered_declaration = ability_slots("server");
        renumbered_declaration.values[3].value = 22;
        let renamed =
            TypeSet::from_declared_types(&declared(vec![renamed_declaration], Vec::new()))?;
        let renumbered =
            TypeSet::from_declared_types(&declared(vec![renumbered_declaration], Vec::new()))?;
        let sha256 = |type_set: &TypeSet| type_set.sha256().unwrap();
        assert_ne!(sha256(&original), sha256(&renamed));
        assert_ne!(sha256(&original), sha256(&renumbered));
        assert_ne!(sha256(&renamed), sha256(&renumbered));
        Ok(())
    }
}
