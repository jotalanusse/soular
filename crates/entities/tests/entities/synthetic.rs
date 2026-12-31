mod entries;
mod fields;
mod fingerprints;
mod lifecycle;
mod limits;
mod observer;
mod payload;
mod polymorphism;
mod robustness;

use std::sync::Arc;

use proptest::collection::vec;
use proptest::prelude::*;
use prost::Message;
use soular_bitstream::BitError;
use soular_entities::{
    DecodeMode, Entities, EntityChangeKind, EntityError, EntityLimitKind, EntityLimits,
    EntityOptions, FieldDefinition as SentField, FieldPathProblem, FieldProblem, FieldStorage,
    FieldValue, FieldWriteProblem, PreviousValues, Schema, SchemaError, SchemaLimitKind,
    SerializerDefinition, SerializerId, SerializerReference, ServerSettings,
};
use soular_ids::{ClassId, EntityHandle, EntityIndex, EntitySerial};
use soular_protos::CsvcMsgPacketEntities;
use soular_test_support::field_path_codes::{
    FINISH, NATIVE_OPERATIONS, PLUS_FOUR, PLUS_ONE, PLUS_TWO, POP_ALL_BUT_ONE_PLUS_ONE,
    PUSH_ONE_LEFT_DELTA_N_RIGHT_NON_ZERO_PACK_6_BITS, PUSH_ONE_LEFT_DELTA_ZERO_RIGHT_ZERO,
    PUSH_TWO_LEFT_DELTA_ZERO,
};
use soular_test_support::{BitWriter, TestResult, push_uvarint};

use crate::packet::EntityPacket;

const CLASS_NAME: &str = "CTestEntity";
const NESTED_CLASS_NAME: &str = "CTestNested";
const POLYMORPHIC_CLASS_NAME: &str = "CTestPolymorphic";
const HOLDER_CLASS_NAME: &str = "CTestHolder";

#[derive(Debug, Clone, Default)]
struct FieldDefinition<'text> {
    name: &'text str,
    field_type: &'text str,
    encoder: Option<&'text str>,
    width_bits: Option<i32>,
    serializer_name: Option<&'text str>,
    polymorphic_serializer_names: &'text [&'text str],
}

#[derive(Debug, Default)]
struct SendTables(soular_entities::SendTables);

