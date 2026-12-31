use super::*;
use crate::layout::EnumLayout;

static REQUIRED_PAIR: MessageLayout = MessageLayout {
    name: "RequiredPair",
    fields: &[
        field(
            1,
            ProtobufFieldKind::Int32,
            FieldCardinality::Required,
            None,
        ),
        field(
            2,
            ProtobufFieldKind::Int32,
            FieldCardinality::Required,
            None,
        ),
    ],
    is_map_entry: false,
    has_required_fields: true,
};

static PARENT: MessageLayout = MessageLayout {
    name: "Parent",
    fields: &[
        field(
            1,
            ProtobufFieldKind::Message(&REQUIRED_PAIR),
            FieldCardinality::Optional,
            None,
        ),
        field(
            2,
            ProtobufFieldKind::Message(&REQUIRED_PAIR),
            FieldCardinality::Repeated,
            None,
        ),
        field(
            3,
            ProtobufFieldKind::Group(&REQUIRED_PAIR),
            FieldCardinality::Optional,
            None,
        ),
    ],
    is_map_entry: false,
    has_required_fields: true,
};

static ONEOF: MessageLayout = MessageLayout {
    name: "Oneof",
    fields: &[
        field(
            1,
            ProtobufFieldKind::Message(&REQUIRED_PAIR),
            FieldCardinality::Optional,
            Some(0),
        ),
        field(
            2,
            ProtobufFieldKind::Int32,
            FieldCardinality::Optional,
            Some(0),
        ),
        field(
            3,
            ProtobufFieldKind::Enum(&EnumLayout {
                values: &[0, 1],
                is_closed: true,
            }),
            FieldCardinality::Optional,
            Some(0),
        ),
    ],
    is_map_entry: false,
    has_required_fields: true,
};

static MAP_ENTRY: MessageLayout = MessageLayout {
    name: "MapEntry",
    fields: &[
        field(
            1,
            ProtobufFieldKind::Int32,
            FieldCardinality::Optional,
            None,
        ),
        field(
            2,
            ProtobufFieldKind::Message(&REQUIRED_PAIR),
            FieldCardinality::Optional,
            None,
        ),
    ],
    is_map_entry: true,
    has_required_fields: true,
};

static MAP_PARENT: MessageLayout = MessageLayout {
    name: "MapParent",
    fields: &[field(
        1,
        ProtobufFieldKind::Message(&MAP_ENTRY),
        FieldCardinality::Repeated,
        None,
    )],
    is_map_entry: false,
    has_required_fields: true,
};

const fn field(
    number: u32,
    kind: ProtobufFieldKind,
    cardinality: FieldCardinality,
    oneof_index: Option<usize>,
) -> FieldLayout {
    FieldLayout {
        number,
        name: "field",
        kind,
        cardinality,
        oneof_index,
    }
}

fn missing(layout: &'static MessageLayout, bytes: &[u8], expected_path: &[u32]) {
    let InitializationProblem::MissingRequiredField { field_numbers, .. } =
        validate_initialization(layout, bytes).unwrap_err()
    else {
        panic!("expected a missing required field");
    };
    assert_eq!(field_numbers, expected_path);
}

#[test]
fn required_presence_accepts_explicit_zero_and_checks_descendants() {
    missing(&REQUIRED_PAIR, &[], &[1]);
    missing(&REQUIRED_PAIR, &[8, 0], &[2]);
    assert_eq!(
        validate_initialization(&REQUIRED_PAIR, &[8, 0, 16, 0]),
        Ok(())
    );
    assert_eq!(validate_initialization(&PARENT, &[]), Ok(()));
    missing(&PARENT, &[10, 0], &[1, 1]);
    assert_eq!(
        validate_initialization(&PARENT, &[10, 4, 8, 0, 16, 0]),
        Ok(())
    );
}

#[test]
fn singular_fragments_merge_but_repeated_elements_do_not() {
    assert_eq!(
        validate_initialization(&PARENT, &[10, 2, 8, 1, 10, 2, 16, 2]),
        Ok(())
    );
    missing(&PARENT, &[18, 2, 8, 1, 18, 2, 16, 2], &[2, 2]);
    assert_eq!(
        validate_initialization(&PARENT, &[27, 8, 1, 28, 27, 16, 2, 28]),
        Ok(())
    );
}

