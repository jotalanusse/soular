use prost_types::field_descriptor_proto::{Label, Type};
use soular_protobuf::MAX_NESTING_DEPTH;
use soular_protos::{
    FieldLayout, FieldObservation, FieldObserver, MessageFields, MessageLayout, ValueRef,
};
use soular_test_support::{TestResult, push_uvarint};

use super::Schema;
use super::compare::compare;
use super::imported_schemas;
use super::reference::{Counts, parse, wire_type};
use super::sweep::{append, qualify, required};

static PROBE_GROUP: MessageLayout = MessageLayout {
    name: "ProbeGroup",
    fields: &[FieldLayout {
        number: 1,
        name: "value",
        kind: soular_protos::ProtobufFieldKind::Uint32,
        cardinality: soular_protos::FieldCardinality::Optional,
        oneof_index: None,
    }],
    is_map_entry: false,
    has_required_fields: false,
};

static PROBE_KINDS: MessageLayout = MessageLayout {
    name: "ProbeWireKinds",
    fields: &[
        FieldLayout {
            number: 1,
            name: "fixed_signed_32",
            kind: soular_protos::ProtobufFieldKind::Sfixed32,
            cardinality: soular_protos::FieldCardinality::Optional,
            oneof_index: None,
        },
        FieldLayout {
            number: 2,
            name: "fixed_signed_64",
            kind: soular_protos::ProtobufFieldKind::Sfixed64,
            cardinality: soular_protos::FieldCardinality::Optional,
            oneof_index: None,
        },
        FieldLayout {
            number: 3,
            name: "zigzag_64",
            kind: soular_protos::ProtobufFieldKind::Sint64,
            cardinality: soular_protos::FieldCardinality::Optional,
            oneof_index: None,
        },
        FieldLayout {
            number: 4,
            name: "group",
            kind: soular_protos::ProtobufFieldKind::Group(&PROBE_GROUP),
            cardinality: soular_protos::FieldCardinality::Optional,
            oneof_index: None,
        },
    ],
    is_map_entry: false,
    has_required_fields: false,
};

struct SignednessMutant<'value> {
    actual: &'value dyn MessageFields,
    number: u32,
}

impl MessageFields for SignednessMutant<'_> {
    fn layout(&self) -> &'static MessageLayout {
        self.actual.layout()
    }
    fn observe_fields(&self, observer: &mut dyn FieldObserver) {
        struct Mutate<'observer> {
            observer: &'observer mut dyn FieldObserver,
            number: u32,
        }
        impl FieldObserver for Mutate<'_> {
            fn observe(&mut self, field: &'static FieldLayout, value: FieldObservation<'_>) {
                let value = match value {
                    FieldObservation::Present(ValueRef::Uint32(value))
                        if field.number == self.number =>
                    {
                        FieldObservation::Present(ValueRef::Int32(value.cast_signed()))
                    }
                    value @ (FieldObservation::Absent
                    | FieldObservation::Present(_)
                    | FieldObservation::Repeated(_)
                    | FieldObservation::Map(_)) => value,
                };
                self.observer.observe(field, value);
            }
        }
        self.actual.observe_fields(&mut Mutate {
            observer,
            number: self.number,
        });
    }
}

struct AssociationMutant<'value> {
    actual: &'value dyn MessageFields,
}

impl MessageFields for AssociationMutant<'_> {
    fn layout(&self) -> &'static MessageLayout {
        self.actual.layout()
    }
    fn observe_fields(&self, observer: &mut dyn FieldObserver) {
        struct Mutate<'observer>(&'observer mut dyn FieldObserver);
        impl FieldObserver for Mutate<'_> {
            fn observe(&mut self, field: &'static FieldLayout, value: FieldObservation<'_>) {
                let value = match field.number {
                    1 => FieldObservation::Present(ValueRef::Float32Bits(0x4000_0000)),
                    2 => FieldObservation::Present(ValueRef::Float32Bits(0x3f80_0000)),
                    _ => value,
                };
                self.0.observe(field, value);
            }
        }
        self.actual.observe_fields(&mut Mutate(observer));
    }
}

#[derive(Clone, PartialEq, prost::Message)]
struct ProbeWireKinds {
    #[prost(sfixed32, optional, tag = "1")]
    fixed_signed_32: Option<i32>,
    #[prost(sfixed64, optional, tag = "2")]
    fixed_signed_64: Option<i64>,
    #[prost(sint64, optional, tag = "3")]
    zigzag_64: Option<i64>,
    #[prost(group, optional, tag = "4")]
    group: Option<ProbeGroup>,
}

