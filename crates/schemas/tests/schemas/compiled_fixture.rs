use std::path::Path;
use std::sync::Arc;

use prost::Message;
use soular_definitions::StoredSendTables;
use soular_entities::StoragePosition;
use soular_entities::{
    Entities, EntityOptions, FieldDefinition, Schema, SendTables, SerializerDefinition,
    SerializerReference, ServerSettings,
};
use soular_ids::{ClassId, GameVersion};
use soular_protos::CsvcMsgPacketEntities;
use soular_schemas::verify::TypedValue;
use soular_schemas::{
    CTransform, Location, QAngle, Quaternion, Vector2D, Vector4D, VectorWS, ViewClass,
    ViewSetModule, location,
};
use soular_test_support::field_path_codes::{
    FINISH, PLUS_ONE, POP_ALL_BUT_ONE_PLUS_ONE, PUSH_ONE_LEFT_DELTA_ZERO_RIGHT_ZERO,
    PUSH_TWO_LEFT_DELTA_ZERO,
};
use soular_test_support::{BitWriter, TestResult, push_uvarint};

const CREATE: u64 = 2;
const UPDATE: u64 = 0;
const PUSH_ONE_LEFT_DELTA_ONE_RIGHT_NON_ZERO: &str = "11000";

const FIRST_SEND_TABLES: &str = include_str!("fixture/99901/send-tables.json");
const SECOND_SEND_TABLES: &str = include_str!("fixture/99902/send-tables.json");

fn fixture_schema(send_tables: &str) -> TestResult<Arc<Schema>> {
    let stored = StoredSendTables::from_json(Path::new("fixture/send-tables.json"), send_tables)?;
    let mut serializers = Vec::new();
    for name in ["CContractInner", "CContract"] {
        let serializer = stored
            .serializers
            .iter()
            .find(|serializer| serializer.name == name)
            .ok_or("missing fixture serializer")?;
        serializers.push(SerializerDefinition {
            name: name.to_owned(),
            version: 0,
            fields: serializer
                .fields
                .iter()
                .map(|field| FieldDefinition {
                    name: field.name.clone(),
                    field_type: field.field_type.clone(),
                    send_node: None,
                    serializer: field.serializer.as_ref().map(|nested| SerializerReference {
                        name: nested.name.clone(),
                        version: nested.version,
                    }),
                    polymorphic_types: Vec::new(),
                    encoder: field.encoder.clone(),
                    value_serializer: field.value_serializer.clone(),
                    width_bits: field.width_bits,
                    low: field.low,
                    high: field.high,
                    encode_flags: field.encode_flags,
                })
                .collect(),
        });
    }
    Ok(Arc::new(Schema::build(
        SendTables {
            serializers,
            coordinate_parameters: None,
        },
        stored.classes,
        ServerSettings {
            class_count: Some(1),
            ..ServerSettings::default()
        },
    )?))
}

fn packet(fields: &BitWriter, operation: u64) -> Vec<u8> {
    let mut data = BitWriter::new();
    data.write_ubitvar(0).write_bits(operation, 2);
    if operation == CREATE {
        data.write_bits(0, 1).write_bits(42, 17).write_uvarint(0);
    }
    data.append_writer(fields);
    let mut sizes = Vec::new();
    push_uvarint(&mut sizes, fields.size_bits() as u64);
    CsvcMsgPacketEntities {
        updated_entries: Some(1),
        legacy_is_delta: Some(true),
        entity_data: Some(data.into_bytes()),
        serialized_entities: Some(sizes),
        ..CsvcMsgPacketEntities::default()
    }
    .encode_to_vec()
}

