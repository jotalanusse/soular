use proptest::prelude::*;
use soular_test_support::TestResult;

use super::writer::{
    Body, MAIN_SIZE_POSITION_BYTES, Node, TOTAL_SIZE_POSITION_BYTES, constant, encode,
    encode_uncompressed, lane, node, set_word, tagged,
};
use super::*;

const UNCOMPRESSED_FIXTURE: [u8; 129] = {
    let mut bytes = [0; 129];
    let mut index = 0;
    while index < 4 {
        bytes[index] = VERSION_FIVE.to_le_bytes()[index];
        index += 1;
    }
    while index < 20 {
        bytes[index] = GENERIC_FORMAT[index - 4];
        index += 1;
    }
    bytes[32] = 1;
    bytes[40] = 1;
    bytes[48] = 9;
    bytes[52] = 9;
    bytes[72] = 4;
    bytes[80] = 5;
    bytes[124] = 13;
    bytes[126] = 0xdd;
    bytes[127] = 0xee;
    bytes[128] = 0xff;
    bytes
};

const COMPRESSIONS: [Compression; 3] = [
    Compression::Uncompressed,
    Compression::Lz4,
    Compression::Zstandard,
];

fn object(members: Vec<(&'static str, Node, Value)>) -> (Node, Value) {
    let mut expected = BTreeMap::new();
    let mut nodes = Vec::new();
    for (name, member, value) in members {
        expected.insert(name.to_owned(), value);
        nodes.push((name, member));
    }
    (node(9, Body::Object(nodes)), Value::Object(expected))
}

fn scalars() -> (Node, Value) {
    object(vec![
        ("null", constant(1), Value::Null),
        ("boolean_true", lane(2, 0, [1]), Value::Boolean(true)),
        ("boolean_false", lane(2, 0, [0]), Value::Boolean(false)),
        (
            "int64",
            lane(3, 3, (-2_i64).to_le_bytes()),
            Value::Int64(-2),
        ),
        (
            "uint64",
            lane(4, 3, u64::MAX.to_le_bytes()),
            Value::UInt64(u64::MAX),
        ),
        (
            "float64",
            lane(5, 3, 2.5_f64.to_le_bytes()),
            Value::Float64(2.5_f64.to_bits()),
        ),
        (
            "string",
            node(6, Body::String("ability")),
            Value::String("ability".to_owned()),
        ),
        (
            "empty_string",
            node(6, Body::String("")),
            Value::String(String::new()),
        ),
        (
            "int32",
            lane(11, 2, (-7_i32).to_le_bytes()),
            Value::Int32(-7),
        ),
        (
            "uint32",
            lane(12, 2, 4_000_000_000_u32.to_le_bytes()),
            Value::UInt32(4_000_000_000),
        ),
        ("true", constant(13), Value::Boolean(true)),
        ("false", constant(14), Value::Boolean(false)),
        ("int64_zero", constant(15), Value::Int64(0)),
        ("int64_one", constant(16), Value::Int64(1)),
        (
            "float64_zero",
            constant(17),
            Value::Float64(0.0_f64.to_bits()),
        ),
        (
            "float64_one",
            constant(18),
            Value::Float64(1.0_f64.to_bits()),
        ),
        (
            "float32",
            lane(19, 2, 0.5_f32.to_le_bytes()),
            Value::Float32(0.5_f32.to_bits()),
        ),
        (
            "int16",
            lane(20, 1, (-300_i16).to_le_bytes()),
            Value::Int16(-300),
        ),
        (
            "uint16",
            lane(21, 1, 60_000_u16.to_le_bytes()),
            Value::UInt16(60_000),
        ),
        ("int8", lane(22, 0, [0xfb]), Value::Int32(-5)),
        ("uint8", lane(23, 0, [0xfb]), Value::UInt32(251)),
        ("uint32_zero", constant(26), Value::UInt32(0)),
        ("uint32_one", constant(27), Value::UInt32(1)),
    ])
}

fn arrays() -> (Node, Value) {
    let (first, first_value) = object(vec![("a", constant(16), Value::Int64(1))]);
    let (second, second_value) = object(vec![("a", constant(15), Value::Int64(0))]);
    object(vec![
        (
            "mixed",
            node(
                8,
                Body::Array(vec![
                    constant(13),
                    lane(11, 2, 9_i32.to_le_bytes()),
                    node(6, Body::String("element")),
                    node(8, Body::Array(Vec::new())),
                ]),
            ),
            Value::Array(vec![
                Value::Boolean(true),
                Value::Int32(9),
                Value::String("element".to_owned()),
                Value::Array(Vec::new()),
            ]),
        ),
        (
            "typed",
            node(
                10,
                Body::Array(vec![
                    lane(20, 1, 1_i16.to_le_bytes()),
                    lane(20, 1, (-1_i16).to_le_bytes()),
                ]),
            ),
            Value::Array(vec![Value::Int16(1), Value::Int16(-1)]),
        ),
        (
            "typed_objects",
            node(10, Body::Array(vec![first, second])),
            Value::Array(vec![first_value, second_value]),
        ),
        (
            "short",
            node(
                24,
                Body::Array(vec![
                    lane(3, 3, 5_i64.to_le_bytes()),
                    lane(3, 3, (-5_i64).to_le_bytes()),
                ]),
            ),
            Value::Array(vec![Value::Int64(5), Value::Int64(-5)]),
        ),
        (
            "auxiliary_shorts",
            node(
                25,
                Body::Array(vec![
                    lane(21, 1, 7_u16.to_le_bytes()),
                    lane(21, 1, 8_u16.to_le_bytes()),
                ]),
            ),
            Value::Array(vec![Value::UInt16(7), Value::UInt16(8)]),
        ),
        (
            "auxiliary_bytes",
            node(25, Body::Array(vec![lane(23, 0, [200]), lane(23, 0, [3])])),
            Value::Array(vec![Value::UInt32(200), Value::UInt32(3)]),
        ),
    ])
}

fn tagged_objects() -> (Node, Value) {
    let (leaf, leaf_value) = object(vec![(
        "leaf",
        tagged(1, lane(11, 2, 5_i32.to_le_bytes())),
        Value::Tagged {
            flag: 1,
            value: Box::new(Value::Int32(5)),
        },
    )]);
    let flagged_true = Value::Tagged {
        flag: 4,
        value: Box::new(Value::Boolean(true)),
    };
    let (root, root_value) = object(vec![
        ("inner", leaf, leaf_value),
        (
            "flagged_elements",
            node(
                10,
                Body::Array(vec![tagged(4, constant(13)), tagged(4, constant(13))]),
            ),
            Value::Array(vec![flagged_true.clone(), flagged_true]),
        ),
    ]);
    (
        tagged(3, root),
        Value::Tagged {
            flag: 3,
            value: Box::new(root_value),
        },
    )
}

fn blobs() -> (Node, Value) {
    object(vec![
        (
            "first",
            node(7, Body::Blob(vec![1, 2, 3])),
            Value::BinaryBlob(vec![1, 2, 3]),
        ),
        (
            "empty",
            node(7, Body::Blob(Vec::new())),
            Value::BinaryBlob(Vec::new()),
        ),
        (
            "second",
            node(7, Body::Blob(vec![0xff; 40])),
            Value::BinaryBlob(vec![0xff; 40]),
        ),
    ])
}

fn nested_arrays(levels: usize) -> (Node, Value) {
    let mut root = (node(8, Body::Array(Vec::new())), Value::Array(Vec::new()));
    for _ in 1..levels {
        root = (
            node(8, Body::Array(vec![root.0])),
            Value::Array(vec![root.1]),
        );
    }
    root
}

fn generated_files() -> Vec<Vec<u8>> {
    let mut files = Vec::new();
    for compression in COMPRESSIONS {
        for (root, _) in [scalars(), arrays(), tagged_objects()] {
            files.push(encode(&root, compression));
        }
    }
    for compression in [Compression::Uncompressed, Compression::Zstandard] {
        files.push(encode(&blobs().0, compression));
    }
    files
}

fn refusal(result: &Result<Value, SourceError>) -> Option<&'static str> {
    match result {
        Err(SourceError::Invalid(reason)) => Some(*reason),
        Ok(_) | Err(_) => None,
    }
}

