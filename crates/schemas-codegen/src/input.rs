use std::collections::{BTreeMap, BTreeSet};

use soular_definitions::{
    ClassTypes, QuantizedFloatAlias, StoredSendTables, StoredSerializer, StoredSerializerField,
    TypeSet,
};
use soular_entities::{
    CoordinateParameters, FieldDefinition, QuantizedFloatAlias as DecoderAlias, Schema, SendTables,
    SerializerDefinition, SerializerReference, ServerSettings,
};

use crate::SchemasCodegenError;

#[derive(Debug, Clone, Copy)]
pub(crate) struct ModuleParts<'data> {
    pub(crate) stored: &'data StoredSendTables,
    pub(crate) class_types: &'data [ClassTypes],
    pub(crate) aliases: &'data [QuantizedFloatAlias],
    pub(crate) type_set: &'data TypeSet,
    pub(crate) type_module_name: &'data str,
}

#[derive(Debug)]
pub(crate) struct ModuleInput<'data> {
    pub(crate) parts: ModuleParts<'data>,
    pub(crate) schema: Schema,
}

impl<'data> ModuleInput<'data> {
    pub(crate) fn new(parts: ModuleParts<'data>) -> Result<Self, SchemasCodegenError> {
        let settings = ServerSettings {
            class_count: Some(parts.stored.classes.len()),
            aliases: parts.aliases.iter().map(decoder_alias).collect(),
            ..ServerSettings::default()
        };
        let schema = Schema::build(
            send_tables(parts.stored),
            parts.stored.classes.clone(),
            settings,
        )?;
        Ok(Self { parts, schema })
    }
}

fn send_tables(stored: &StoredSendTables) -> SendTables {
    SendTables {
        serializers: dependency_order(stored)
            .into_iter()
            .map(|serializer| SerializerDefinition {
                name: serializer.name.clone(),
                version: serializer.version,
                fields: serializer.fields.iter().map(field_definition).collect(),
            })
            .collect(),
        coordinate_parameters: stored
            .coordinate_settings
            .map(|settings| CoordinateParameters {
                coordinate_integer_bits: Some(settings.coordinate_integer_bits),
                coordinate_fractional_bits: Some(settings.coordinate_fractional_bits),
                normal_fractional_bits: Some(settings.normal_fractional_bits),
                angle_bits: Some(settings.angle_bits),
            }),
    }
}

fn field_definition(field: &StoredSerializerField) -> FieldDefinition {
    let reference = |reference: &soular_definitions::SerializerReference| SerializerReference {
        name: reference.name.clone(),
        version: reference.version,
    };
    FieldDefinition {
        name: field.name.clone(),
        field_type: field.field_type.clone(),
        send_node: field.send_node.clone(),
        serializer: field.serializer.as_ref().map(reference),
        polymorphic_types: field.polymorphic_types.iter().map(reference).collect(),
        encoder: field.encoder.clone(),
        value_serializer: field.value_serializer.clone(),
        width_bits: field.width_bits,
        low: field.low,
        high: field.high,
        encode_flags: field.encode_flags,
    }
}

fn decoder_alias(alias: &QuantizedFloatAlias) -> DecoderAlias {
    DecoderAlias {
        name: alias.name.clone(),
        width_bits: Some(alias.width_bits),
        low: Some(alias.low),
        high: Some(alias.high),
        encode_flags: Some(alias.encode_flags),
    }
}

fn dependency_order(stored: &StoredSendTables) -> Vec<&StoredSerializer> {
    let by_reference: BTreeMap<(&str, i32), &StoredSerializer> = stored
        .serializers
        .iter()
        .map(|serializer| ((serializer.name.as_str(), serializer.version), serializer))
        .collect();
    let mut ordered = Vec::with_capacity(stored.serializers.len());
    let mut visited = BTreeSet::new();
    for serializer in &stored.serializers {
        visit_serializer(serializer, &by_reference, &mut visited, &mut ordered);
    }
    ordered
}

fn visit_serializer<'schema>(
    serializer: &'schema StoredSerializer,
    by_reference: &BTreeMap<(&str, i32), &'schema StoredSerializer>,
    visited: &mut BTreeSet<(&'schema str, i32)>,
    ordered: &mut Vec<&'schema StoredSerializer>,
) {
    if !visited.insert((serializer.name.as_str(), serializer.version)) {
        return;
    }
    for field in &serializer.fields {
        for reference in field.serializer.iter().chain(&field.polymorphic_types) {
            if let Some(nested) = by_reference.get(&(reference.name.as_str(), reference.version)) {
                visit_serializer(nested, by_reference, visited, ordered);
            }
        }
    }
    ordered.push(serializer);
}
