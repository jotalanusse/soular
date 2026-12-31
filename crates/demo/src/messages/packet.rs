use std::ops::Range;

use soular_bitstream::{BITS_PER_BYTE, BitError, BitReader};
use soular_ids::{MessageId, Tick};
use soular_protobuf::{WireFields, WireValue};

use crate::DemoError;

const MIN_MESSAGE_SIZE_BITS: usize = 14;
const PACKET_DATA_FIELD_NUMBER: u32 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RawMessage<'bytes> {
    pub message_id: MessageId,
    pub body: &'bytes [u8],
}

/// Wire format: `[ubitvar id][varint size][body]`.
#[derive(Debug)]
pub struct PacketMessageReader<'bytes> {
    packet_data: &'bytes [u8],
    tick: Tick,
    position_bits: usize,
    unaligned_body: Vec<u8>,
}

impl<'bytes> PacketMessageReader<'bytes> {
    /// `tick` is the packet's, named by the errors.
    pub fn new(packet_data: &'bytes [u8], tick: Tick) -> Self {
        Self {
            packet_data,
            tick,
            position_bits: 0,
            unaligned_body: Vec::new(),
        }
    }

    /// The bit in the packet data where the next message's header starts, which is where the
    /// last message read ends.
    pub fn position_bits(&self) -> usize {
        self.position_bits
    }

    /// `None` when only padding remains, shorter than the minimum message header.
    pub fn next_message(&mut self) -> Result<Option<RawMessage<'_>>, DemoError> {
        if !has_message(self.packet_data, self.position_bits) {
            return Ok(None);
        }
        let (header, body) = read_header_and_body(
            self.packet_data,
            &mut self.position_bits,
            &mut self.unaligned_body,
        )
        .map_err(|source| DemoError::InvalidMessageList {
            tick: self.tick,
            source,
        })?;
        Ok(Some(RawMessage {
            message_id: header.message_id,
            body,
        }))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct HeaderPosition {
    pub(crate) message_id: MessageId,
    pub(crate) size_bytes: usize,
    pub(crate) body_start_bits: usize,
}

pub(crate) fn has_message(packet_data: &[u8], position_bits: usize) -> bool {
    BitReader::with_position_bits(packet_data, position_bits).remaining_bits()
        >= MIN_MESSAGE_SIZE_BITS
}

pub(crate) fn read_header_and_body<'bytes>(
    packet_data: &'bytes [u8],
    position_bits: &mut usize,
    unaligned_body: &'bytes mut Vec<u8>,
) -> Result<(HeaderPosition, &'bytes [u8]), BitError> {
    let mut reader = BitReader::with_position_bits(packet_data, *position_bits);
    let message_id = MessageId(reader.read_ubitvar()?);
    let size_bytes = reader.read_uvarint32()? as usize;
    let body_start_bits = reader.position_bits();
    let body = reader.read_bytes(size_bytes, unaligned_body)?;
    *position_bits = reader.position_bits();
    let header = HeaderPosition {
        message_id,
        size_bytes,
        body_start_bits,
    };
    Ok((header, body))
}

pub(crate) fn read_header(
    packet_data: &[u8],
    position_bits: &mut usize,
) -> Result<HeaderPosition, BitError> {
    let mut reader = BitReader::with_position_bits(packet_data, *position_bits);
    let message_id = MessageId(reader.read_ubitvar()?);
    let size_bytes = reader.read_uvarint32()? as usize;
    let body_start_bits = reader.position_bits();
    reader.skip_bits(size_bytes.saturating_mul(BITS_PER_BYTE))?;
    *position_bits = reader.position_bits();
    Ok(HeaderPosition {
        message_id,
        size_bytes,
        body_start_bits,
    })
}

pub(crate) fn read_body<'bytes>(
    packet_data: &'bytes [u8],
    header: HeaderPosition,
    unaligned_body: &'bytes mut Vec<u8>,
) -> Result<&'bytes [u8], BitError> {
    BitReader::with_position_bits(packet_data, header.body_start_bits)
        .read_bytes(header.size_bytes, unaligned_body)
}