fn literal_fields(revision: Option<i64>) -> BitWriter {
    let mut fields = BitWriter::new();
    for _ in 0..6 {
        fields.write_code(PLUS_ONE);
    }
    fields
        .write_code(PUSH_ONE_LEFT_DELTA_ONE_RIGHT_NON_ZERO)
        .write_ubitvar_field_path(0)
        .write_code(PLUS_ONE)
        .write_code(POP_ALL_BUT_ONE_PLUS_ONE)
        .write_code(PUSH_ONE_LEFT_DELTA_ZERO_RIGHT_ZERO)
        .write_code(PLUS_ONE)
        .write_code(POP_ALL_BUT_ONE_PLUS_ONE)
        .write_code(PUSH_ONE_LEFT_DELTA_ZERO_RIGHT_ZERO)
        .write_code(PLUS_ONE)
        .write_code(POP_ALL_BUT_ONE_PLUS_ONE)
        .write_code(PUSH_TWO_LEFT_DELTA_ZERO)
        .write_ubitvar_field_path(0)
        .write_ubitvar_field_path(0)
        .write_code(POP_ALL_BUT_ONE_PLUS_ONE);
    for _ in 0..7 {
        fields.write_code(PLUS_ONE);
    }
    fields
        .write_code(PUSH_ONE_LEFT_DELTA_ZERO_RIGHT_ZERO)
        .write_code(POP_ALL_BUT_ONE_PLUS_ONE);
    if revision.is_some() {
        fields.write_code(PLUS_ONE);
    }
    fields
        .write_code(FINISH)
        .write_signed_varint(-7)
        .write_uvarint(65530)
        .write_bits(u64::from(1.5_f32.to_bits()), 32)
        .write_bit(true);
    for component in [2.0_f32, -3.0, 4.5] {
        fields.write_bits(u64::from(component.to_bits()), 32);
    }
    fields
        .write_bytes(b"\xffhi\0")
        .write_signed_varint(-100)
        .write_signed_varint(200)
        .write_uvarint(2)
        .write_signed_varint(-300)
        .write_signed_varint(400)
        .write_bit(true)
        .write_signed_varint(501)
        .write_bytes(b"inner\0")
        .write_uvarint(1)
        .write_signed_varint(-601)
        .write_uvarint(0x1234)
        .write_uvarint(0x1234_5678)
        .write_uvarint(0x9876_5432)
        .write_uvarint(65535)
        .write_signed_varint(-17)
        .write_bits(u64::from(9.5_f32.to_bits()), 32)
        .write_uvarint(0x1234_5678_9abc_def0)
        .write_uvarint(1)
        .write_uvarint(0x5678)
        .write_signed_varint(-5);
    if let Some(revision) = revision {
        fields.write_signed_varint(revision);
    }
    fields
}

#[test]
fn compiled_accessors_read_literal_scalars_wrappers_collections_and_nested_values() -> TestResult {
    let schema = fixture_schema(FIRST_SEND_TABLES)?;
    assert_eq!(schema.layout_fingerprint(), crate::v99901::Module::LAYOUT);
    let family = <crate::shared::family::CContract as soular_schemas::Family>::INDEX;
    assert!(soular_schemas::is_family_member(
        crate::v99901::Module::TABLES,
        crate::v99901::Module::FAMILY_TABLE,
        family,
        ClassId(0)
    ));
    assert!(!soular_schemas::is_family_member(
        crate::v99901::Module::TABLES,
        crate::v99901::Module::FAMILY_TABLE,
        family,
        ClassId(1)
    ));
    let mut entities = Entities::new(schema, EntityOptions::default())?;
    let mut empty = BitWriter::new();
    empty.write_code(FINISH);
    entities.set_instance_baseline(ClassId(0), Some(Arc::from(empty.as_bytes())));
    entities.apply(&packet(&empty, CREATE))?;
    let entity = entities.iter().next().ok_or("fixture entity is missing")?;
    let view = crate::v99901::CContract::from_entity(entity).ok_or("fixture view is missing")?;
    assert!(crate::v99901::any::CContract::from_entity(entity).is_some());
    assert!(crate::v99901::any::CContractBase::from_entity(entity).is_some());
    assert!(view.m_pNested().is_none());
    assert!(view.m_vecValues().is_empty());
    entities.apply(&packet(&literal_fields(None), UPDATE))?;
    let entity = entities.iter().next().ok_or("fixture entity is missing")?;
    let view = crate::v99901::CContract::from_entity(entity).ok_or("fixture view is missing")?;
    assert_eq!(view.m_iSigned(), -7);
    assert_eq!(view.m_iUnsigned(), 65530);
    assert_eq!(view.m_flValue().to_bits(), 1.5_f32.to_bits());
    assert!(view.m_bFlag());
    let position = view.m_vecPosition();
    assert_eq!([position.x, position.y, position.z], [2.0, -3.0, 4.5]);
    assert_eq!(view.m_sText().0, b"\xffhi");
    assert_eq!(view.m_sText().to_str(), None);
    assert_eq!(view.m_nValues().iter().collect::<Vec<_>>(), [-100, 200]);
    assert_eq!(view.m_nValues().get(2), None);
    assert_eq!(view.m_vecValues().iter().collect::<Vec<_>>(), [-300, 400]);
    assert_eq!(view.m_vecValues().get(2), None);
    let nested = view.m_pNested().ok_or("nested view is missing")?;
    assert_eq!(nested.m_value(), 501);
    assert_eq!(nested.m_name().0, b"inner");
    let element = view
        .m_vecNested()
        .get(0)
        .ok_or("nested element is missing")?;
    assert_eq!(element.m_value(), -601);
    assert_eq!(element.m_name().0, b"");
    assert_eq!(view.m_hTarget().handle.0, 0x1234);
    assert_eq!(view.m_color().0, 0x1234_5678);
    assert_eq!(view.m_token().0, 0x9876_5432);
    assert_eq!(
        view.m_mode(),
        crate::fixture_types::v99901::CMsgLaneColor::Invalid
    );
    assert_eq!(view.m_tick().0, -17);
    assert_eq!(view.m_time().0.to_bits(), 9.5_f32.to_bits());
    assert_eq!(view.m_resource().resource_id, 0x1234_5678_9abc_def0);
    let targets: Vec<u32> = view
        .m_vecTargets()
        .iter()
        .map(|target| target.handle.0)
        .collect();
    assert_eq!(targets, [0x5678]);
    assert_eq!(view.m_index().0, -5);
    Ok(())
}

