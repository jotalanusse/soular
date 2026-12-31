use soular_definitions::{FieldType, FieldTypeFlags, ScalarType};

use crate::error::FieldFlagRule;

pub(crate) const FIELD_FLAG_COUNT: usize = 14;

pub(crate) const FIXED_ARRAY_FLAG_INDEX: usize = 6;

pub(crate) const NOT_COMPOSITE_FLAG_INDICES: [usize; 5] = [0, 1, 2, 7, 8];

pub(crate) fn field_type_flags(bytes: [u8; FIELD_FLAG_COUNT]) -> Option<FieldTypeFlags> {
    if bytes.iter().any(|byte| *byte > 1) {
        return None;
    }
    let [
        atomic,
        built_in,
        enumeration,
        handle,
        pointer,
        vector,
        fixed_array,
        type_safe_integer,
        type_safe_float,
        strong_handle,
        weak_handle,
        modifier_handle,
        signed,
        network_array,
    ] = bytes.map(|byte| byte == 1);
    Some(FieldTypeFlags {
        is_atomic: atomic,
        is_built_in: built_in,
        is_enumeration: enumeration,
        is_handle: handle,
        is_pointer: pointer,
        is_vector: vector,
        is_fixed_array: fixed_array,
        is_type_safe_integer: type_safe_integer,
        is_type_safe_float: type_safe_float,
        is_strong_handle: strong_handle,
        is_weak_handle: weak_handle,
        is_modifier_handle: modifier_handle,
        is_signed: signed,
        is_network_array: network_array,
    })
}

pub(crate) fn is_composite(bytes: &[u8; FIELD_FLAG_COUNT]) -> bool {
    NOT_COMPOSITE_FLAG_INDICES
        .iter()
        .all(|index| bytes[*index] == 0)
}

