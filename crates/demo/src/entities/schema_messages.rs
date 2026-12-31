use std::sync::Arc;

use soular_container::CommandKind;
use soular_entities::{
    CoordinateParameters, Entities, EntityOptions, FieldDefinition, ReferenceKind, Schema,
    SchemaError, SendTables, SerializerDefinition, SerializerReference, ServerSettings,
};
use soular_ids::Tick;
use soular_protos::{
    CDemoClassInfo, CDemoSendTables, CsvcMsgFlattenedSerializer, ProtoFlattenedSerializerFieldT,
    decode_length_delimited,
};
use soular_string_tables::StringTables;

use crate::DemoError;
use crate::decode::decode_frame;

/// Builds the entities of a new schema, with the instance baselines the string tables hold.
pub fn entities_from_schema_frames(
    options: &EntityOptions,
    send_tables: Option<&[u8]>,
    class_info: Option<&[u8]>,
    server_settings: Option<&ServerSettings>,
    string_tables: &StringTables,
    tick: Tick,
) -> Result<Entities, DemoError> {
    let (Some(send_tables), Some(class_info), Some(server_settings)) =
        (send_tables, class_info, server_settings)
    else {
        return Err(DemoError::MissingSchema { tick });
    };
    let schema = decode_schema(send_tables, class_info, server_settings.clone(), tick)?;
    let mut entities = Entities::new(Arc::new(schema), options.clone())
        .map_err(|source| DemoError::Entity { tick, source })?;
    for (class_id, baseline) in string_tables.instance_baselines() {
        entities.set_instance_baseline(class_id, Some(Arc::from(baseline)));
    }
    Ok(entities)
}

pub(crate) fn decode_schema(
    send_tables: &[u8],
    class_info: &[u8],
    settings: ServerSettings,
    tick: Tick,
) -> Result<Schema, DemoError> {
    let schema_error = |source: SchemaError| DemoError::Entity {
        tick,
        source: source.into(),
    };
    let send_tables_message: CDemoSendTables =
        decode_frame(CommandKind::SendTables, tick, send_tables)?;
    let flattened = decode_length_delimited::<CsvcMsgFlattenedSerializer>(
        &send_tables_message.data.unwrap_or_default(),
    )
    .map_err(|source| DemoError::Decode {
        kind: CommandKind::SendTables,
        tick,
        source,
    })?;
    let send_tables = send_tables_of(&flattened).map_err(schema_error)?;
    let class_names = class_names_of(decode_frame(CommandKind::ClassInfo, tick, class_info)?)
        .map_err(schema_error)?;
    Schema::build(send_tables, class_names, settings).map_err(schema_error)
}

fn send_tables_of(flattened: &CsvcMsgFlattenedSerializer) -> Result<SendTables, SchemaError> {
    let symbol = |index: Option<i32>| -> Result<Option<String>, SchemaError> {
        index
            .map(|index| {
                usize::try_from(index)
                    .ok()
                    .and_then(|index| flattened.symbols.get(index))
                    .cloned()
                    .ok_or_else(|| SchemaError::ReferencePastEnd {
                        kind: ReferenceKind::Symbol,
                        raw_index: i64::from(index),
                    })
            })
            .transpose()
    };
    let mut serializers = Vec::with_capacity(flattened.serializers.len());
    for serializer in &flattened.serializers {
        let fields = serializer
            .fields_index
            .iter()
            .map(|&index| {
                let field = usize::try_from(index)
                    .ok()
                    .and_then(|index| flattened.fields.get(index))
                    .ok_or_else(|| SchemaError::ReferencePastEnd {
                        kind: ReferenceKind::Field,
                        raw_index: i64::from(index),
                    })?;
                field_definition(field, &symbol)
            })
            .collect::<Result<Vec<_>, _>>()?;
        serializers.push(SerializerDefinition {
            name: symbol(serializer.serializer_name_sym)?.unwrap_or_default(),
            version: serializer.serializer_version.unwrap_or_default(),
            fields,
        });
    }
    Ok(SendTables {
        serializers,
        coordinate_parameters: flattened.coord_size_params.as_ref().map(|parameters| {
            CoordinateParameters {
                coordinate_integer_bits: parameters.coord_integer_bits,
                coordinate_fractional_bits: parameters.coord_fractional_bits,
                normal_fractional_bits: parameters.normal_fractional_bits,
                angle_bits: parameters.angle_bits,
            }
        }),
    })
}

fn field_definition(
    field: &ProtoFlattenedSerializerFieldT,
    symbol: &impl Fn(Option<i32>) -> Result<Option<String>, SchemaError>,
) -> Result<FieldDefinition, SchemaError> {
    let serializer = symbol(field.field_serializer_name_sym)?.map(|name| SerializerReference {
        name,
        version: field.field_serializer_version.unwrap_or_default(),
    });
    let polymorphic_types = field
        .polymorphic_types
        .iter()
        .map(|polymorphic_type| {
            Ok(SerializerReference {
                name: symbol(polymorphic_type.polymorphic_field_serializer_name_sym)?
                    .unwrap_or_default(),
                version: polymorphic_type
                    .polymorphic_field_serializer_version
                    .unwrap_or_default(),
            })
        })
        .collect::<Result<Vec<_>, SchemaError>>()?;
    Ok(FieldDefinition {
        name: symbol(field.var_name_sym)?.unwrap_or_default(),
        field_type: symbol(field.var_type_sym)?.unwrap_or_default(),
        send_node: symbol(field.send_node_sym)?.filter(|send_node| !send_node.is_empty()),
        serializer,
        polymorphic_types,
        encoder: symbol(field.var_encoder_sym)?,
        value_serializer: symbol(field.var_serializer_sym)?,
        width_bits: field.bit_count,
        low: field.low_value,
        high: field.high_value,
        encode_flags: field.encode_flags,
    })
}

fn class_names_of(class_info: CDemoClassInfo) -> Result<Vec<String>, SchemaError> {
    let mut names: Vec<Option<String>> = vec![None; class_info.classes.len()];
    let class_count = names.len();
    for class_definition in class_info.classes {
        let raw_class_id = class_definition.class_id.unwrap_or(-1);
        let name = usize::try_from(raw_class_id)
            .ok()
            .and_then(|position| names.get_mut(position))
            .ok_or_else(|| SchemaError::ClassIdPastEnd {
                raw_class_id: i64::from(raw_class_id),
                class_count,
            })?;
        if name.is_some() {
            return Err(SchemaError::DuplicateClassId {
                raw_class_id: i64::from(raw_class_id),
            });
        }
        *name = Some(class_definition.network_name.unwrap_or_default());
    }
    Ok(names.into_iter().flatten().collect())
}

#[cfg(test)]
mod tests {
    use proptest::collection::vec;
    use proptest::prelude::*;

    use super::*;

    proptest! {
        #[test]
        fn random_schema_bytes_never_panic(
            send_tables in vec(any::<u8>(), 0..256),
            class_info in vec(any::<u8>(), 0..64),
        ) {
            let _ = decode_schema(&send_tables, &class_info, ServerSettings::default(), Tick::Signon);
        }
    }
}