pub(crate) fn packet_data_range(body: &[u8]) -> Option<Range<usize>> {
    let mut packet_data_range = 0..0;
    for field in WireFields::new(body) {
        let field = field.ok()?;
        match (field.number, field.value) {
            (PACKET_DATA_FIELD_NUMBER, WireValue::LengthDelimited(range)) => {
                packet_data_range = range;
            }
            (PACKET_DATA_FIELD_NUMBER, _) => return None,
            _ => {}
        }
    }
    Some(packet_data_range)
}

#[cfg(test)]
mod tests {
    use proptest::collection::vec;
    use proptest::prelude::*;
    use prost::Message;
    use soular_ids::GameTick;
    use soular_protos::CDemoPacket;
    use soular_test_support::{BitWriter, TestResult};

    use super::*;

    fn prost_packet_data(body: &[u8]) -> Option<Vec<u8>> {
        CDemoPacket::decode(body)
            .ok()
            .map(|packet| packet.data.unwrap_or_default())
    }

    fn write_message(writer: &mut BitWriter, message_id: u32, body: &[u8]) {
        writer
            .write_ubitvar(message_id)
            .write_uvarint(u64::try_from(body.len()).unwrap())
            .write_bytes(body);
    }

    #[test]
    fn messages_of_every_id_width_are_read_until_the_padding() -> TestResult {
        let mut writer = BitWriter::new();
        write_message(&mut writer, 4, &[1, 2]);
        write_message(&mut writer, 40, &[]);
        write_message(&mut writer, 300, &[9, 8, 7]);
        writer.write_bits(0, 5);
        let mut reader = PacketMessageReader::new(writer.as_bytes(), Tick::Signon);
        let mut read_messages = Vec::new();
        while let Some(message) = reader.next_message()? {
            read_messages.push((message.message_id.0, message.body.to_vec()));
        }
        assert_eq!(
            read_messages,
            vec![(4, vec![1, 2]), (40, vec![]), (300, vec![9, 8, 7])]
        );
        Ok(())
    }

    #[test]
    fn a_body_longer_than_the_packet_is_an_invalid_message_list_at_its_tick() {
        let mut writer = BitWriter::new();
        writer.write_bits(4, 6).write_bits(50, 8).write_bits(0, 16);
        let tick = Tick::Game(GameTick(7));
        let mut reader = PacketMessageReader::new(writer.as_bytes(), tick);
        assert!(matches!(
            reader.next_message(),
            Err(DemoError::InvalidMessageList {
                tick: error_tick,
                source: BitError::ReadPastEnd { .. },
            }) if error_tick == tick
        ));
    }

    #[test]
    fn an_empty_packet_has_no_messages() -> TestResult {
        assert!(
            PacketMessageReader::new(&[], Tick::Signon)
                .next_message()?
                .is_none()
        );
        assert!(
            PacketMessageReader::new(&[0], Tick::Signon)
                .next_message()?
                .is_none()
        );
        Ok(())
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(2048))]

        #[test]
        fn packet_data_is_found_where_prost_finds_it(body in vec(any::<u8>(), 0..64)) {
            if let Some(range) = packet_data_range(&body) {
                prop_assert_eq!(Some(body[range].to_vec()), prost_packet_data(&body));
            }
        }

        #[test]
        fn encoded_packets_with_extra_fields_give_the_same_data(
            packet_data in vec(any::<u8>(), 0..300),
            earlier_packet_data in proptest::option::of(vec(any::<u8>(), 0..20)),
            unknown_varint in proptest::option::of(any::<u64>()),
        ) {
            let mut body = Vec::new();
            if let Some(earlier) = &earlier_packet_data {
                body.extend(CDemoPacket { data: Some(earlier.clone()) }.encode_to_vec());
            }
            if let Some(varint) = unknown_varint {
                body.push(9 << 3);
                let mut remaining = varint;
                while remaining >= 0x80 {
                    body.push(u8::try_from(remaining & 0x7f).unwrap() | 0x80);
                    remaining >>= 7;
                }
                body.push(u8::try_from(remaining).unwrap());
            }
            body.extend(CDemoPacket { data: Some(packet_data.clone()) }.encode_to_vec());
            let range = packet_data_range(&body).unwrap();
            prop_assert_eq!(&body[range], packet_data.as_slice());
            prop_assert_eq!(prost_packet_data(&body), Some(packet_data));
        }
    }
}