#[test]
fn the_second_view_set_reads_its_own_block_of_the_class() -> TestResult {
    let schema = fixture_schema(SECOND_SEND_TABLES)?;
    assert_eq!(schema.layout_fingerprint(), crate::v99902::Module::LAYOUT);
    let mut entities = Entities::new(schema, EntityOptions::default())?;
    let mut empty = BitWriter::new();
    empty.write_code(FINISH);
    entities.set_instance_baseline(ClassId(0), Some(Arc::from(empty.as_bytes())));
    entities.apply(&packet(&empty, CREATE))?;
    entities.apply(&packet(&literal_fields(Some(3)), UPDATE))?;
    let entity = entities.iter().next().ok_or("fixture entity is missing")?;
    assert!(crate::v99901::CContract::from_entity(entity).is_none());
    let view = crate::v99902::CContract::from_entity(entity).ok_or("fixture view is missing")?;
    assert_eq!(view.m_iRevision(), 3);
    assert_eq!(view.m_iSigned(), -7);
    assert!(view.m_bFlag());
    assert_eq!(view.m_index().0, -5);
    assert_eq!(
        crate::ViewSet::from_game_version(GameVersion(99_902)),
        Some(crate::ViewSet::V99902)
    );
    Ok(())
}

fn first_fixture_entities() -> TestResult<Entities> {
    let mut entities = Entities::new(fixture_schema(FIRST_SEND_TABLES)?, EntityOptions::default())?;
    let mut empty = BitWriter::new();
    empty.write_code(FINISH);
    entities.set_instance_baseline(ClassId(0), Some(Arc::from(empty.as_bytes())));
    entities.apply(&packet(&empty, CREATE))?;
    entities.apply(&packet(&literal_fields(None), UPDATE))?;
    Ok(entities)
}

fn stored_at(word_index: u32, blob_index: u32, vector_index: u32) -> Location {
    Location {
        position: StoragePosition::new(word_index, blob_index, vector_index),
        presence_word_index: 0,
    }
}

#[test]
fn the_tables_locate_each_field_where_the_schema_stores_it() {
    let first_row = <crate::v99901::classes::CContract as ViewClass>::ROW;
    let second_row = <crate::v99902::classes::CContract as ViewClass>::ROW;
    let pointer = Location {
        position: StoragePosition::new(10, 1, 1),
        presence_word_index: 9,
    };
    for (row, column, field_name, expected) in [
        (first_row, 0, "m_bFlag", stored_at(3, 0, 0)),
        (first_row, 4, "m_iSigned", stored_at(0, 0, 0)),
        (first_row, 6, "m_index", stored_at(18, 0, 0)),
        (first_row, 8, "m_nValues", stored_at(7, 1, 0)),
        (first_row, 9, "m_pNested", pointer),
        (first_row, 11, "m_sText", stored_at(0, 0, 0)),
        (first_row, 15, "m_vecNested", stored_at(0, 0, 1)),
        (first_row, 17, "m_vecTargets", stored_at(0, 0, 2)),
        (second_row, 4, "m_iRevision", stored_at(19, 0, 0)),
        (second_row, 5, "m_iSigned", stored_at(0, 0, 0)),
    ] {
        assert_eq!(
            location(crate::TABLES, row, column),
            expected,
            "{field_name}"
        );
    }
}