#[test]
fn a_kv3_scalar_consumes_both_buffers_and_the_trailer() -> TestResult {
    assert_eq!(decode(&UNCOMPRESSED_FIXTURE)?, Value::Boolean(true));
    for size_bytes in 0..UNCOMPRESSED_FIXTURE.len() {
        assert!(decode(&UNCOMPRESSED_FIXTURE[..size_bytes]).is_err());
    }
    let mut oversize = UNCOMPRESSED_FIXTURE;
    oversize[48..52].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(decode(&oversize).is_err());
    Ok(())
}

#[test]
fn the_writer_lays_out_the_hand_written_fixture() {
    assert_eq!(encode_uncompressed(&constant(13)), UNCOMPRESSED_FIXTURE);
}

#[test]
fn every_scalar_kind_decodes_under_every_compression() -> TestResult {
    let (root, expected) = scalars();
    for compression in COMPRESSIONS {
        assert_eq!(
            decode(&encode(&root, compression))?,
            expected,
            "{compression:?}"
        );
    }
    Ok(())
}

#[test]
fn every_array_kind_decodes_its_elements_under_every_compression() -> TestResult {
    let (root, expected) = arrays();
    for compression in COMPRESSIONS {
        assert_eq!(
            decode(&encode(&root, compression))?,
            expected,
            "{compression:?}"
        );
    }
    Ok(())
}

#[test]
fn nested_objects_and_tagged_values_keep_their_flags_under_every_compression() -> TestResult {
    let (root, expected) = tagged_objects();
    for compression in COMPRESSIONS {
        assert_eq!(
            decode(&encode(&root, compression))?,
            expected,
            "{compression:?}"
        );
    }
    Ok(())
}