#[test]
fn oneof_same_variant_merges_and_switching_discards_old_state() {
    assert_eq!(
        validate_initialization(&ONEOF, &[10, 2, 8, 1, 10, 2, 16, 2]),
        Ok(())
    );
    assert_eq!(
        validate_initialization(&ONEOF, &[10, 2, 8, 1, 16, 0]),
        Ok(())
    );
    missing(&ONEOF, &[10, 2, 8, 1, 16, 0, 10, 2, 16, 2], &[1, 1]);
}

#[test]
fn closed_unknown_enum_does_not_select_a_oneof_alternative() {
    missing(&ONEOF, &[10, 2, 8, 1, 24, 99], &[1, 2]);
    assert_eq!(
        validate_initialization(&ONEOF, &[10, 2, 8, 1, 24, 1]),
        Ok(())
    );
}

#[test]
fn required_closed_enums_need_a_declared_wire_value() {
    static REQUIRED_ENUM: MessageLayout = MessageLayout {
        name: "RequiredEnum",
        fields: &[field(
            1,
            ProtobufFieldKind::Enum(&EnumLayout {
                values: &[0, 1],
                is_closed: true,
            }),
            FieldCardinality::Required,
            None,
        )],
        is_map_entry: false,
        has_required_fields: true,
    };
    missing(&REQUIRED_ENUM, &[8, 99], &[1]);
    assert_eq!(
        validate_initialization(&REQUIRED_ENUM, &[8, 0, 8, 99]),
        Ok(())
    );
}

#[test]
fn map_value_fragments_merge_but_duplicate_keys_replace_entries() {
    assert_eq!(validate_initialization(&MAP_PARENT, &[]), Ok(()));
    assert_eq!(
        validate_initialization(&MAP_PARENT, &[10, 8, 18, 2, 8, 1, 18, 2, 16, 2]),
        Ok(())
    );
    missing(
        &MAP_PARENT,
        &[10, 4, 18, 2, 8, 1, 10, 4, 18, 2, 16, 2],
        &[1, 2, 1],
    );
    assert_eq!(
        validate_initialization(
            &MAP_PARENT,
            &[10, 4, 18, 2, 8, 1, 10, 6, 18, 4, 8, 1, 16, 2]
        ),
        Ok(())
    );
    missing(&MAP_PARENT, &[10, 0], &[1, 2, 1]);
    missing(
        &MAP_PARENT,
        &[10, 4, 18, 2, 8, 1, 10, 8, 8, 0, 18, 4, 8, 1, 16, 2, 10, 0],
        &[1, 2, 1],
    );
}

#[test]
fn map_key_identity_uses_the_declared_integer_width() {
    missing(
        &MAP_PARENT,
        &[
            10, 6, 18, 4, 8, 1, 16, 2, 10, 10, 8, 128, 128, 128, 128, 16, 18, 2, 8, 1,
        ],
        &[1, 2, 2],
    );
}

#[test]
fn unknown_groups_are_ignored_only_when_well_formed() {
    assert_eq!(
        validate_initialization(&REQUIRED_PAIR, &[8, 0, 16, 0, 35, 8, 1, 36]),
        Ok(())
    );
    assert!(matches!(
        validate_initialization(&REQUIRED_PAIR, &[8, 0, 16, 0, 35, 44]),
        Err(InitializationProblem::Wire(_))
    ));
    assert!(matches!(
        validate_initialization(&REQUIRED_PAIR, &[10, 0]),
        Err(InitializationProblem::WireTypeMismatch { .. })
    ));
}

#[test]
fn required_cycles_are_rejected_without_constructing_recursive_defaults() {
    static RECURSIVE: MessageLayout = MessageLayout {
        name: "Recursive",
        fields: &[field(
            1,
            ProtobufFieldKind::Message(&RECURSIVE),
            FieldCardinality::Required,
            None,
        )],
        is_map_entry: false,
        has_required_fields: true,
    };
    missing(&RECURSIVE, &[], &[1]);
    let mut body = Vec::new();
    for _ in 0..=MAX_NESTING_DEPTH {
        let mut outer = vec![10];
        prost::encode_length_delimiter(body.len(), &mut outer).unwrap();
        outer.extend(body);
        body = outer;
    }
    assert_eq!(
        validate_initialization(&RECURSIVE, &body),
        Err(InitializationProblem::LimitExceeded {
            kind: WireLimitKind::NestingDepth,
            value: MAX_NESTING_DEPTH + 1,
            limit: MAX_NESTING_DEPTH,
        })
    );
}