impl soular_protos::ProtobufMessage for ProbeWireKinds {
    fn message_layout() -> &'static MessageLayout {
        &PROBE_KINDS
    }
    fn observe_fields(&self, observer: &mut dyn FieldObserver) {
        observer.observe(
            &PROBE_KINDS.fields[0],
            self.fixed_signed_32
                .map_or(FieldObservation::Absent, |value| {
                    FieldObservation::Present(ValueRef::Int32(value))
                }),
        );
        observer.observe(
            &PROBE_KINDS.fields[1],
            self.fixed_signed_64
                .map_or(FieldObservation::Absent, |value| {
                    FieldObservation::Present(ValueRef::Int64(value))
                }),
        );
        observer.observe(
            &PROBE_KINDS.fields[2],
            self.zigzag_64.map_or(FieldObservation::Absent, |value| {
                FieldObservation::Present(ValueRef::Int64(value))
            }),
        );
        observer.observe(
            &PROBE_KINDS.fields[3],
            self.group
                .as_ref()
                .map_or(FieldObservation::Absent, |value| {
                    FieldObservation::Present(ValueRef::Message(value))
                }),
        );
    }
}

#[derive(Clone, PartialEq, prost::Message)]
struct ProbeGroup {
    #[prost(uint32, optional, tag = "1")]
    value: Option<u32>,
}

impl MessageFields for ProbeGroup {
    fn layout(&self) -> &'static MessageLayout {
        &PROBE_GROUP
    }
    fn observe_fields(&self, observer: &mut dyn FieldObserver) {
        observer.observe(
            &PROBE_GROUP.fields[0],
            self.value.map_or(FieldObservation::Absent, |value| {
                FieldObservation::Present(ValueRef::Uint32(value))
            }),
        );
    }
}

#[derive(Default)]
struct ControlCounts {
    mixed_packing: usize,
    unknown_enum_values: usize,
    duplicate_map_keys: usize,
}

#[test]
fn literal_values_keep_unknown_fields_nonminimal_varints_and_exact_float_bits() -> TestResult {
    for (set, schema) in imported_schemas()? {
        let message = set
            .message_type("CMsgVector")
            .ok_or("missing vector type")?;
        let node = schema.node("CMsgVector")?;
        let bytes = [
            13, 0, 0, 0, 128, 21, 69, 35, 193, 127, 29, 1, 0, 0, 0, 160, 6, 129, 0,
        ];
        let mut counts = Counts::default();
        let expected = parse(&bytes, node, &schema, &mut counts)?;
        let actual = message.decode(&bytes)?;
        compare(&schema, node, &expected, actual.as_ref(), &mut counts)?;
        assert_eq!(counts.negative_zero, 1);
        assert_eq!(counts.nonfinite, 1);
        assert_eq!(counts.unknown, 1);
        let mut changed = bytes;
        changed[4] = 0;
        let actual = message.decode(&changed)?;
        assert!(
            compare(
                &schema,
                node,
                &expected,
                actual.as_ref(),
                &mut Counts::default()
            )
            .is_err()
        );
        let mut changed = bytes;
        changed[0] = 21;
        changed[5] = 13;
        let actual = message.decode(&changed)?;
        assert!(
            compare(
                &schema,
                node,
                &expected,
                actual.as_ref(),
                &mut Counts::default()
            )
            .is_err()
        );
    }
    Ok(())
}

#[test]
fn malformed_wire_and_bounded_unknown_groups_agree_with_typed_decoding() -> TestResult {
    for (set, schema) in imported_schemas()? {
        let message = set
            .message_type("CNETMsg_Tick")
            .ok_or("missing tick type")?;
        let node = schema.node("CNETMsg_Tick")?;
        for bytes in [
            vec![0],
            vec![8, 128],
            vec![10, 2, 1],
            vec![15],
            vec![163, 6, 164, 7],
        ] {
            assert!(message.decode(&bytes).is_err());
            assert!(parse(&bytes, node, &schema, &mut Counts::default()).is_err());
        }
        for (depth, has_leaf, accepted) in [
            (MAX_NESTING_DEPTH, false, true),
            (MAX_NESTING_DEPTH + 1, false, false),
            (MAX_NESTING_DEPTH - 1, true, true),
            (MAX_NESTING_DEPTH, true, false),
        ] {
            let mut bytes = Vec::new();
            for _ in 0..depth {
                bytes.extend([163, 6]);
            }
            if has_leaf {
                bytes.extend([16, 1]);
            }
            for _ in 0..depth {
                bytes.extend([164, 6]);
            }
            assert_eq!(message.decode(&bytes).is_ok(), accepted);
            assert_eq!(
                parse(&bytes, node, &schema, &mut Counts::default()).is_ok(),
                accepted
            );
        }
    }
    Ok(())
}

