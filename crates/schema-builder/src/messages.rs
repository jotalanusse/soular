use prost::encoding::{WireType, encode_key, encode_varint};
use soular_definitions::CoordinateSettings;

use crate::error::{SchemaBuilderError, SchemaBuilderLimitKind};

pub(crate) const SERIALIZE_SLOP_BYTES: usize = 16;
const MAX_SEND_TABLES_SIZE_BYTES: usize = 4 << 20;

const SEND_TABLES_DATA_FIELD: u32 = 1;
const COORDINATE_SIZE_PARAMETERS_FIELD: u32 = 4;
const CLASSES_FIELD: u32 = 1;
const CLASS_ID_FIELD: u32 = 1;
const NETWORK_NAME_FIELD: u32 = 2;
const COORDINATE_INTEGER_BITS_FIELD: u32 = 1;
const COORDINATE_FRACTIONAL_BITS_FIELD: u32 = 2;
const MULTIPLAYER_INTEGER_BITS_FIELD: u32 = 3;
const MULTIPLAYER_FRACTIONAL_BITS_FIELD: u32 = 4;
const NORMAL_FRACTIONAL_BITS_FIELD: u32 = 5;
const ANGLE_BITS_FIELD: u32 = 6;

pub(crate) fn send_tables(
    mut message: Vec<u8>,
    coordinate_settings: Option<CoordinateSettings>,
) -> Vec<u8> {
    if let Some(settings) = coordinate_settings {
        let mut coordinates = Vec::new();
        for (field_number, value) in [
            (
                COORDINATE_INTEGER_BITS_FIELD,
                settings.coordinate_integer_bits,
            ),
            (
                COORDINATE_FRACTIONAL_BITS_FIELD,
                settings.coordinate_fractional_bits,
            ),
            (
                MULTIPLAYER_INTEGER_BITS_FIELD,
                settings.multiplayer_integer_bits,
            ),
            (
                MULTIPLAYER_FRACTIONAL_BITS_FIELD,
                settings.multiplayer_fractional_bits,
            ),
            (
                NORMAL_FRACTIONAL_BITS_FIELD,
                settings.normal_fractional_bits,
            ),
            (ANGLE_BITS_FIELD, settings.angle_bits),
        ] {
            prost::encoding::int32::encode(field_number, &value, &mut coordinates);
        }
        encode_length_delimited(COORDINATE_SIZE_PARAMETERS_FIELD, &coordinates, &mut message);
    }
    let mut data = Vec::with_capacity(message.len() + 5);
    encode_varint(message.len() as u64, &mut data);
    data.extend_from_slice(&message);
    let mut body = Vec::with_capacity(data.len() + 5);
    encode_length_delimited(SEND_TABLES_DATA_FIELD, &data, &mut body);
    body
}

pub(crate) fn class_info<'names>(class_names: impl Iterator<Item = &'names str>) -> Vec<u8> {
    let mut body = Vec::new();
    for (class_id, class_name) in (0_i32..).zip(class_names) {
        let mut entry = Vec::new();
        prost::encoding::int32::encode(CLASS_ID_FIELD, &class_id, &mut entry);
        prost::encoding::string::encode(NETWORK_NAME_FIELD, &class_name.to_owned(), &mut entry);
        encode_length_delimited(CLASSES_FIELD, &entry, &mut body);
    }
    body
}

pub(crate) fn send_tables_buffer_size_bytes(
    size_bytes: usize,
) -> Result<usize, SchemaBuilderError> {
    if size_bytes > MAX_SEND_TABLES_SIZE_BYTES {
        return Err(SchemaBuilderError::LimitExceeded {
            kind: SchemaBuilderLimitKind::SendTablesBytes,
            value: size_bytes,
            limit: MAX_SEND_TABLES_SIZE_BYTES,
        });
    }
    Ok(size_bytes + 2 * SERIALIZE_SLOP_BYTES)
}

fn encode_length_delimited(field_number: u32, bytes: &[u8], buffer: &mut Vec<u8>) {
    encode_key(field_number, WireType::LengthDelimited, buffer);
    encode_varint(bytes.len() as u64, buffer);
    buffer.extend_from_slice(bytes);
}

#[cfg(test)]
mod tests {
    use soular_test_support::TestResult;

    use super::*;

    #[test]
    fn a_send_tables_size_over_its_limit_is_refused_before_the_buffer_is_allocated() -> TestResult {
        assert_eq!(
            send_tables_buffer_size_bytes(MAX_SEND_TABLES_SIZE_BYTES)?,
            MAX_SEND_TABLES_SIZE_BYTES + 2 * SERIALIZE_SLOP_BYTES
        );
        for size_bytes in [usize::MAX, MAX_SEND_TABLES_SIZE_BYTES + 1] {
            assert!(
                matches!(
                    send_tables_buffer_size_bytes(size_bytes),
                    Err(SchemaBuilderError::LimitExceeded {
                        kind: SchemaBuilderLimitKind::SendTablesBytes,
                        ..
                    })
                ),
                "{size_bytes}"
            );
        }
        Ok(())
    }

    #[test]
    fn the_class_info_lists_each_name_with_its_class_id() {
        assert_eq!(
            class_info(["CWorld", "CTeam"].into_iter()),
            [
                0x0a, 0x0a, 0x08, 0x00, 0x12, 0x06, b'C', b'W', b'o', b'r', b'l', b'd', 0x0a, 0x09,
                0x08, 0x01, 0x12, 0x05, b'C', b'T', b'e', b'a', b'm',
            ]
        );
    }

    #[test]
    fn the_send_tables_wrap_the_message_and_its_coordinate_widths() {
        let settings = CoordinateSettings {
            coordinate_integer_bits: 14,
            coordinate_fractional_bits: 5,
            multiplayer_integer_bits: 11,
            multiplayer_fractional_bits: 3,
            normal_fractional_bits: 11,
            angle_bits: 20,
        };
        assert_eq!(
            send_tables(vec![0x0a, 0x01, b'x'], Some(settings)),
            [
                0x0a, 0x12, 0x11, 0x0a, 0x01, b'x', 0x22, 0x0c, 0x08, 14, 0x10, 5, 0x18, 11, 0x20,
                3, 0x28, 11, 0x30, 20,
            ]
        );
        assert_eq!(
            send_tables(vec![0x0a, 0x01, b'x'], None),
            [0x0a, 0x04, 0x03, 0x0a, 0x01, b'x']
        );
    }
}