impl SendTables {
    fn serializer(&mut self, name: &str, fields: &[FieldDefinition<'_>]) {
        let reference = |name: &str| SerializerReference {
            name: name.to_owned(),
            version: 0,
        };
        self.0.serializers.push(SerializerDefinition {
            name: name.to_owned(),
            version: 0,
            fields: fields
                .iter()
                .map(|definition| SentField {
                    name: definition.name.to_owned(),
                    field_type: definition.field_type.to_owned(),
                    send_node: None,
                    serializer: definition.serializer_name.map(reference),
                    polymorphic_types: definition
                        .polymorphic_serializer_names
                        .iter()
                        .map(|name| reference(name))
                        .collect(),
                    encoder: definition.encoder.map(str::to_owned),
                    value_serializer: None,
                    width_bits: definition.width_bits,
                    low: None,
                    high: None,
                    encode_flags: None,
                })
                .collect(),
        });
    }

    fn schema(&self, class_names: &[&str]) -> Result<Arc<Schema>, SchemaError> {
        let settings = ServerSettings {
            class_count: Some(class_names.len()),
            ..ServerSettings::default()
        };
        Ok(Arc::new(Schema::build(
            self.0.clone(),
            class_names.iter().map(|name| (*name).to_owned()).collect(),
            settings,
        )?))
    }
}

fn value_field<'text>(name: &'text str, field_type: &'text str) -> FieldDefinition<'text> {
    FieldDefinition {
        name,
        field_type,
        ..FieldDefinition::default()
    }
}

fn pointer_field<'text>(name: &'text str, serializer_name: &'text str) -> FieldDefinition<'text> {
    FieldDefinition {
        name,
        field_type: serializer_name,
        serializer_name: Some(serializer_name),
        ..FieldDefinition::default()
    }
}

fn flat_schema() -> Result<Arc<Schema>, SchemaError> {
    let mut send_tables = SendTables::default();
    send_tables.serializer(
        CLASS_NAME,
        &[
            value_field("m_iHealth", "int32"),
            FieldDefinition {
                width_bits: Some(32),
                ..value_field("m_flSpeed", "float32")
            },
            FieldDefinition {
                encoder: Some("fixed8"),
                ..value_field("m_nMode", "uint8")
            },
            value_field("m_vecTargets", "CNetworkUtlVectorBase< uint32 >"),
            value_field("m_szName", "CUtlString"),
        ],
    );
    send_tables.schema(&[CLASS_NAME])
}

fn nested_send_tables() -> SendTables {
    let mut send_tables = SendTables::default();
    send_tables.serializer(
        "CInner",
        &[value_field("m_nA", "int32"), value_field("m_nB", "uint32")],
    );
    send_tables.serializer("CItem", &[value_field("m_nId", "uint32")]);
    send_tables.serializer(
        NESTED_CLASS_NAME,
        &[
            value_field("m_iHealth", "int32"),
            pointer_field("m_pInner", "CInner"),
            value_field("m_aSlots", "uint32[3]"),
            FieldDefinition {
                serializer_name: Some("CItem"),
                ..value_field("m_vecItems", "CUtlVectorEmbeddedNetworkVar< CItem >")
            },
        ],
    );
    send_tables
}

fn nested_schema() -> Result<Arc<Schema>, SchemaError> {
    nested_send_tables().schema(&[NESTED_CLASS_NAME])
}

fn entities_for(schema: Arc<Schema>, options: EntityOptions) -> Result<Entities, EntityError> {
    let mut entities = Entities::new(schema, options)?;
    let mut empty_baseline = BitWriter::new();
    empty_baseline.write_code(FINISH);
    entities.set_instance_baseline(ClassId(0), Some(Arc::from(empty_baseline.into_bytes())));
    Ok(entities)
}

fn entities_with(options: EntityOptions) -> Result<Entities, EntityError> {
    entities_for(flat_schema()?, options)
}

fn entities() -> Result<Entities, EntityError> {
    entities_with(EntityOptions::default())
}

fn first_field_values() -> BitWriter {
    let mut fields = BitWriter::new();
    fields
        .write_code(PLUS_ONE)
        .write_code(PLUS_ONE)
        .write_code(PLUS_ONE)
        .write_code(PLUS_ONE)
        .write_code(FINISH);
    fields
        .write_signed_varint(15)
        .write_bits(f32::to_bits(2.5).into(), 32)
        .write_bits(200, 8)
        .write_uvarint(2);
    fields
}

fn entities_with_created_entity() -> Result<Entities, EntityError> {
    let mut entities = entities()?;
    entities.apply(&EntityPacket::new().create(5, &first_field_values()).body())?;
    Ok(entities)
}

fn random_packet(entry_count: i32, entity_data: Vec<u8>, payload_sizes_bits: &[u16]) -> Vec<u8> {
    let mut payload_sizes = Vec::new();
    for payload_size_bits in payload_sizes_bits {
        push_uvarint(&mut payload_sizes, u64::from(*payload_size_bits));
    }
    CsvcMsgPacketEntities {
        updated_entries: Some(entry_count),
        legacy_is_delta: Some(true),
        entity_data: Some(entity_data),
        serialized_entities: Some(payload_sizes),
        ..CsvcMsgPacketEntities::default()
    }
    .encode_to_vec()
}

fn polymorphic_entities() -> Result<Entities, EntityError> {
    entities_for(
        polymorphic_schema().map_err(EntityError::from)?,
        EntityOptions::default(),
    )
}

fn polymorphic_schema() -> Result<Arc<Schema>, SchemaError> {
    let mut send_tables = SendTables::default();
    send_tables.serializer("CShapeA", &[value_field("m_nA", "int32")]);
    send_tables.serializer(
        "CShapeB",
        &[
            FieldDefinition {
                width_bits: Some(32),
                ..value_field("m_flB", "float32")
            },
            value_field("m_nC", "uint32"),
        ],
    );
    send_tables.serializer(
        POLYMORPHIC_CLASS_NAME,
        &[
            value_field("m_iHealth", "int32"),
            FieldDefinition {
                field_type: "CShapeA*",
                polymorphic_serializer_names: &["CShapeB"],
                ..pointer_field("m_pShape", "CShapeA")
            },
        ],
    );
    send_tables.schema(&[POLYMORPHIC_CLASS_NAME])
}

fn shape_b_values() -> BitWriter {
    let mut fields = BitWriter::new();
    fields
        .write_code(PLUS_ONE)
        .write_code(PLUS_ONE)
        .write_code(PUSH_ONE_LEFT_DELTA_ZERO_RIGHT_ZERO)
        .write_code(PLUS_ONE)
        .write_code(FINISH);
    fields
        .write_signed_varint(15)
        .write_bit(true)
        .write_ubitvar(1)
        .write_bits(f32::to_bits(2.5).into(), 32)
        .write_uvarint(7);
    fields
}

fn select_shape(selected: Option<u32>) -> BitWriter {
    let mut fields = BitWriter::new();
    fields.write_code(PLUS_TWO).write_code(FINISH);
    match selected {
        Some(selected) => fields.write_bit(true).write_ubitvar(selected),
        None => fields.write_bit(false),
    };
    fields
}
