use std::collections::{BTreeMap, BTreeSet};

use prost_types::field_descriptor_proto::{Label, Type};
use soular_protos::{FieldCardinality, MessageLayout, MessageType, ProtobufFieldKind};
use soular_test_support::{TestResult, push_uvarint};

use super::compare::compare;
use super::reference::{Counts, is_packable, parse, wire_type};
use super::{Check, Field, Schema, imported_schemas};

pub(super) const OPTIONAL_WITNESS_DEPTH_LIMIT: usize = 8;
pub(super) const REQUIRED_WITNESS_DEPTH_LIMIT: usize = 32;

pub(super) type FieldControlCounts = BTreeMap<(usize, u32), FieldControls>;

#[derive(Debug, Clone, Copy, Default)]
pub(super) struct FieldControls {
    pub(super) value_witnesses: usize,
    pub(super) packed_witnesses: usize,
    pub(super) dropped_field_controls: usize,
    pub(super) missing_required_controls: usize,
}

#[derive(Default)]
struct Totals {
    declarations: usize,
    fields: usize,
    value_witnesses: usize,
    packed_witnesses: usize,
    dropped_field_controls: usize,
    missing_required_controls: usize,
    map_entry_fields: usize,
}

impl Totals {
    fn add(&mut self, controls: FieldControls) {
        self.fields += 1;
        self.value_witnesses += controls.value_witnesses;
        self.packed_witnesses += controls.packed_witnesses;
        self.dropped_field_controls += controls.dropped_field_controls;
        self.missing_required_controls += controls.missing_required_controls;
    }
}

pub(super) fn qualify(
    schema: &Schema,
    node: usize,
    message: &MessageType,
    bytes: &[u8],
    counts: &mut Counts,
) -> Check<()> {
    let expected = parse(bytes, node, schema, counts)?;
    let actual = message.decode(bytes).map_err(|_| {
        format!(
            "generated decoder rejected source witness {}",
            schema.nodes[node].name
        )
    })?;
    compare(schema, node, &expected, actual.as_ref(), counts)
}

pub(super) fn required(
    schema: &Schema,
    node: usize,
    exclude: Option<u32>,
    depth: usize,
) -> Check<Vec<u8>> {
    if depth > REQUIRED_WITNESS_DEPTH_LIMIT {
        return Err("synthetic required cycle".to_owned());
    }
    let mut bytes = Vec::new();
    for (&number, field) in &schema.nodes[node].fields {
        if Some(number) != exclude && field.label() == Label::Required {
            append(&mut bytes, number, field, schema, 0, depth + 1)?;
        }
    }
    Ok(bytes)
}

pub(super) fn append(
    bytes: &mut Vec<u8>,
    number: u32,
    field: &Field,
    schema: &Schema,
    variant: usize,
    depth: usize,
) -> Check<()> {
    let kind = field.kind();
    push_uvarint(bytes, u64::from(number) << 3 | u64::from(wire_type(kind)));
    if let Some(child) = field.child {
        let mut body = required(schema, child, None, depth + 1)?;
        if schema.nodes[child].is_map_entry {
            for (&number, field) in &schema.nodes[child].fields {
                append(&mut body, number, field, schema, variant, depth + 1)?;
            }
        } else if depth < OPTIONAL_WITNESS_DEPTH_LIMIT
            && let Some((&number, field)) = schema.nodes[child]
                .fields
                .iter()
                .find(|(_, field)| field.child.is_none() && field.label() != Label::Required)
        {
            append(&mut body, number, field, schema, variant, depth + 1)?;
        }
        if kind != Type::Group {
            push_uvarint(
                bytes,
                u64::try_from(body.len()).map_err(|_| "synthetic body length")?,
            );
        }
        bytes.extend(body);
        if kind == Type::Group {
            push_uvarint(bytes, u64::from(number) << 3 | 4);
        }
    } else {
        scalar(bytes, field, variant)?;
    }
    Ok(())
}