#[test]
fn binary_bytes_unicode_and_integer_boundaries_keep_their_declared_kinds() -> TestResult {
    for (set, schema) in imported_schemas()? {
        for (name, bytes) in [
            (
                "CMsgServerUserCmd",
                vec![
                    10, 2, 0, 255, 24, 255, 255, 255, 255, 255, 255, 255, 255, 255, 1,
                ],
            ),
            ("CNETMsg_Tick", vec![90, 4, b'a', 0, 195, 169]),
            (
                "CMsgSource2PlayStatsPackedRecordList",
                vec![
                    32, 255, 255, 255, 255, 255, 255, 255, 255, 255, 1, 64, 255, 255, 255, 255,
                    255, 255, 255, 255, 255, 1,
                ],
            ),
        ] {
            let message = set.message_type(name).ok_or("literal concrete type")?;
            qualify(
                &schema,
                schema.node(name)?,
                message,
                &bytes,
                &mut Counts::default(),
            )?;
        }
        let tick = set
            .message_type("CNETMsg_Tick")
            .ok_or("tick concrete type")?;
        let tick_node = schema.node("CNETMsg_Tick")?;
        assert!(tick.decode(&[90, 1, 255]).is_err());
        assert!(parse(&[90, 1, 255], tick_node, &schema, &mut Counts::default()).is_err());
        let message = set
            .message_type("CDemoAnimationData")
            .ok_or("zigzag concrete type")?;
        let node = schema.node("CDemoAnimationData")?;
        for (raw, value) in [
            (0, 0),
            (1, -1),
            (2, 1),
            (0xffff_ffff, i32::MIN),
            (0xffff_fffe, i32::MAX),
        ] {
            let mut bytes = vec![8];
            push_uvarint(&mut bytes, raw);
            let expected = parse(&bytes, node, &schema, &mut Counts::default())?;
            assert!(
                matches!(expected.fields.get(&1), Some(super::reference::Slot::Scalar(super::reference::Atom::Int32(actual))) if *actual == value)
            );
            qualify(&schema, node, message, &bytes, &mut Counts::default())?;
        }
    }
    Ok(())
}

#[test]
fn oneof_alternatives_replace_and_singular_message_fragments_merge() -> TestResult {
    let mut oneofs = 0;
    let mut merged = 0;
    for (set, schema) in imported_schemas()? {
        for (index, node) in schema.nodes.iter().enumerate() {
            let Some(message) = set.message_type(&node.name) else {
                continue;
            };
            for (&number, field) in &node.fields {
                if let Some(group) = field.descriptor.oneof_index {
                    let Some((&other_number, other)) =
                        node.fields.iter().find(|(candidate, other)| {
                            **candidate != number && other.descriptor.oneof_index == Some(group)
                        })
                    else {
                        continue;
                    };
                    let mut bytes = required(&schema, index, None, 0)?;
                    for (number, field, variant) in [
                        (number, field, 0),
                        (number, field, 1),
                        (other_number, other, 0),
                        (number, field, 0),
                    ] {
                        append(&mut bytes, number, field, &schema, variant, 0)?;
                        qualify(&schema, index, message, &bytes, &mut Counts::default())?;
                    }
                    oneofs += 1;
                }
                let Some(child) = field.child else {
                    continue;
                };
                if field.label() == Label::Repeated || schema.nodes[child].is_map_entry {
                    continue;
                }
                let child_fields = schema.nodes[child]
                    .fields
                    .iter()
                    .filter(|(_, field)| {
                        field.child.is_none() && field.descriptor.oneof_index.is_none()
                    })
                    .take(2)
                    .collect::<Vec<_>>();
                if child_fields.len() == 2 {
                    let (&first_number, first) = child_fields[0];
                    let (&second_number, second) = child_fields[1];
                    let mut first_body = required(&schema, child, None, 0)?;
                    append(&mut first_body, first_number, first, &schema, 0, 0)?;
                    let mut second_body = Vec::new();
                    append(&mut second_body, second_number, second, &schema, 1, 0)?;
                    let mut bytes = required(&schema, index, Some(number), 0)?;
                    nested(&mut bytes, number, &first_body)?;
                    nested(&mut bytes, number, &second_body)?;
                    qualify(&schema, index, message, &bytes, &mut Counts::default())?;
                    merged += 1;
                }
            }
        }
    }
    assert!(oneofs > 0 && merged > 0);
    Ok(())
}