#[test]
fn the_verify_tables_read_the_fixture_state_as_it_was_sent() -> TestResult {
    let entities = first_fixture_entities()?;
    let entity = entities.iter().next().ok_or("fixture entity is missing")?;
    let values = crate::ViewSet::V99901
        .verify_tables()
        .ok_or("no verify tables")?
        .values(entity)
        .ok_or("no fixture values")?;
    let integer = |value: i128, width_bits: u32| TypedValue::Integer {
        value,
        width_bits,
        is_wrapping: false,
    };
    let floats = |floats: [f32; 3]| TypedValue::Floats(floats.map(f32::to_bits).to_vec());
    let expected: Vec<(Vec<u16>, TypedValue<'_>)> = vec![
        (vec![0], integer(-7, 8)),
        (vec![1], integer(65530, 16)),
        (vec![2], TypedValue::Float(1.5_f32.to_bits())),
        (vec![3], TypedValue::Bool(true)),
        (vec![4], floats([2.0, -3.0, 4.5])),
        (vec![5], TypedValue::Bytes(b"\xffhi")),
        (vec![6, 0], integer(-100, 32)),
        (vec![6, 1], integer(200, 32)),
        (vec![7], TypedValue::ElementCount(2)),
        (vec![7, 0], integer(-300, 32)),
        (vec![7, 1], integer(400, 32)),
        (vec![8], TypedValue::Presence(true)),
        (vec![8, 0], integer(501, 32)),
        (vec![8, 1], TypedValue::Bytes(b"inner")),
        (vec![9], TypedValue::ElementCount(1)),
        (vec![9, 0, 0], integer(-601, 32)),
        (vec![9, 0, 1], TypedValue::Bytes(b"")),
        (vec![10], integer(0x1234, 32)),
        (vec![11], integer(0x1234_5678, 32)),
        (vec![12], integer(0x9876_5432, 32)),
        (
            vec![13],
            TypedValue::Integer {
                value: 65535,
                width_bits: 16,
                is_wrapping: true,
            },
        ),
        (vec![14], integer(-17, 32)),
        (vec![15], TypedValue::Float(9.5_f32.to_bits())),
        (vec![16], integer(0x1234_5678_9abc_def0, 64)),
        (vec![17], TypedValue::ElementCount(1)),
        (vec![17, 0], integer(0x5678, 32)),
        (vec![18], integer(-5, 32)),
    ];
    assert_eq!(values, expected);
    Ok(())
}

#[test]
fn math_constructors_preserve_each_named_component_in_wire_order() {
    let vector = VectorWS::from_floats([1.0, 2.0, 3.0]);
    assert_eq!([vector.x, vector.y, vector.z], [1.0, 2.0, 3.0]);
    let vector = Vector2D::from_floats([4.0, 5.0]);
    assert_eq!([vector.x, vector.y], [4.0, 5.0]);
    let vector = Vector4D::from_floats([6.0, 7.0, 8.0, 9.0]);
    assert_eq!(
        [vector.x, vector.y, vector.z, vector.w],
        [6.0, 7.0, 8.0, 9.0]
    );
    let rotation = Quaternion::from_floats([10.0, 11.0, 12.0, 13.0]);
    assert_eq!(
        [rotation.x, rotation.y, rotation.z, rotation.w],
        [10.0, 11.0, 12.0, 13.0]
    );
    let angles = QAngle::from_floats([14.0, 15.0, 16.0]);
    assert_eq!([angles.pitch, angles.yaw, angles.roll], [14.0, 15.0, 16.0]);
    let transform = CTransform::from_floats([17.0, 18.0, 19.0, 20.0, 21.0, 22.0]);
    assert_eq!(
        [
            transform.m_vPosition.x,
            transform.m_vPosition.y,
            transform.m_vPosition.z
        ],
        [17.0, 18.0, 19.0]
    );
    assert_eq!(
        [
            transform.m_orientation.pitch,
            transform.m_orientation.yaw,
            transform.m_orientation.roll
        ],
        [20.0, 21.0, 22.0]
    );
}