#[test]
#[expect(
    clippy::print_stderr,
    reason = "the test reports what the qualification covered on the terminal"
)]
fn every_imported_message_field_matches_its_exact_generated_value() -> TestResult {
    let mut totals = Totals::default();
    let mut definitions = Vec::new();
    for (set, schema) in imported_schemas()? {
        let expected: BTreeSet<_> = schema
            .nodes
            .iter()
            .filter(|node| !node.is_map_entry)
            .map(|node| node.name.as_str())
            .collect();
        let actual: BTreeSet<_> = set
            .message_types()
            .iter()
            .map(|message| message.layout.name)
            .collect();
        assert_eq!(actual, expected, "{} concrete message registry", set.name());
        assert_eq!(actual.len(), set.message_types().len());
        assert_eq!(set.message_layouts().len(), schema.nodes.len());
        for layout in set.message_layouts() {
            let node = schema.node(layout.name)?;
            qualify_layout(&schema, node, layout)?;
            if schema.nodes[node].is_map_entry {
                totals.map_entry_fields += schema.nodes[node].fields.len();
            }
        }
        let mut counts = Counts::default();
        let mut field_controls = FieldControlCounts::new();
        for message in set.message_types() {
            let node = schema.node(message.layout.name)?;
            let base = required(&schema, node, None, 0)?;
            qualify(&schema, node, message, &base, &mut counts)?;
            totals.declarations += 1;
            for (&number, field) in &schema.nodes[node].fields {
                let controls = qualify_field(&schema, node, message, number, field, &mut counts)?;
                totals.add(controls);
                field_controls.insert((node, number), controls);
            }
        }
        assert_eq!(counts.unknown, 0, "{} synthetic unknown fields", set.name());
        definitions.extend(super::report::definition(set, &schema, &field_controls));
    }
    assert!(
        [
            totals.declarations,
            totals.fields,
            totals.value_witnesses,
            totals.packed_witnesses,
            totals.dropped_field_controls,
            totals.missing_required_controls,
            totals.map_entry_fields,
        ]
        .into_iter()
        .all(|count| count > 0)
    );
    eprintln!(
        "protobuf source qualification: {} concrete declarations, {} concrete fields, {} value witnesses, {} packed witnesses, {} dropped-field controls, {} missing-required controls, {} virtual map-entry fields",
        totals.declarations,
        totals.fields,
        totals.value_witnesses,
        totals.packed_witnesses,
        totals.dropped_field_controls,
        totals.missing_required_controls,
        totals.map_entry_fields
    );
    super::report::write(
        soular_test_support::QualificationComponent::ProtobufDefinitions,
        &serde_json::json!({
            "schema_version": 1,
            "method": "independent_wire_fixtures_and_actual_generated_fields",
            "sets": definitions,
        }),
    )
}

fn qualify_field(
    schema: &Schema,
    node: usize,
    message: &MessageType,
    number: u32,
    field: &Field,
    counts: &mut Counts,
) -> TestResult<FieldControls> {
    let mut controls = FieldControls::default();
    let base = required(schema, node, Some(number), 0)?;
    for variant in 0..3 {
        let mut bytes = base.clone();
        append(&mut bytes, number, field, schema, variant, 0)?;
        if field.label() == Label::Repeated && variant < 2 {
            append(&mut bytes, number, field, schema, variant + 1, 0)?;
        }
        qualify(schema, node, message, &bytes, counts)?;
        controls.value_witnesses += 1;
    }
    if field.label() == Label::Repeated && is_packable(field.kind()) {
        let mut payload = Vec::new();
        scalar(&mut payload, field, 0)?;
        scalar(&mut payload, field, 1)?;
        let mut bytes = base.clone();
        push_uvarint(&mut bytes, u64::from(number) << 3 | 2);
        push_uvarint(&mut bytes, u64::try_from(payload.len())?);
        bytes.extend(payload);
        qualify(schema, node, message, &bytes, counts)?;
        controls.packed_witnesses += 1;
    }
    if field.label() == Label::Required {
        assert!(
            message.decode(&base).is_err(),
            "missing required field accepted at {}.{number}",
            schema.nodes[node].name
        );
        controls.missing_required_controls += 1;
    } else {
        let mut bytes = base;
        append(&mut bytes, number, field, schema, 0, 0)?;
        let expected = parse(&bytes, node, schema, &mut Counts::default())?;
        let actual = message.decode(&required(schema, node, Some(number), 0)?)?;
        assert!(
            compare(
                schema,
                node,
                &expected,
                actual.as_ref(),
                &mut Counts::default()
            )
            .is_err(),
            "dropped-field control survived at {}.{}",
            schema.nodes[node].name,
            number
        );
        controls.dropped_field_controls += 1;
    }
    Ok(controls)
}

fn qualify_layout(schema: &Schema, node_index: usize, layout: &MessageLayout) -> Check<()> {
    assert!(
        layout
            .fields
            .windows(2)
            .all(|pair| pair[0].number < pair[1].number)
    );
    let node = &schema.nodes[node_index];
    assert_eq!(
        layout.fields.len(),
        node.fields.len(),
        "{} layout fields",
        node.name
    );
    assert_eq!(
        layout.is_map_entry, node.is_map_entry,
        "{} map layout",
        node.name
    );
    let mut required = false;
    let mut pending = vec![node_index];
    let mut visited = BTreeSet::new();
    while let Some(index) = pending.pop() {
        if !visited.insert(index) {
            continue;
        }
        for field in schema.nodes[index].fields.values() {
            required |= field.label() == Label::Required;
            if let Some(child) = field.child {
                pending.push(child);
            }
        }
    }
    assert_eq!(
        layout.has_required_fields, required,
        "{} initialization reachability",
        node.name
    );
    for field_layout in layout.fields {
        let field = node
            .fields
            .get(&field_layout.number)
            .ok_or("unbound layout field")?;
        assert_eq!(
            field_layout.name,
            field.descriptor.name(),
            "{} field name",
            node.name
        );
        assert_eq!(
            field_layout.oneof_index,
            field
                .descriptor
                .oneof_index
                .map(usize::try_from)
                .transpose()
                .map_err(|_| "negative oneof index")?,
            "{} oneof membership",
            node.name
        );
        let cardinality = match field.label() {
            Label::Required => FieldCardinality::Required,
            Label::Repeated => FieldCardinality::Repeated,
            Label::Optional => FieldCardinality::Optional,
        };
        assert_eq!(
            field_layout.cardinality, cardinality,
            "{} field cardinality",
            node.name
        );
        let kind = qualify_field_kind(schema, field, field_layout.kind, &node.name)?;
        assert_eq!(kind, field.kind(), "{} field kind", node.name);
    }
    Ok(())
}

