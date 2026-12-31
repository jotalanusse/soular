use std::collections::HashMap;
use std::ops::Range;

use soular_ids::ClassId;

use super::send_tables::{CoordinateParameters, FieldDefinition, SendTables};
use super::{Class, Field, FieldKind, Serializer, SerializerId};
use crate::decoder::{CoordinateSettings, FieldEncoding};
use crate::error::SchemaError;
use crate::field_type::FieldType;

const USABLE_SETTING_BITS: Range<usize> = 1..32;

pub(super) fn class_id_bits(class_count: usize) -> usize {
    class_count.max(1).bit_width() as usize
}

pub(super) fn coordinate_settings(parameters: Option<&CoordinateParameters>) -> CoordinateSettings {
    let defaults = CoordinateSettings::default();
    let Some(parameters) = parameters else {
        return defaults;
    };
    let bits_or_default = |value: Option<i32>, default: usize| {
        value
            .and_then(|value| usize::try_from(value).ok())
            .filter(|value| USABLE_SETTING_BITS.contains(value))
            .unwrap_or(default)
    };
    CoordinateSettings {
        coordinate_integer_bits: bits_or_default(
            parameters.coordinate_integer_bits,
            defaults.coordinate_integer_bits,
        ),
        coordinate_fractional_bits: bits_or_default(
            parameters.coordinate_fractional_bits,
            defaults.coordinate_fractional_bits,
        ),
        normal_fractional_bits: bits_or_default(
            parameters.normal_fractional_bits,
            defaults.normal_fractional_bits,
        ),
        angle_bits: bits_or_default(parameters.angle_bits, defaults.angle_bits),
    }
}

pub(super) fn build_serializers(send_tables: SendTables) -> Result<Vec<Serializer>, SchemaError> {
    let mut serializers: Vec<Serializer> = Vec::with_capacity(send_tables.serializers.len());
    let mut serializer_ids_by_name_and_version: HashMap<(String, i32), SerializerId> =
        HashMap::new();
    for serializer_definition in send_tables.serializers {
        let fields = serializer_definition
            .fields
            .into_iter()
            .map(|field_definition| {
                build_field(field_definition, &serializer_ids_by_name_and_version)
            })
            .collect::<Result<Vec<_>, _>>()?;
        serializer_ids_by_name_and_version.insert(
            (
                serializer_definition.name.clone(),
                serializer_definition.version,
            ),
            SerializerId::from_position(serializers.len()),
        );
        serializers.push(Serializer {
            name: serializer_definition.name,
            version: serializer_definition.version,
            fields,
        });
    }
    Ok(serializers)
}

pub(super) fn build_classes(
    class_names: Vec<String>,
    serializers: &[Serializer],
) -> (Vec<Class>, HashMap<String, ClassId>) {
    let mut newest_serializer_by_name: HashMap<&str, SerializerId> = HashMap::new();
    for (position, serializer) in serializers.iter().enumerate() {
        let newest = newest_serializer_by_name
            .entry(serializer.name.as_str())
            .or_insert_with(|| SerializerId::from_position(position));
        if serializers[newest.as_usize()].version < serializer.version {
            *newest = SerializerId::from_position(position);
        }
    }
    let classes: Vec<Class> = (0_u32..)
        .zip(class_names)
        .map(|(class_id, name)| Class {
            class_id: ClassId(class_id),
            serializer_id: newest_serializer_by_name.get(name.as_str()).copied(),
            name,
        })
        .collect();
    let classes_by_name = classes
        .iter()
        .map(|class| (class.name.clone(), class.class_id))
        .collect();
    (classes, classes_by_name)
}

fn build_field(
    field_definition: FieldDefinition,
    serializer_ids_by_name_and_version: &HashMap<(String, i32), SerializerId>,
) -> Result<Field, SchemaError> {
    let FieldDefinition {
        name,
        field_type,
        send_node,
        serializer,
        polymorphic_types,
        encoder,
        value_serializer,
        width_bits,
        low,
        high,
        encode_flags,
    } = field_definition;
    let nested_serializer_id = match &serializer {
        Some(reference) => Some(serializer_id_by_name_and_version(
            serializer_ids_by_name_and_version,
            &name,
            &reference.name,
            reference.version,
        )?),
        None => None,
    };
    let parsed_field_type = FieldType::parse(&field_type)?.without_repeated_declaration(&name);
    let kind = field_kind(&parsed_field_type, nested_serializer_id);
    let polymorphic_serializer_ids = polymorphic_types
        .iter()
        .map(|reference| {
            serializer_id_by_name_and_version(
                serializer_ids_by_name_and_version,
                &name,
                &reference.name,
                reference.version,
            )
        })
        .collect::<Result<Vec<_>, _>>()?;
    let send_node = send_node.filter(|send_node| !send_node.is_empty());
    let full_name = match &send_node {
        Some(send_node) => format!("{send_node}.{name}"),
        None => name.clone(),
    };
    Ok(Field {
        name,
        send_node,
        field_type,
        encoder,
        kind,
        full_name,
        parsed_field_type,
        encoding: FieldEncoding {
            value_serializer,
            width_bits,
            low,
            high,
            encode_flags,
        },
        polymorphic_serializer_ids,
    })
}

fn field_kind(
    parsed_field_type: &FieldType,
    nested_serializer_id: Option<SerializerId>,
) -> FieldKind {
    match (parsed_field_type, nested_serializer_id) {
        (_, None) if parsed_field_type.is_fixed_string() => FieldKind::Value,
        (_, Some(serializer_id)) if parsed_field_type.is_vector() => {
            FieldKind::StructVector { serializer_id }
        }
        (_, None) if parsed_field_type.is_vector() => FieldKind::Vector,
        (_, Some(serializer_id)) => FieldKind::Pointer { serializer_id },
        (
            FieldType {
                element_count: Some(element_count),
                ..
            },
            None,
        ) => FieldKind::FixedArray {
            element_count: *element_count,
        },
        _ => FieldKind::Value,
    }
}

fn serializer_id_by_name_and_version(
    serializer_ids_by_name_and_version: &HashMap<(String, i32), SerializerId>,
    field_name: &str,
    serializer_name: &str,
    serializer_version: i32,
) -> Result<SerializerId, SchemaError> {
    serializer_ids_by_name_and_version
        .get(&(serializer_name.to_string(), serializer_version))
        .copied()
        .ok_or_else(|| SchemaError::UnknownSerializer {
            field_name: field_name.to_owned(),
            serializer_name: serializer_name.to_string(),
            serializer_version,
        })
}