#[test]
fn mixed_packing_unknown_enum_values_and_duplicate_map_keys_match_generated_storage() -> TestResult
{
    let mut counts = ControlCounts::default();
    for (set, schema) in imported_schemas()? {
        for (index, node) in schema.nodes.iter().enumerate() {
            let Some(message) = set.message_type(&node.name) else {
                continue;
            };
            for (&number, field) in &node.fields {
                if field.label() == Label::Repeated
                    && matches!(field.kind(), Type::Int32 | Type::Uint32 | Type::Sint32)
                {
                    let mut bytes = required(&schema, index, None, 0)?;
                    append(&mut bytes, number, field, &schema, 0, 0)?;
                    push_uvarint(&mut bytes, u64::from(number) << 3 | 2);
                    bytes.extend([3, 129, 0, 2]);
                    push_uvarint(&mut bytes, u64::from(number) << 3 | 2);
                    bytes.push(0);
                    append(&mut bytes, number, field, &schema, 1, 0)?;
                    qualify(&schema, index, message, &bytes, &mut Counts::default())?;
                    counts.mixed_packing += 1;
                }
                if field.kind() == Type::Enum
                    && field.label() == Label::Optional
                    && field.descriptor.oneof_index.is_none()
                {
                    let mut bytes = required(&schema, index, None, 0)?;
                    append(&mut bytes, number, field, &schema, 0, 0)?;
                    push_uvarint(&mut bytes, u64::from(number) << 3);
                    push_uvarint(&mut bytes, 0x7fff_ffff);
                    qualify(&schema, index, message, &bytes, &mut Counts::default())?;
                    counts.unknown_enum_values += 1;
                }
                let Some(child) = field
                    .child
                    .filter(|child| schema.nodes[*child].is_map_entry)
                else {
                    continue;
                };
                let entry = &schema.nodes[child];
                let key = entry.fields.get(&1).ok_or("map key")?;
                let value = entry.fields.get(&2).ok_or("map value")?;
                let mut bytes = required(&schema, index, None, 0)?;
                for variant in 0..2 {
                    let mut body = Vec::new();
                    append(&mut body, 1, key, &schema, 0, 0)?;
                    append(&mut body, 2, value, &schema, variant, 0)?;
                    nested(&mut bytes, number, &body)?;
                }
                qualify(&schema, index, message, &bytes, &mut Counts::default())?;
                counts.duplicate_map_keys += 1;
            }
        }
    }
    assert!(
        counts.mixed_packing > 0 && counts.unknown_enum_values > 0 && counts.duplicate_map_keys > 0
    );
    Ok(())
}

fn nested(bytes: &mut Vec<u8>, number: u32, body: &[u8]) -> super::Check<()> {
    push_uvarint(bytes, u64::from(number) << 3 | 2);
    push_uvarint(
        bytes,
        u64::try_from(body.len()).map_err(|_| "nested control length")?,
    );
    bytes.extend(body);
    Ok(())
}

#[test]
fn signedness_and_same_wire_field_association_mutants_are_detected() -> TestResult {
    for (set, schema) in imported_schemas()? {
        let (node, number, field) = schema
            .nodes
            .iter()
            .enumerate()
            .find_map(|(index, node)| {
                node.fields
                    .iter()
                    .find(|(_, field)| {
                        field.kind() == Type::Uint32
                            && field.label() == Label::Optional
                            && field.descriptor.oneof_index.is_none()
                    })
                    .map(|(&number, field)| (index, number, field))
            })
            .ok_or("unsigned source field")?;
        let message = set
            .message_type(&schema.nodes[node].name)
            .ok_or("unsigned concrete type")?;
        let mut bytes = required(&schema, node, None, 0)?;
        append(&mut bytes, number, field, &schema, 1, 0)?;
        let expected = parse(&bytes, node, &schema, &mut Counts::default())?;
        let actual = message.decode(&bytes)?;
        let mutant = SignednessMutant {
            actual: actual.as_ref(),
            number,
        };
        assert!(compare(&schema, node, &expected, &mutant, &mut Counts::default()).is_err());
        let message = set
            .message_type("CMsgVector")
            .ok_or("vector concrete type")?;
        let node = schema.node("CMsgVector")?;
        let bytes = [13, 0, 0, 128, 63, 21, 0, 0, 0, 64];
        let expected = parse(&bytes, node, &schema, &mut Counts::default())?;
        let actual = message.decode(&bytes)?;
        let mutant = AssociationMutant {
            actual: actual.as_ref(),
        };
        assert!(compare(&schema, node, &expected, &mutant, &mut Counts::default()).is_err());
    }
    Ok(())
}

