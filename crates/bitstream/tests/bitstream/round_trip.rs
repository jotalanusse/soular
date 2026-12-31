use proptest::collection::vec;
use proptest::prelude::*;
use soular_bitstream::{BITS_PER_BYTE, BitReader};
use soular_test_support::{BitWriter, TestResult};

#[derive(Debug, Clone)]
enum Operation {
    Bits { value: u64, width_bits: usize },
    Ubitvar(u32),
    Uvarint32(u32),
    Uvarint64(u64),
    SignedVarint32(i32),
    SignedVarint64(i64),
    FieldPathValue(u32),
    String(Vec<u8>),
    Bytes(Vec<u8>),
}

fn operation() -> impl Strategy<Value = Operation> {
    prop_oneof![
        (any::<u64>(), 0_usize..=64).prop_map(|(value, width_bits)| Operation::Bits {
            value: if width_bits == 64 {
                value
            } else {
                value & ((1 << width_bits) - 1)
            },
            width_bits,
        }),
        any::<u32>().prop_map(Operation::Ubitvar),
        (0_u32..16).prop_map(Operation::Ubitvar),
        (16_u32..4096).prop_map(Operation::Ubitvar),
        any::<u32>().prop_map(Operation::Uvarint32),
        any::<u64>().prop_map(Operation::Uvarint64),
        any::<i32>().prop_map(Operation::SignedVarint32),
        any::<i64>().prop_map(Operation::SignedVarint64),
        (0_u32..1 << 31).prop_map(Operation::FieldPathValue),
        vec(1_u8..=255, 0..20).prop_map(Operation::String),
        vec(any::<u8>(), 0..20).prop_map(Operation::Bytes),
    ]
}

#[test]
fn coordinates_normals_and_angles_decode_to_their_values() -> TestResult {
    let mut writer = BitWriter::new();
    writer.write_bits(0b11, 2);
    writer.write_bits(1, 1);
    writer.write_bits(99, 14);
    writer.write_bits(16, 5);
    writer.write_bits(0b00, 2);
    writer.write_bits(0, 1);
    writer.write_bits(2047, 11);
    writer.write_bits(1 << 10, 11);
    let mut reader = BitReader::new(writer.as_bytes());
    assert_eq!(
        reader.read_bit_coordinate(14, 5)?,
        -100.5,
        "a coordinate with a sign, an integer part and half reads as -(99 + 1 + 0.5)"
    );
    assert_eq!(
        reader.read_bit_coordinate(14, 5)?,
        0.0,
        "a coordinate with no parts reads as zero"
    );
    assert_eq!(reader.read_bit_normal(11)?, 1.0);
    assert_eq!(reader.read_bit_angle(11)?, 180.0);
    Ok(())
}

#[test]
fn strings_longer_than_their_limit_are_errors_and_do_not_move() -> TestResult {
    let mut reader = BitReader::new(b"abcdef\0");
    let mut buffer = Vec::new();
    assert!(reader.read_string(3, &mut buffer).is_err());
    assert_eq!(reader.position_bits(), 0);
    assert_eq!(reader.read_string(8, &mut buffer)?, b"abcdef");
    Ok(())
}

#[test]
fn byte_runs_read_back_at_every_bit_position_and_size() -> TestResult {
    for start_position_bits in 0..8 {
        for size_bytes in 0..=40_usize {
            let bytes: Vec<u8> = (0..size_bytes)
                .map(|byte_index| {
                    u8::try_from((byte_index * 37 + start_position_bits * 11 + 5) % 256).unwrap()
                })
                .collect();
            let mut writer = BitWriter::new();
            writer.write_bits(0b101_0101, start_position_bits);
            for byte in &bytes {
                writer.write_bits(u64::from(*byte), 8);
            }
            let mut reader = BitReader::new(writer.as_bytes());
            reader.read_bits(start_position_bits)?;
            let mut buffer = Vec::new();
            let read_bytes = reader.read_bytes(size_bytes, &mut buffer)?;
            assert_eq!(
                read_bytes,
                bytes.as_slice(),
                "{size_bytes} bytes at bit {start_position_bits}: the bytes read back"
            );
            assert_eq!(
                reader.position_bits(),
                start_position_bits + size_bytes * BITS_PER_BYTE,
                "{size_bytes} bytes at bit {start_position_bits}: the position is after them"
            );
            assert!(
                reader.read_bytes(1, &mut buffer).is_err(),
                "{size_bytes} bytes at bit {start_position_bits}: nothing is left"
            );
        }
    }
    Ok(())
}