pub(crate) fn check_field_flags(field: &FieldType) -> Result<(), FieldFlagRule> {
    let flags = field.flags;
    let encoded_type = field.encoded_type.as_deref().unwrap_or_default();
    let raw_type = field.raw_type.as_deref().unwrap_or_default();
    let underlying = field
        .builtin_underlying_type
        .as_deref()
        .and_then(ScalarType::from_valve_name);
    let is_composite = !(flags.is_atomic
        || flags.is_built_in
        || flags.is_enumeration
        || flags.is_type_safe_integer
        || flags.is_type_safe_float);
    let rules = [
        (
            FieldFlagRule::FixedArray,
            flags.is_fixed_array == (field.fixed_array_length > 0),
        ),
        (
            FieldFlagRule::Composite,
            is_composite == field.nested_class_name.is_some(),
        ),
        (
            FieldFlagRule::Handle,
            flags.is_handle == encoded_type.starts_with("CHandle<"),
        ),
        (
            FieldFlagRule::StrongHandle,
            flags.is_strong_handle == encoded_type.ends_with("Strong")
                && !(flags.is_strong_handle && flags.is_handle),
        ),
        (
            FieldFlagRule::Pointer,
            flags.is_pointer == raw_type.ends_with('*'),
        ),
        (
            FieldFlagRule::Vector,
            flags.is_vector
                == (field.raw_type != field.encoded_type
                    && !flags.is_pointer
                    && !flags.is_fixed_array),
        ),
        (
            FieldFlagRule::SignedEnum,
            !flags.is_signed || flags.is_enumeration,
        ),
        (
            FieldFlagRule::OneKind,
            [
                flags.is_atomic,
                flags.is_built_in,
                flags.is_enumeration,
                flags.is_pointer,
            ]
            .iter()
            .filter(|flag| **flag)
            .count()
                <= 1,
        ),
        (
            FieldFlagRule::TypeSafeFloat,
            !flags.is_type_safe_float || underlying.is_some_and(ScalarType::is_float),
        ),
        (
            FieldFlagRule::TypeSafeInteger,
            !flags.is_type_safe_integer || underlying.is_some_and(|scalar| !scalar.is_float()),
        ),
        (
            FieldFlagRule::BuiltIn,
            !flags.is_built_in
                || encoded_type == "bool"
                || encoded_type == "char"
                || ScalarType::from_valve_name(encoded_type).is_some(),
        ),
        (
            FieldFlagRule::NeverSet,
            !(flags.is_weak_handle || flags.is_modifier_handle || flags.is_network_array),
        ),
    ];
    match rules.into_iter().find(|(_, holds)| !holds) {
        Some((rule, _)) => Err(rule),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use soular_test_support::TestResult;

    use super::*;

    #[test]
    fn the_flags_are_read_in_valve_order() -> TestResult {
        let mut bytes = [0; FIELD_FLAG_COUNT];
        bytes[FIXED_ARRAY_FLAG_INDEX] = 1;
        bytes[12] = 1;
        let flags = field_type_flags(bytes).ok_or("the flags have the wrong size")?;
        assert!(flags.is_fixed_array && flags.is_signed);
        assert!(!flags.is_atomic && !flags.is_network_array);
        Ok(())
    }

    #[test]
    fn a_flag_byte_other_than_0_or_1_is_refused() {
        let mut bytes = [0; FIELD_FLAG_COUNT];
        bytes[3] = 2;
        assert_eq!(field_type_flags(bytes), None);
    }

    #[test]
    fn a_type_is_composite_when_no_not_composite_flag_is_set() {
        let mut bytes = [0; FIELD_FLAG_COUNT];
        bytes[FIXED_ARRAY_FLAG_INDEX] = 1;
        assert!(is_composite(&bytes));
        bytes[1] = 1;
        assert!(!is_composite(&bytes));
    }

    fn field(encoded_type: &str, flags: FieldTypeFlags) -> FieldType {
        FieldType {
            field_name: "m_value".to_owned(),
            network_name: None,
            type_name: Some(encoded_type.to_owned()),
            raw_type: Some(encoded_type.to_owned()),
            encoded_type: Some(encoded_type.to_owned()),
            nested_class_name: None,
            type_override: None,
            builtin_underlying_type: None,
            fixed_array_length: 0,
            flags,
        }
    }

    fn built_in() -> FieldTypeFlags {
        FieldTypeFlags {
            is_built_in: true,
            ..FieldTypeFlags::default()
        }
    }

    #[test]
    fn a_plain_number_passes_every_rule() {
        assert_eq!(check_field_flags(&field("int32", built_in())), Ok(()));
    }

    #[test]
    fn each_rule_catches_its_disagreement() {
        let mut array = field("int32", built_in());
        array.fixed_array_length = 4;
        assert_eq!(check_field_flags(&array), Err(FieldFlagRule::FixedArray));

        let mut class = field("CBodyComponent", FieldTypeFlags::default());
        assert_eq!(check_field_flags(&class), Err(FieldFlagRule::Composite));
        class.nested_class_name = Some("CBodyComponent".to_owned());
        assert_eq!(check_field_flags(&class), Ok(()));

        let atomic = FieldTypeFlags {
            is_atomic: true,
            ..FieldTypeFlags::default()
        };
        assert_eq!(
            check_field_flags(&field("CHandle< CBaseEntity >", atomic)),
            Err(FieldFlagRule::Handle)
        );
        assert_eq!(
            check_field_flags(&field(
                "CStrongHandle< InfoForResourceTypeCModel >Strong",
                atomic
            )),
            Err(FieldFlagRule::StrongHandle)
        );

        let mut pointer = field(
            "CBodyComponent",
            FieldTypeFlags {
                is_pointer: true,
                ..FieldTypeFlags::default()
            },
        );
        pointer.raw_type = Some("CBodyComponent".to_owned());
        pointer.nested_class_name = Some("CBodyComponent".to_owned());
        assert_eq!(check_field_flags(&pointer), Err(FieldFlagRule::Pointer));

        let mut vector = field("int32", built_in());
        vector.raw_type = Some("CNetworkUtlVectorBase< int32 >".to_owned());
        assert_eq!(check_field_flags(&vector), Err(FieldFlagRule::Vector));

        let signed = FieldTypeFlags {
            is_signed: true,
            ..built_in()
        };
        assert_eq!(
            check_field_flags(&field("int32", signed)),
            Err(FieldFlagRule::SignedEnum)
        );

        let two_kinds = FieldTypeFlags {
            is_atomic: true,
            ..built_in()
        };
        assert_eq!(
            check_field_flags(&field("int32", two_kinds)),
            Err(FieldFlagRule::OneKind)
        );

        let mut boxed_float = field(
            "GameTime_t",
            FieldTypeFlags {
                is_atomic: true,
                is_type_safe_float: true,
                ..FieldTypeFlags::default()
            },
        );
        boxed_float.builtin_underlying_type = Some("int32".to_owned());
        assert_eq!(
            check_field_flags(&boxed_float),
            Err(FieldFlagRule::TypeSafeFloat)
        );

        let mut boxed_integer = field(
            "GameTick_t",
            FieldTypeFlags {
                is_atomic: true,
                is_type_safe_integer: true,
                ..FieldTypeFlags::default()
            },
        );
        boxed_integer.builtin_underlying_type = Some("float32".to_owned());
        assert_eq!(
            check_field_flags(&boxed_integer),
            Err(FieldFlagRule::TypeSafeInteger)
        );

        assert_eq!(
            check_field_flags(&field("CUtlString", built_in())),
            Err(FieldFlagRule::BuiltIn)
        );

        let weak = FieldTypeFlags {
            is_weak_handle: true,
            ..built_in()
        };
        assert_eq!(
            check_field_flags(&field("int32", weak)),
            Err(FieldFlagRule::NeverSet)
        );
    }

    #[test]
    fn every_stored_field_type_passes_the_flag_checks() -> TestResult {
        let store =
            soular_definitions::GameDataStore::new(soular_definitions::workspace_stores().root());
        let mut field_count = 0;
        for path in store.entries(soular_definitions::DataKind::FieldTypes)? {
            let sha256 =
                soular_definitions::StoreFileKind::Data(soular_definitions::DataKind::FieldTypes)
                    .sha256_of(&path)
                    .ok_or("a field-types file not named by its SHA-256")?;
            for class in soular_definitions::FieldTypes::from_store(&store, &sha256)?.0 {
                for field in &class.fields {
                    field_count += 1;
                    if let Err(rule) = check_field_flags(field) {
                        panic!(
                            "{}: {}.{} breaks the rule that {rule}",
                            path.display(),
                            class.class_name,
                            field.field_name
                        );
                    }
                }
            }
        }
        assert!(field_count > 0, "no stored field types");
        Ok(())
    }
}