#[test]
fn all_ieee_edge_patterns_are_compared_as_bits() -> TestResult {
    for (set, schema) in imported_schemas()? {
        for (kind, patterns) in [
            (
                Type::Double,
                vec![
                    0_u64,
                    1,
                    0x8000_0000_0000_0000,
                    0x3ff0_0000_0000_0001,
                    0x7ff0_0000_0000_0000,
                    0xfff0_0000_0000_0000,
                    0x7ff0_0000_0000_0001,
                    0x7ff8_0123_4567_89ab,
                ],
            ),
            (
                Type::Float,
                vec![
                    0_u64,
                    1,
                    0x8000_0000,
                    0x3f80_0001,
                    0x7f80_0000,
                    0xff80_0000,
                    0x7f80_0001,
                    0x7fc1_2345,
                ],
            ),
        ] {
            let (node, number) = schema
                .nodes
                .iter()
                .enumerate()
                .find_map(|(index, node)| {
                    node.fields
                        .iter()
                        .find(|(_, field)| {
                            field.kind() == kind && field.descriptor.oneof_index.is_none()
                        })
                        .map(|(&number, _)| (index, number))
                })
                .ok_or("floating point source field")?;
            let message = set
                .message_type(&schema.nodes[node].name)
                .ok_or("floating point concrete type")?;
            for bits in patterns {
                let mut bytes = required(&schema, node, None, 0)?;
                push_uvarint(
                    &mut bytes,
                    u64::from(number) << 3 | u64::from(wire_type(kind)),
                );
                if kind == Type::Double {
                    bytes.extend(bits.to_le_bytes());
                } else {
                    bytes.extend(super::reference::low32(bits).to_le_bytes());
                }
                qualify(&schema, node, message, &bytes, &mut Counts::default())?;
            }
        }
    }
    Ok(())
}

#[test]
fn unobserved_wire_kinds_are_qualified_with_literal_prost_controls() -> TestResult {
    use prost_types::{
        DescriptorProto, FieldDescriptorProto, FileDescriptorProto, FileDescriptorSet,
    };
    let field = |name: &str, number, kind: Type, type_name: Option<&str>| FieldDescriptorProto {
        name: Some(name.to_owned()),
        number: Some(number),
        label: Some(Label::Optional.into()),
        r#type: Some(kind.into()),
        type_name: type_name.map(str::to_owned),
        ..FieldDescriptorProto::default()
    };
    let schema = Schema::new(&FileDescriptorSet {
        file: vec![FileDescriptorProto {
            message_type: vec![
                DescriptorProto {
                    name: Some("ProbeWireKinds".to_owned()),
                    field: vec![
                        field("fixed_signed_32", 1, Type::Sfixed32, None),
                        field("fixed_signed_64", 2, Type::Sfixed64, None),
                        field("zigzag_64", 3, Type::Sint64, None),
                        field("group", 4, Type::Group, Some(".ProbeGroup")),
                    ],
                    ..DescriptorProto::default()
                },
                DescriptorProto {
                    name: Some("ProbeGroup".to_owned()),
                    field: vec![field("value", 1, Type::Uint32, None)],
                    ..DescriptorProto::default()
                },
            ],
            ..FileDescriptorProto::default()
        }],
    })?;
    let node = schema.node("ProbeWireKinds")?;
    let bytes = [
        13, 254, 255, 255, 255, 17, 0, 0, 0, 0, 0, 0, 0, 128, 24, 255, 255, 255, 255, 255, 255,
        255, 255, 255, 1, 35, 8, 129, 0, 36,
    ];
    let expected = parse(&bytes, node, &schema, &mut Counts::default())?;
    let actual = soular_protos::decode::<ProbeWireKinds>(&bytes)?;
    assert_eq!(actual.fixed_signed_32, Some(-2));
    assert_eq!(actual.fixed_signed_64, Some(i64::MIN));
    assert_eq!(actual.zigzag_64, Some(i64::MIN));
    compare(&schema, node, &expected, &actual, &mut Counts::default())?;
    let actual = soular_protos::decode::<ProbeWireKinds>(&[])?;
    assert!(compare(&schema, node, &expected, &actual, &mut Counts::default()).is_err());
    Ok(())
}