#[test]
fn widths_outside_what_the_encodings_allow_are_errors() -> TestResult {
    let bytes = [0xff; 16];
    let mut reader = BitReader::new(&bytes);
    assert!(reader.read_bit_coordinate(14, 32).is_err());
    assert!(reader.read_bit_normal(0).is_err());
    assert!(reader.read_bit_normal(32).is_err());
    assert!(reader.read_bit_angle(0).is_err());
    assert!(reader.read_bit_angle(33).is_err());
    assert_eq!(
        reader.position_bits(),
        0,
        "a read with an invalid width reads nothing"
    );
    let half_turn = [0, 0, 0, 0x80];
    assert_eq!(BitReader::new(&half_turn).read_bit_angle(32)?, 180.0);
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    #[test]
    fn every_written_value_reads_back(operations in vec(operation(), 0..60)) {
        let mut writer = BitWriter::new();
        for operation in &operations {
            match operation {
                Operation::Bits { value, width_bits } => writer.write_bits(*value, *width_bits),
                Operation::Ubitvar(value) => writer.write_ubitvar(*value),
                Operation::Uvarint32(value) => writer.write_uvarint(u64::from(*value)),
                Operation::Uvarint64(value) => writer.write_uvarint(*value),
                Operation::SignedVarint32(value) => writer.write_signed_varint(i64::from(*value)),
                Operation::SignedVarint64(value) => writer.write_signed_varint(*value),
                Operation::FieldPathValue(value) => writer.write_ubitvar_field_path(*value),
                Operation::String(bytes) => writer.write_bytes(bytes).write_bits(0, 8),
                Operation::Bytes(bytes) => writer.write_bytes(bytes),
            };
        }
        let mut reader = BitReader::new(writer.as_bytes());
        let mut buffer = Vec::new();
        for operation in &operations {
            match operation {
                Operation::Bits { value, width_bits } => {
                    prop_assert_eq!(reader.read_bits(*width_bits).unwrap(), *value);
                }
                Operation::Ubitvar(value) => prop_assert_eq!(reader.read_ubitvar().unwrap(), *value),
                Operation::Uvarint32(value) => {
                    prop_assert_eq!(reader.read_uvarint32().unwrap(), *value);
                }
                Operation::Uvarint64(value) => prop_assert_eq!(reader.read_uvarint64().unwrap(), *value),
                Operation::SignedVarint32(value) => prop_assert_eq!(reader.read_signed_varint32().unwrap(), *value),
                Operation::SignedVarint64(value) => prop_assert_eq!(reader.read_signed_varint64().unwrap(), *value),
                Operation::FieldPathValue(value) => {
                    prop_assert_eq!(reader.read_ubitvar_field_path().unwrap(), *value);
                }
                Operation::String(bytes) => {
                    prop_assert_eq!(reader.read_string(64, &mut buffer).unwrap(), bytes.as_slice());
                }
                Operation::Bytes(bytes) => {
                    prop_assert_eq!(reader.read_bytes(bytes.len(), &mut buffer).unwrap(), bytes.as_slice());
                }
            }
        }
        prop_assert_eq!(reader.position_bits(), writer.size_bits());
        prop_assert!(reader.remaining_bits() < 8);
    }

    #[test]
    fn random_reads_on_random_data_never_panic(
        bytes in vec(any::<u8>(), 0..64),
        read_sizes_bits_or_bytes in vec(0_usize..80, 0..40),
    ) {
        let mut reader = BitReader::new(&bytes);
        let mut buffer = Vec::new();
        for (read_number, size_bits_or_bytes) in read_sizes_bits_or_bytes.into_iter().enumerate() {
            let read_result = match read_number % 10 {
                0 => reader.read_bits(size_bits_or_bytes).map(|_| ()),
                1 => reader.read_ubitvar().map(|_| ()),
                2 => reader.read_uvarint32().map(|_| ()),
                3 => reader.read_uvarint64().map(|_| ()),
                4 => reader.read_ubitvar_field_path().map(|_| ()),
                5 => reader.read_bit_coordinate(14, 5).map(|_| ()),
                6 => reader.read_bit_vector_normal(11).map(|_| ()),
                7 => reader.read_string(size_bits_or_bytes, &mut buffer).map(|_| ()),
                8 => reader.read_bit_angle(size_bits_or_bytes.min(31)).map(|_| ()),
                _ => reader.read_bytes(size_bits_or_bytes, &mut buffer).map(|_| ()),
            };
            if read_result.is_err() {
                break;
            }
            prop_assert!(reader.position_bits() <= bytes.len() * BITS_PER_BYTE);
        }
    }
}