fn qualify_field_kind(
    schema: &Schema,
    field: &Field,
    kind: ProtobufFieldKind,
    message_name: &str,
) -> Check<Type> {
    Ok(match kind {
        ProtobufFieldKind::Double => Type::Double,
        ProtobufFieldKind::Float => Type::Float,
        ProtobufFieldKind::Int64 => Type::Int64,
        ProtobufFieldKind::Uint64 => Type::Uint64,
        ProtobufFieldKind::Int32 => Type::Int32,
        ProtobufFieldKind::Fixed64 => Type::Fixed64,
        ProtobufFieldKind::Fixed32 => Type::Fixed32,
        ProtobufFieldKind::Bool => Type::Bool,
        ProtobufFieldKind::String => Type::String,
        ProtobufFieldKind::Group(child) | ProtobufFieldKind::Message(child) => {
            assert_eq!(
                child.name,
                schema.nodes[field.child.ok_or("missing layout child")?].name,
                "{message_name} child layout"
            );
            if matches!(kind, ProtobufFieldKind::Group(_)) {
                Type::Group
            } else {
                Type::Message
            }
        }
        ProtobufFieldKind::Bytes => Type::Bytes,
        ProtobufFieldKind::Uint32 => Type::Uint32,
        ProtobufFieldKind::Enum(enumeration) => {
            assert_eq!(
                enumeration.values, field.enum_values,
                "{message_name} enum values"
            );
            assert!(enumeration.is_closed, "{message_name} imported proto2 enum");
            Type::Enum
        }
        ProtobufFieldKind::Sfixed32 => Type::Sfixed32,
        ProtobufFieldKind::Sfixed64 => Type::Sfixed64,
        ProtobufFieldKind::Sint32 => Type::Sint32,
        ProtobufFieldKind::Sint64 => Type::Sint64,
    })
}

fn scalar(bytes: &mut Vec<u8>, field: &Field, variant: usize) -> Check<()> {
    if variant == 2 {
        match wire_type(field.kind()) {
            0 => push_uvarint(bytes, 0),
            1 => bytes.extend([0; 8]),
            2 => bytes.push(0),
            5 => bytes.extend([0; 4]),
            _ => return Err("non-scalar zero witness".to_owned()),
        }
        return Ok(());
    }
    let alternate = variant % 2 == 1;
    match field.kind() {
        Type::Double => bytes.extend(
            if alternate {
                0x7ff8_0123_4567_89ab_u64
            } else {
                1_u64 << 63
            }
            .to_le_bytes(),
        ),
        Type::Float => bytes.extend(
            if alternate {
                0x7fc1_2345_u32
            } else {
                1_u32 << 31
            }
            .to_le_bytes(),
        ),
        Type::Int64 | Type::Uint64 | Type::Int32 | Type::Uint32 => push_uvarint(
            bytes,
            if alternate {
                0x8123_4567_89ab_cdef
            } else {
                0x1_0123_4567
            },
        ),
        Type::Fixed64 | Type::Sfixed64 => bytes.extend(
            if alternate {
                0x8123_4567_89ab_cdef_u64
            } else {
                0x1_0123_4567_u64
            }
            .to_le_bytes(),
        ),
        Type::Fixed32 | Type::Sfixed32 => bytes.extend(
            if alternate {
                0x8123_4567_u32
            } else {
                0x1234_5678_u32
            }
            .to_le_bytes(),
        ),
        Type::Bool => push_uvarint(bytes, u64::from(!alternate)),
        Type::String | Type::Bytes => {
            let payload = if alternate {
                b"second".as_slice()
            } else {
                b"first".as_slice()
            };
            push_uvarint(
                bytes,
                u64::try_from(payload.len()).map_err(|_| "synthetic scalar length")?,
            );
            bytes.extend(payload);
        }
        Type::Enum => {
            let value = field
                .enum_values
                .get(usize::from(alternate))
                .or_else(|| field.enum_values.first())
                .ok_or("empty source enum")?;
            push_uvarint(bytes, i64::from(*value).cast_unsigned());
        }
        Type::Sint32 | Type::Sint64 => push_uvarint(
            bytes,
            if alternate {
                0xffff_ffff_ffff_ffff
            } else {
                0x1_0123_4567
            },
        ),
        Type::Group | Type::Message => return Err("unsupported synthetic scalar kind".to_owned()),
    }
    Ok(())
}
