use prost_types::FileDescriptorProto;

use soular_test_support::{TestResult, push_uvarint};

use super::*;

const CUSTOM_OPTION: [u8; 4] = [0xc0, 0xe4, 0x1d, 1];

fn push_bytes(bytes: &mut Vec<u8>, number: u32, value: &[u8]) {
    push_uvarint(bytes, u64::from(number) << 3 | 2);
    push_uvarint(bytes, value.len() as u64);
    bytes.extend_from_slice(value);
}

fn node(name: &str, options_number: u32, options: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::new();
    push_bytes(&mut bytes, 1, name.as_bytes());
    push_bytes(&mut bytes, options_number, options);
    bytes
}

fn extension_node(name: &str, extendee: &str) -> Vec<u8> {
    let mut bytes = node(name, 8, &CUSTOM_OPTION);
    push_bytes(&mut bytes, 2, extendee.as_bytes());
    for (number, value) in [(3, 61000), (4, 1), (5, 8)] {
        push_uvarint(&mut bytes, number << 3);
        push_uvarint(&mut bytes, value);
    }
    bytes
}

fn file(descriptor: Vec<u8>) -> ExtractedProtoFile {
    ExtractedProtoFile {
        name: "options.proto".to_owned(),
        library: "synthetic.dll".to_owned(),
        descriptor,
    }
}

#[test]
fn raw_options_cover_every_descriptor_scope_and_nested_owner() -> TestResult {
    let mut message = node("Message", 7, &CUSTOM_OPTION);
    push_bytes(&mut message, 2, &node("field", 8, &CUSTOM_OPTION));
    push_bytes(&mut message, 8, &node("choice", 2, &CUSTOM_OPTION));
    let mut enumeration = node("Enum", 3, &CUSTOM_OPTION);
    push_bytes(&mut enumeration, 2, &node("VALUE", 3, &CUSTOM_OPTION));
    let mut service = node("Service", 3, &CUSTOM_OPTION);
    push_bytes(&mut service, 2, &node("Method", 4, &CUSTOM_OPTION));
    let mut descriptor = node("options.proto", 8, &CUSTOM_OPTION);
    push_bytes(&mut descriptor, 2, b"test");
    push_bytes(&mut descriptor, 4, &message);
    push_bytes(&mut descriptor, 5, &enumeration);
    push_bytes(&mut descriptor, 6, &service);
    push_bytes(
        &mut descriptor,
        7,
        &extension_node("delta", ".google.protobuf.MessageOptions"),
    );
    let options = DescriptorOptions::from_files(&[file(descriptor.clone())])?;
    let scopes: Vec<_> = options
        .containers
        .iter()
        .map(|container| (container.scope, container.declaration_name.as_str()))
        .collect();
    assert_eq!(
        scopes,
        [
            (DescriptorOptionScope::File, "options.proto"),
            (DescriptorOptionScope::Message, "test.Message"),
            (DescriptorOptionScope::Field, "test.Message.field"),
            (DescriptorOptionScope::Oneof, "test.Message.choice"),
            (DescriptorOptionScope::Enum, "test.Enum"),
            (DescriptorOptionScope::EnumValue, "test.Enum.VALUE"),
            (DescriptorOptionScope::Service, "test.Service"),
            (DescriptorOptionScope::Method, "test.Service.Method"),
            (DescriptorOptionScope::ExtensionField, "test.delta"),
        ]
    );
    for container in &options.containers {
        assert_eq!(container.raw, CUSTOM_OPTION);
        assert_eq!(
            container.options,
            Ok(vec![DescriptorOption {
                number: 61000,
                value: DescriptorOptionValue::Varint(1),
            }])
        );
    }
    let extension = options
        .extension(".google.protobuf.MessageOptions", 61000)
        .ok_or("no message extension")?;
    assert_eq!(extension.name, "test.delta");
    assert_eq!(extension.field_type, 8);
    let projected = FileDescriptorProto::decode(descriptor.as_slice())?;
    assert_eq!(
        projected.options.ok_or("no file options")?.encode_to_vec(),
        Vec::<u8>::new()
    );
    assert_eq!(
        projected.message_type[0]
            .options
            .as_ref()
            .ok_or("no message options")?
            .encode_to_vec(),
        Vec::<u8>::new()
    );
    assert_eq!(
        serde_json::from_slice::<DescriptorOptions>(&serde_json::to_vec(&options)?)?,
        options
    );
    Ok(())
}

