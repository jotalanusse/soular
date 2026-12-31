use std::fmt;
use std::ops::Range;

const MAX_VARINT64_BYTES: usize = 10;
const CONTINUATION_BIT: u8 = 0x80;
const PAYLOAD_BITS: u8 = 0x7f;
const WIRE_TYPE_BITS: u32 = 3;
const WIRE_TYPE_MASK: u32 = 7;
const WIRE_TYPE_VARINT: u32 = 0;
const WIRE_TYPE_FIXED64: u32 = 1;
const WIRE_TYPE_LENGTH_DELIMITED: u32 = 2;
const WIRE_TYPE_GROUP_START: u32 = 3;
const WIRE_TYPE_GROUP_END: u32 = 4;
const WIRE_TYPE_FIXED32: u32 = 5;

pub const MAX_NESTING_DEPTH: usize = 100;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WireField {
    pub number: u32,
    pub value: WireValue,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WireValue {
    Varint(u64),
    Fixed64(u64),
    /// The range indexes the original message body.
    LengthDelimited(Range<usize>),
    /// The original group body, excluding its matched start and end tags.
    Group(Range<usize>),
    Fixed32(u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("cannot read the protobuf field at byte {position_bytes}")]
pub struct WireError {
    pub position_bytes: usize,
    /// The error that caused it.
    pub source: WireProblem,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum WireProblem {
    #[error("the value goes past the end of the message")]
    ValuePastEnd,
    #[error("the tag {tag} has field number 0 or one wider than 29 bits")]
    InvalidFieldNumber { tag: u64 },
    #[error("wire type {wire_type} is invalid")]
    InvalidWireType { wire_type: u32 },
    #[error("a varint does not end within 10 bytes or overflows 64 bits")]
    InvalidVarint,
    #[error("a group end does not match an open group")]
    UnmatchedGroupEnd,
    #[error("{kind} is {value}, over the limit of {limit}")]
    LimitExceeded {
        kind: WireLimitKind,
        value: usize,
        limit: usize,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum WireLimitKind {
    NestingDepth,
}

impl fmt::Display for WireLimitKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::NestingDepth => "the nesting depth",
        })
    }
}

/// Borrows field bodies without copying. After an error, yields no more fields.
/// Groups nested deeper than [`MAX_NESTING_DEPTH`] are rejected.
#[derive(Debug, Clone)]
pub struct WireFields<'bytes> {
    bytes: &'bytes [u8],
    position_bytes: usize,
}

impl<'bytes> WireFields<'bytes> {
    pub fn new(bytes: &'bytes [u8]) -> Self {
        Self {
            bytes,
            position_bytes: 0,
        }
    }

    pub fn position_bytes(&self) -> usize {
        self.position_bytes
    }

    fn read_field(&mut self, group_depth: usize) -> Result<WireField, WireProblem> {
        let tag = self.read_tag()?;
        let field_number = tag >> WIRE_TYPE_BITS;
        let value = match tag & WIRE_TYPE_MASK {
            WIRE_TYPE_VARINT => WireValue::Varint(self.read_uvarint()?),
            WIRE_TYPE_FIXED64 => WireValue::Fixed64(u64::from_le_bytes(self.take_array()?)),
            WIRE_TYPE_LENGTH_DELIMITED => {
                let size_bytes =
                    usize::try_from(self.read_uvarint()?).map_err(|_| WireProblem::ValuePastEnd)?;
                let start_position_bytes = self.position_bytes;
                self.take_bytes(size_bytes)?;
                WireValue::LengthDelimited(start_position_bytes..self.position_bytes)
            }
            WIRE_TYPE_GROUP_START => WireValue::Group(self.read_group(field_number, group_depth)?),
            WIRE_TYPE_GROUP_END => return Err(WireProblem::UnmatchedGroupEnd),
            WIRE_TYPE_FIXED32 => WireValue::Fixed32(u32::from_le_bytes(self.take_array()?)),
            wire_type => return Err(WireProblem::InvalidWireType { wire_type }),
        };
        Ok(WireField {
            number: field_number,
            value,
        })
    }

    fn read_group(&mut self, number: u32, depth: usize) -> Result<Range<usize>, WireProblem> {
        let depth = depth + 1;
        if depth > MAX_NESTING_DEPTH {
            return Err(WireProblem::LimitExceeded {
                kind: WireLimitKind::NestingDepth,
                value: depth,
                limit: MAX_NESTING_DEPTH,
            });
        }
        let start_position_bytes = self.position_bytes;
        loop {
            let tag_position_bytes = self.position_bytes;
            let tag = self.read_tag()?;
            if tag & WIRE_TYPE_MASK == WIRE_TYPE_GROUP_END {
                if tag >> WIRE_TYPE_BITS != number {
                    return Err(WireProblem::UnmatchedGroupEnd);
                }
                return Ok(start_position_bytes..tag_position_bytes);
            }
            self.position_bytes = tag_position_bytes;
            self.read_field(depth)?;
        }
    }