#[test]
fn blobs_decode_uncompressed_and_from_a_zstandard_frame() -> TestResult {
    let (root, expected) = blobs();
    for compression in [Compression::Uncompressed, Compression::Zstandard] {
        assert_eq!(
            decode(&encode(&root, compression))?,
            expected,
            "{compression:?}"
        );
    }
    assert_eq!(
        refusal(&decode(&encode(&root, Compression::Lz4))),
        Some("unsupported KV3 blob frames")
    );
    Ok(())
}

#[test]
fn malformed_values_are_refused() {
    let duplicate = node(
        9,
        Body::Object(vec![("member", constant(13)), ("member", constant(14))]),
    );
    for (root, reason) in [
        (lane(2, 0, [2]), "invalid KV3 boolean"),
        (
            lane(6, 2, 5_i32.to_le_bytes()),
            "KV3 string index is outside its table",
        ),
        (constant(28), "unsupported KV3 value type"),
        (constant(0x40 | 0x0d), "unsupported extended KV3 type"),
        (tagged(0, constant(13)), "zero KV3 flag"),
        (duplicate, "duplicate KV3 object member"),
        (
            node(10, Body::Array(Vec::new())),
            "invalid KV3 array length",
        ),
        (
            node(24, Body::Array(Vec::new())),
            "invalid KV3 array length",
        ),
    ] {
        assert_eq!(
            refusal(&decode(&encode_uncompressed(&root))),
            Some(reason),
            "{root:?}"
        );
    }
}

#[test]
fn a_kv3_cut_short_or_followed_by_a_byte_is_refused_under_every_compression() {
    for compression in COMPRESSIONS {
        let file = encode(&arrays().0, compression);
        for size_bytes in 0..file.len() {
            assert!(
                decode(&file[..size_bytes]).is_err(),
                "{compression:?}: {size_bytes} bytes"
            );
        }
        let mut longer = file.clone();
        longer.push(0);
        assert!(decode(&longer).is_err(), "{compression:?}: one more byte");
    }
}

#[test]
fn a_compressed_buffer_shorter_than_its_header_says_is_refused() {
    for compression in [Compression::Lz4, Compression::Zstandard] {
        let mut file = encode(&scalars().0, compression);
        for position_bytes in [TOTAL_SIZE_POSITION_BYTES, MAIN_SIZE_POSITION_BYTES] {
            let size_bytes =
                u32::from_le_bytes(file[position_bytes..position_bytes + 4].try_into().unwrap());
            set_word(&mut file, position_bytes, size_bytes as usize + 1);
        }
        assert!(decode(&file).is_err(), "{compression:?}");
    }
}

#[test]
fn a_tree_deeper_than_the_limit_is_refused() -> TestResult {
    let (deepest, expected) = nested_arrays(MAX_DEPTH);
    assert_eq!(decode(&encode_uncompressed(&deepest))?, expected);
    assert_eq!(
        refusal(&decode(&encode_uncompressed(
            &nested_arrays(MAX_DEPTH + 1).0
        ))),
        Some("KV3 tree exceeds the supported limits")
    );
    Ok(())
}

#[test]
fn a_blob_past_the_decompressed_size_limit_is_refused() -> TestResult {
    let blob = |size_bytes| node(7, Body::Blob(vec![0; size_bytes]));
    let small = encode(&blob(0), Compression::Zstandard);
    let lane_size_bytes = u32::from_le_bytes(
        small[TOTAL_SIZE_POSITION_BYTES..TOTAL_SIZE_POSITION_BYTES + 4].try_into()?,
    ) as usize;
    let largest_bytes = MAX_DECOMPRESSED_SIZE_BYTES - lane_size_bytes;
    assert_eq!(
        decode(&encode(&blob(largest_bytes), Compression::Zstandard))?,
        Value::BinaryBlob(vec![0; largest_bytes])
    );
    assert_eq!(
        refusal(&decode(&encode(
            &blob(largest_bytes + 1),
            Compression::Zstandard
        ))),
        Some("KV3 buffer sizes disagree")
    );
    Ok(())
}

proptest! {
    #[test]
    fn mutating_a_valid_kv3_never_panics(
        position_bytes in 0..UNCOMPRESSED_FIXTURE.len(),
        replacement in any::<u8>(),
    ) {
        let mut altered = UNCOMPRESSED_FIXTURE;
        altered[position_bytes] = replacement;
        let _result = decode(&altered);
    }

    #[test]
    fn mutating_any_generated_kv3_never_panics(
        file in any::<prop::sample::Index>(),
        position in any::<prop::sample::Index>(),
        replacement in any::<u8>(),
    ) {
        let files = generated_files();
        let mut altered = files[file.index(files.len())].clone();
        let position_bytes = position.index(altered.len());
        altered[position_bytes] = replacement;
        let _result = decode(&altered);
    }
}