#[test]
fn option_occurrences_keep_duplicate_order_unknown_values_and_exact_bytes() -> TestResult {
    let raw = [
        0xc0, 0xe4, 0x1d, 1, 0xc0, 0xe4, 0x1d, 0, 0xca, 0xe4, 0x1d, 2, 0xaa, 0xbb,
    ];
    let options = DescriptorOptions::from_files(&[file(node("options.proto", 8, &raw))])?;
    assert_eq!(options.containers[0].raw, raw);
    assert_eq!(
        options.containers[0].options,
        Ok(vec![
            DescriptorOption {
                number: 61000,
                value: DescriptorOptionValue::Varint(1),
            },
            DescriptorOption {
                number: 61000,
                value: DescriptorOptionValue::Varint(0),
            },
            DescriptorOption {
                number: 61001,
                value: DescriptorOptionValue::LengthDelimited(vec![0xaa, 0xbb]),
            },
        ])
    );
    assert_eq!(options.extensions, Vec::<ProtoExtension>::new());
    Ok(())
}

#[test]
fn extension_numbers_are_scoped_by_extendee_and_conflicts_are_explicit() -> TestResult {
    let mut descriptor = node("options.proto", 8, &[]);
    push_bytes(
        &mut descriptor,
        7,
        &extension_node("message_delta", ".google.protobuf.MessageOptions"),
    );
    push_bytes(
        &mut descriptor,
        7,
        &extension_node("field_delta", ".google.protobuf.FieldOptions"),
    );
    let options = DescriptorOptions::from_files(&[file(descriptor.clone())])?;
    assert_eq!(
        options
            .extension(".google.protobuf.MessageOptions", 61000)
            .ok_or("no message extension")?
            .name,
        "message_delta"
    );
    assert_eq!(
        options
            .extension(".google.protobuf.FieldOptions", 61000)
            .ok_or("no field extension")?
            .name,
        "field_delta"
    );
    push_bytes(
        &mut descriptor,
        7,
        &extension_node("conflict", ".google.protobuf.MessageOptions"),
    );
    assert!(matches!(
        DescriptorOptions::from_files(&[file(descriptor)]),
        Err(DescriptorOptionsError {
            problem: DescriptorOptionsProblem::DuplicateExtension { number: 61000, .. },
            ..
        })
    ));
    Ok(())
}

#[test]
fn unsupported_option_groups_retain_the_whole_original_container() -> TestResult {
    let group = [0xcb, 0xe4, 0x1d, 0x08, 1, 0xcc, 0xe4, 0x1d];
    let descriptor = node("options.proto", 8, &group);
    FileDescriptorProto::decode(descriptor.as_slice())?;
    let options = DescriptorOptions::from_files(&[file(descriptor)])?;
    assert_eq!(options.containers[0].raw, group);
    assert_eq!(
        options.containers[0].options,
        Err(DescriptorOptionsProblem::UnsupportedGroup { number: 61_001 })
    );
    Ok(())
}

#[test]
fn malformed_descriptor_wire_and_excessive_nesting_are_typed_errors() {
    assert!(matches!(
        DescriptorOptions::from_files(&[file(vec![0x0a, 0xff])]),
        Err(DescriptorOptionsError {
            problem: DescriptorOptionsProblem::InvalidWire {
                position_bytes: 0,
                source: WireProblem::ValuePastEnd,
            },
            ..
        })
    ));
    let mut nested = node("Message", 7, &[]);
    for _ in 0..MAX_DESCRIPTOR_DEPTH {
        let mut parent = node("Parent", 7, &[]);
        push_bytes(&mut parent, 3, &nested);
        nested = parent;
    }
    let mut descriptor = node("options.proto", 8, &[]);
    push_bytes(&mut descriptor, 4, &nested);
    assert!(matches!(
        DescriptorOptions::from_files(&[file(descriptor)]),
        Err(DescriptorOptionsError {
            problem: DescriptorOptionsProblem::LimitExceeded {
                kind: WireLimitKind::NestingDepth,
                value,
                limit: MAX_DESCRIPTOR_DEPTH,
            },
            ..
        }) if value == MAX_DESCRIPTOR_DEPTH + 1
    ));
}

#[test]
fn an_extension_without_a_type_is_refused() {
    let mut extension = node("delta", 8, &CUSTOM_OPTION);
    push_bytes(&mut extension, 2, b".google.protobuf.MessageOptions");
    for (number, value) in [(3, 61000), (4, 1)] {
        push_uvarint(&mut extension, number << 3);
        push_uvarint(&mut extension, value);
    }
    let mut descriptor = node("options.proto", 8, &[]);
    push_bytes(&mut descriptor, 7, &extension);
    let result = DescriptorOptions::from_files(&[file(descriptor)]);
    assert!(
        matches!(
            result,
            Err(DescriptorOptionsError {
                problem: DescriptorOptionsProblem::InvalidExtension,
                ..
            })
        ),
        "{result:?}"
    );
}