    fn read_tag(&mut self) -> Result<u32, WireProblem> {
        let raw_tag = self.read_uvarint()?;
        u32::try_from(raw_tag)
            .ok()
            .filter(|tag| tag >> WIRE_TYPE_BITS != 0)
            .ok_or(WireProblem::InvalidFieldNumber { tag: raw_tag })
    }

    fn take_array<const SIZE_BYTES: usize>(&mut self) -> Result<[u8; SIZE_BYTES], WireProblem> {
        self.take_bytes(SIZE_BYTES)?
            .first_chunk()
            .copied()
            .ok_or(WireProblem::ValuePastEnd)
    }

    fn take_bytes(&mut self, size_bytes: usize) -> Result<&'bytes [u8], WireProblem> {
        let taken = self
            .position_bytes
            .checked_add(size_bytes)
            .and_then(|end_position_bytes| self.bytes.get(self.position_bytes..end_position_bytes))
            .ok_or(WireProblem::ValuePastEnd)?;
        self.position_bytes += size_bytes;
        Ok(taken)
    }

    fn read_uvarint(&mut self) -> Result<u64, WireProblem> {
        let mut value = 0_u64;
        for varint_byte_number in 0..MAX_VARINT64_BYTES {
            let [byte] = self.take_array()?;
            value |= u64::from(byte & PAYLOAD_BITS) << (7 * varint_byte_number);
            if byte & CONTINUATION_BIT == 0 {
                return if varint_byte_number < MAX_VARINT64_BYTES - 1 || byte <= 1 {
                    Ok(value)
                } else {
                    Err(WireProblem::InvalidVarint)
                };
            }
        }
        Err(WireProblem::InvalidVarint)
    }
}

impl Iterator for WireFields<'_> {
    type Item = Result<WireField, WireError>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.position_bytes >= self.bytes.len() {
            return None;
        }
        let start_position_bytes = self.position_bytes;
        let field_read = self.read_field(0);
        if field_read.is_err() {
            self.position_bytes = self.bytes.len();
        }
        Some(field_read.map_err(|source| WireError {
            position_bytes: start_position_bytes,
            source,
        }))
    }
}

#[cfg(test)]
mod tests {
    use proptest::collection::vec;
    use proptest::prelude::*;
    use prost::Message;
    use soular_test_support::{TestResult, push_uvarint};

    use super::*;

    const PACKET_DATA_FIELD_NUMBER: u32 = 3;

    #[derive(Clone, PartialEq, Message)]
    struct CDemoPacket {
        #[prost(bytes = "vec", optional, tag = "3")]
        data: Option<Vec<u8>>,
    }

    #[derive(Clone, PartialEq, Message)]
    struct CModifierTableEntry {
        #[prost(int32, optional, tag = "1")]
        entry_type: Option<i32>,
        #[prost(uint32, optional, tag = "3")]
        serial_number: Option<u32>,
        #[prost(float, optional, tag = "8")]
        duration: Option<f32>,
        #[prost(uint64, optional, tag = "35")]
        uint1: Option<u64>,
        #[prost(message, optional, tag = "40")]
        vec1: Option<CMsgVector>,
    }

    #[derive(Clone, PartialEq, Message)]
    struct CMsgVector {
        #[prost(float, optional, tag = "1")]
        x: Option<f32>,
    }

    #[derive(Debug, Clone)]
    enum GeneratedValue {
        Varint(u64),
        Fixed64(u64),
        Bytes(Vec<u8>),
        Fixed32(u32),
    }

    fn field(number: u32, value: WireValue) -> WireField {
        WireField { number, value }
    }

    fn first_problem(bytes: &[u8]) -> Result<WireProblem, &'static str> {
        match WireFields::new(bytes).next() {
            Some(Err(error)) => Ok(error.source),
            Some(Ok(_)) => Err("the first field is read"),
            None => Err("no field"),
        }
    }

    fn generated_field() -> impl Strategy<Value = (u32, GeneratedValue)> {
        let unknown = (
            4_u32..4096,
            prop_oneof![
                any::<u64>().prop_map(GeneratedValue::Varint),
                any::<u64>().prop_map(GeneratedValue::Fixed64),
                vec(any::<u8>(), 0..128).prop_map(GeneratedValue::Bytes),
                any::<u32>().prop_map(GeneratedValue::Fixed32),
            ],
        );
        let packet_data = vec(any::<u8>(), 0..128)
            .prop_map(|bytes| (PACKET_DATA_FIELD_NUMBER, GeneratedValue::Bytes(bytes)));
        prop_oneof![unknown, packet_data]
    }

    fn encoded_fields(fields: &[(u32, GeneratedValue)]) -> (Vec<u8>, Vec<WireField>) {
        let mut bytes = Vec::new();
        let mut expected = Vec::new();
        for (number, value) in fields {
            let wire_type = match value {
                GeneratedValue::Varint(_) => 0,
                GeneratedValue::Fixed64(_) => 1,
                GeneratedValue::Bytes(_) => 2,
                GeneratedValue::Fixed32(_) => 5,
            };
            push_uvarint(&mut bytes, u64::from(number << 3 | wire_type));
            let value = match value {
                GeneratedValue::Varint(value) => {
                    push_uvarint(&mut bytes, *value);
                    WireValue::Varint(*value)
                }
                GeneratedValue::Fixed64(value) => {
                    bytes.extend_from_slice(&value.to_le_bytes());
                    WireValue::Fixed64(*value)
                }
                GeneratedValue::Bytes(value) => {
                    push_uvarint(&mut bytes, u64::try_from(value.len()).unwrap_or(u64::MAX));
                    let position_bytes = bytes.len();
                    bytes.extend_from_slice(value);
                    WireValue::LengthDelimited(position_bytes..bytes.len())
                }
                GeneratedValue::Fixed32(value) => {
                    bytes.extend_from_slice(&value.to_le_bytes());
                    WireValue::Fixed32(*value)
                }
            };
            expected.push(field(*number, value));
        }
        (bytes, expected)
    }

    #[test]
    fn fields_of_a_real_message_are_read_in_order() -> TestResult {
        let entry = CModifierTableEntry {
            entry_type: Some(2),
            serial_number: Some(300),
            duration: Some(1.5),
            vec1: Some(CMsgVector { x: Some(1.0) }),
            uint1: Some(u64::MAX),
        };
        let bytes = entry.encode_to_vec();
        let fields: Vec<WireField> = WireFields::new(&bytes).map(Result::unwrap).collect();
        assert_eq!(fields[0], field(1, WireValue::Varint(2)));
        assert_eq!(fields[1], field(3, WireValue::Varint(300)));
        assert_eq!(fields[2], field(8, WireValue::Fixed32(1.5_f32.to_bits())));
        assert_eq!(fields[3], field(35, WireValue::Varint(u64::MAX)));
        let WireValue::LengthDelimited(range) = &fields[4].value else {
            panic!("field 40 is length-delimited, not {:?}", fields[4]);
        };
        assert_eq!(fields[4].number, 40);
        assert_eq!(CMsgVector::decode(&bytes[range.clone()])?.x, Some(1.0));
        Ok(())
    }

    #[test]
    fn a_varint_past_64_bits_is_an_error_as_in_prost() -> TestResult {
        let mut overflowing = vec![0x08];
        overflowing.extend([0xff; 9]);
        overflowing.push(0x02);
        assert_eq!(first_problem(&overflowing)?, WireProblem::InvalidVarint);
        assert!(CModifierTableEntry::decode(overflowing.as_slice()).is_err());
        Ok(())
    }

    #[test]
    fn truncated_and_unclosed_group_fields_are_errors() -> TestResult {
        assert_eq!(
            first_problem(&[0x08])?,
            WireProblem::ValuePastEnd,
            "a varint field without its value"
        );
        assert_eq!(
            first_problem(&[0x0b])?,
            WireProblem::ValuePastEnd,
            "a group start without its end"
        );
        assert_eq!(
            first_problem(&[0x00, 0x01])?,
            WireProblem::InvalidFieldNumber { tag: 0 },
            "field number 0"
        );
        assert_eq!(
            first_problem(&[0x80, 0x80, 0x80, 0x80, 0x10])?,
            WireProblem::InvalidFieldNumber { tag: 1 << 32 },
            "a tag wider than 32 bits"
        );
        for wire_type in [6, 7] {
            assert_eq!(
                first_problem(&[0x08 | wire_type, 0x01])?,
                WireProblem::InvalidWireType {
                    wire_type: u32::from(wire_type)
                }
            );
        }
        assert_eq!(
            first_problem(&[0x1a, 0x05, 0x01])?,
            WireProblem::ValuePastEnd
        );
        let mut fields = WireFields::new(&[0x1a, 0x05, 0x01]);
        assert!(fields.next().ok_or("no field")?.is_err());
        assert!(fields.next().is_none(), "nothing is read after an error");
        Ok(())
    }

    #[test]
    fn groups_keep_ordered_bodies_and_require_matching_end_tags() -> TestResult {
        let bytes = [0x0b, 0x10, 1, 0x1b, 0x20, 2, 0x1c, 0x10, 3, 0x0c, 0x28, 4];
        let fields: Vec<_> = WireFields::new(&bytes).collect::<Result<_, _>>()?;
        assert_eq!(
            fields,
            [
                field(1, WireValue::Group(1..9)),
                field(5, WireValue::Varint(4))
            ]
        );
        let nested: Vec<_> = WireFields::new(&bytes[1..9]).collect::<Result<_, _>>()?;
        assert_eq!(
            nested,
            [
                field(2, WireValue::Varint(1)),
                field(3, WireValue::Group(3..5)),
                field(2, WireValue::Varint(3)),
            ]
        );
        for (invalid, expected) in [
            (&[0x0c][..], WireProblem::UnmatchedGroupEnd),
            (&[0x0b, 0x14], WireProblem::UnmatchedGroupEnd),
            (&[0x0b, 0, 0x0c], WireProblem::InvalidFieldNumber { tag: 0 }),
        ] {
            assert_eq!(first_problem(invalid)?, expected, "{invalid:?}");
            assert!(CDemoPacket::decode(invalid).is_err());
        }
        assert!(CDemoPacket::decode(bytes.as_slice()).is_ok());
        Ok(())
    }

    #[test]
    fn a_wire_error_names_the_byte_and_carries_the_problem() -> TestResult {
        let truncated = WireFields::new(&[0x08])
            .next()
            .ok_or("no field")?
            .unwrap_err();
        assert_eq!(
            truncated.to_string(),
            "cannot read the protobuf field at byte 0"
        );
        assert_eq!(
            std::error::Error::source(&truncated)
                .ok_or("no source")?
                .to_string(),
            "the value goes past the end of the message"
        );
        assert_eq!(truncated.source, WireProblem::ValuePastEnd);
        let mut nested = vec![0x0b; 101];
        nested.extend(std::iter::repeat_n(0x0c, 101));
        let too_deep = WireFields::new(&nested)
            .next()
            .ok_or("no group")?
            .unwrap_err();
        assert_eq!(
            too_deep.source,
            WireProblem::LimitExceeded {
                kind: WireLimitKind::NestingDepth,
                value: MAX_NESTING_DEPTH + 1,
                limit: MAX_NESTING_DEPTH,
            }
        );
        assert_eq!(
            std::error::Error::source(&too_deep)
                .ok_or("no source")?
                .to_string(),
            "the nesting depth is 101, over the limit of 100"
        );
        Ok(())
    }

    #[test]
    fn groups_are_bounded_before_recursion_can_exhaust_the_stack() -> TestResult {
        for depth in [MAX_NESTING_DEPTH, MAX_NESTING_DEPTH + 1] {
            let mut bytes = vec![0x0b; depth];
            bytes.extend(std::iter::repeat_n(0x0c, depth));
            let result = WireFields::new(&bytes).next().ok_or("no group")?;
            assert_eq!(result.is_ok(), depth == MAX_NESTING_DEPTH);
            assert_eq!(
                CDemoPacket::decode(bytes.as_slice()).is_ok(),
                result.is_ok()
            );
        }
        Ok(())
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(2048))]

        #[test]
        fn generated_wire_fields_keep_their_values_and_match_prost(
            fields in vec(generated_field(), 1..32),
        ) {
            let (bytes, expected) = encoded_fields(&fields);
            let actual: Result<Vec<_>, _> = WireFields::new(&bytes).collect();
            prop_assert_eq!(actual.unwrap(), expected);
            let packet = CDemoPacket::decode(bytes.as_slice()).unwrap();
            let expected_data = fields.iter().rev().find_map(|(number, value)| {
                if let (PACKET_DATA_FIELD_NUMBER, GeneratedValue::Bytes(value)) = (*number, value) {
                    Some(value.clone())
                } else {
                    None
                }
            });
            prop_assert_eq!(packet.data, expected_data);
        }

        #[test]
        fn arbitrary_wire_data_never_panics_and_stops_after_an_error(
            bytes in vec(any::<u8>(), 0..64),
        ) {
            let mut fields = WireFields::new(&bytes);
            let _ = fields.by_ref().collect::<Result<Vec<_>, _>>();
            prop_assert!(fields.next().is_none());
        }
    }
}
