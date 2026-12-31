use crate::{BitError, BitLimitKind};

pub const BITS_PER_BYTE: usize = 8;
const MAX_READ_WIDTH_BITS: usize = 64;
const MAX_VARINT32_BYTES: usize = 5;
const MAX_VARINT64_BYTES: usize = 10;
const MAX_PEEK_BITS: usize = 56;
const CONTINUATION_BIT: u64 = 0x80;
const PAYLOAD_BITS: u64 = 0x7f;

/// Reads bits least significant first.
#[derive(Debug, Clone)]
pub struct BitReader<'bytes> {
    bytes: &'bytes [u8],
    position_bits: usize,
    size_bits: usize,
}

impl<'bytes> BitReader<'bytes> {
    pub fn new(bytes: &'bytes [u8]) -> Self {
        Self {
            bytes,
            position_bits: 0,
            size_bits: bytes.len() * BITS_PER_BYTE,
        }
    }

    /// Clamps `position_bits` to the end of the buffer.
    pub fn with_position_bits(bytes: &'bytes [u8], position_bits: usize) -> Self {
        let mut reader = Self::new(bytes);
        reader.position_bits = position_bits.min(reader.size_bits);
        reader
    }

    pub fn position_bits(&self) -> usize {
        self.position_bits
    }

    pub fn remaining_bits(&self) -> usize {
        self.size_bits - self.position_bits
    }

    /// Rejects positions past the end of the buffer.
    pub fn set_position_bits(&mut self, position_bits: usize) -> Result<(), BitError> {
        if position_bits > self.size_bits {
            return Err(BitError::SeekPastEnd {
                target_position_bits: position_bits,
                buffer_size_bits: self.size_bits,
            });
        }
        self.position_bits = position_bits;
        Ok(())
    }

    /// Reads up to 64 bits into the low bits of the result.
    pub fn read_bits(&mut self, width_bits: usize) -> Result<u64, BitError> {
        if width_bits > MAX_READ_WIDTH_BITS {
            return Err(BitError::LimitExceeded {
                kind: BitLimitKind::ReadWidth,
                value: width_bits,
                limit: MAX_READ_WIDTH_BITS,
                position_bits: self.position_bits,
            });
        }
        self.ensure_available(width_bits)?;
        if width_bits == 0 {
            return Ok(0);
        }
        let byte_index = self.position_bits / BITS_PER_BYTE;
        let shift_bits = self.position_bits % BITS_PER_BYTE;
        let mut value = self.load_word(byte_index) >> shift_bits;
        if width_bits <= MAX_PEEK_BITS {
            self.position_bits += width_bits;
            return Ok(value & ((1 << width_bits) - 1));
        }
        if width_bits + shift_bits > MAX_READ_WIDTH_BITS {
            let ninth_byte = self.bytes.get(byte_index + 8).copied().unwrap_or_default();
            value |= u64::from(ninth_byte) << (MAX_READ_WIDTH_BITS - shift_bits);
        }
        self.position_bits += width_bits;
        Ok(value & low_bits_mask(width_bits))
    }

    pub fn read_bit(&mut self) -> Result<bool, BitError> {
        if self.position_bits >= self.size_bits {
            return Err(BitError::ReadPastEnd {
                position_bits: self.position_bits,
                requested_bits: 1,
                buffer_size_bits: self.size_bits,
            });
        }
        let byte = self.bytes[self.position_bits / BITS_PER_BYTE];
        let bit = (byte >> (self.position_bits % BITS_PER_BYTE)) & 1;
        self.position_bits += 1;
        Ok(bit == 1)
    }

    fn read_byte(&mut self) -> Result<u8, BitError> {
        self.ensure_available(BITS_PER_BYTE)?;
        let byte_index = self.position_bits / BITS_PER_BYTE;
        let shift_bits = self.position_bits % BITS_PER_BYTE;
        let mut byte = self.bytes[byte_index] >> shift_bits;
        if shift_bits != 0 {
            byte |= self.bytes[byte_index + 1] << (BITS_PER_BYTE - shift_bits);
        }
        self.position_bits += BITS_PER_BYTE;
        Ok(byte)
    }

    /// Reads at most five bytes, at any bit position. Discards overflow bits as Valve does.
    #[inline]
    pub fn read_uvarint32(&mut self) -> Result<u32, BitError> {
        let start_position_bits = self.position_bits;
        let first = u64::from(self.read_byte()?);
        if first & CONTINUATION_BIT == 0 {
            return Ok(low_u32(first));
        }
        self.read_uvarint32_tail(first & PAYLOAD_BITS, start_position_bits)
    }

    fn read_uvarint32_tail(
        &mut self,
        mut value: u64,
        start_position_bits: usize,
    ) -> Result<u32, BitError> {
        for varint_byte_number in 1..MAX_VARINT32_BYTES {
            let byte = u64::from(self.read_byte()?);
            value |= (byte & PAYLOAD_BITS) << (7 * varint_byte_number);
            if byte & CONTINUATION_BIT == 0 {
                return Ok(low_u32(value));
            }
        }
        Err(BitError::InvalidVarint {
            position_bits: start_position_bits,
        })
    }

    /// Reads at most ten bytes, at any bit position. Discards overflow bits as Valve does.
    pub fn read_uvarint64(&mut self) -> Result<u64, BitError> {
        let start_position_bits = self.position_bits;
        let mut value: u64 = 0;
        for varint_byte_number in 0..MAX_VARINT64_BYTES {
            let byte = u64::from(self.read_byte()?);
            value |= (byte & PAYLOAD_BITS) << (7 * varint_byte_number);
            if byte & CONTINUATION_BIT == 0 {
                return Ok(value);
            }
        }
        Err(BitError::InvalidVarint {
            position_bits: start_position_bits,
        })
    }

    /// Decodes a zigzag-encoded signed varint.
    pub fn read_signed_varint32(&mut self) -> Result<i32, BitError> {
        let value = self.read_uvarint32()?;
        Ok((value >> 1).cast_signed() ^ -(value & 1).cast_signed())
    }

    /// Decodes a zigzag-encoded signed varint.
    pub fn read_signed_varint64(&mut self) -> Result<i64, BitError> {
        let value = self.read_uvarint64()?;
        Ok((value >> 1).cast_signed() ^ -(value & 1).cast_signed())
    }

    /// Peeks at most 56 bits, zero-filling beyond the end of the buffer.
    pub fn peek_bits(&self, width_bits: usize) -> u64 {
        let width_bits = width_bits.min(MAX_PEEK_BITS);
        let byte_index = self.position_bits / BITS_PER_BYTE;
        let shift_bits = self.position_bits % BITS_PER_BYTE;
        (self.load_word(byte_index) >> shift_bits) & low_bits_mask(width_bits)
    }

    /// Replaces `buffer` with the string, excluding its null terminator.
    pub fn read_string<'buffer>(
        &mut self,
        max_size_bytes: usize,
        buffer: &'buffer mut Vec<u8>,
    ) -> Result<&'buffer [u8], BitError> {
        buffer.clear();
        self.append_string(max_size_bytes, buffer)?;
        Ok(buffer)
    }

    /// Bounds the total buffer length and restores the buffer on error.
    pub fn append_string(
        &mut self,
        max_size_bytes: usize,
        buffer: &mut Vec<u8>,
    ) -> Result<(), BitError> {
        let start_position_bits = self.position_bits;
        let start_size_bytes = buffer.len();
        let restore = |reader: &mut Self, buffer: &mut Vec<u8>, error| {
            reader.position_bits = start_position_bits;
            buffer.truncate(start_size_bytes);
            Err(error)
        };
        loop {
            let byte = match self.read_bits(BITS_PER_BYTE) {
                Ok(byte) => low_u8(byte),
                Err(error) => return restore(self, buffer, error),
            };
            if byte == 0 {
                return Ok(());
            }
            if buffer.len() >= max_size_bytes {
                let error = BitError::LimitExceeded {
                    kind: BitLimitKind::StringSize,
                    value: buffer.len() + 1,
                    limit: max_size_bytes,
                    position_bits: start_position_bits,
                };
                return restore(self, buffer, error);
            }
            buffer.push(byte);
        }
    }

    /// Borrows aligned bytes; copies unaligned bytes into `buffer`.
    pub fn read_bytes<'buffer>(
        &mut self,
        size_bytes: usize,
        buffer: &'buffer mut Vec<u8>,
    ) -> Result<&'buffer [u8], BitError>
    where
        'bytes: 'buffer,
    {
        let size_bits = size_bytes.saturating_mul(BITS_PER_BYTE);
        self.ensure_available(size_bits)?;
        if self.position_bits.is_multiple_of(BITS_PER_BYTE) {
            let start_byte_index = self.position_bits / BITS_PER_BYTE;
            self.position_bits += size_bits;
            return Ok(&self.bytes[start_byte_index..start_byte_index + size_bytes]);
        }
        let shift_bits = self.position_bits % BITS_PER_BYTE;
        let start_byte_index = self.position_bits / BITS_PER_BYTE;
        let source = self
            .bytes
            .get(start_byte_index..=start_byte_index + size_bytes)
            .ok_or(BitError::ReadPastEnd {
                position_bits: self.position_bits,
                requested_bits: size_bits,
                buffer_size_bits: self.size_bits,
            })?;
        buffer.clear();
        buffer.extend(
            source
                .iter()
                .zip(&source[1..])
                .map(|(low_byte, high_byte)| {
                    (low_byte >> shift_bits) | (high_byte << (BITS_PER_BYTE - shift_bits))
                }),
        );
        self.position_bits += size_bits;
        Ok(buffer)
    }

    /// Replaces the contents of `buffer`.
    pub fn read_bytes_into(
        &mut self,
        size_bytes: usize,
        buffer: &mut Vec<u8>,
    ) -> Result<(), BitError> {
        if self.position_bits.is_multiple_of(BITS_PER_BYTE) {
            let mut unused_buffer = Vec::new();
            let bytes = self.read_bytes(size_bytes, &mut unused_buffer)?;
            buffer.clear();
            buffer.extend_from_slice(bytes);
            return Ok(());
        }
        self.read_bytes(size_bytes, buffer)?;
        Ok(())
    }

    pub fn skip_bits(&mut self, size_bits: usize) -> Result<(), BitError> {
        self.ensure_available(size_bits)?;
        self.position_bits += size_bits;
        Ok(())
    }

    fn ensure_available(&self, size_bits: usize) -> Result<(), BitError> {
        if size_bits > self.remaining_bits() {
            return Err(BitError::ReadPastEnd {
                position_bits: self.position_bits,
                requested_bits: size_bits,
                buffer_size_bits: self.size_bits,
            });
        }
        Ok(())
    }

    fn load_word(&self, byte_index: usize) -> u64 {
        let remaining_bytes = self.bytes.get(byte_index..).unwrap_or_default();
        if let Some(word) = remaining_bytes.first_chunk::<8>() {
            return u64::from_le_bytes(*word);
        }
        let mut word = [0_u8; 8];
        let available_size_bytes = remaining_bytes.len().min(word.len());
        word[..available_size_bytes].copy_from_slice(&remaining_bytes[..available_size_bytes]);
        u64::from_le_bytes(word)
    }
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "callers pass values of at most 32 bits, or want the low 32 bits"
)]
pub(crate) fn low_u32(value: u64) -> u32 {
    value as u32
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "callers pass values of at most 8 bits"
)]
fn low_u8(value: u64) -> u8 {
    value as u8
}

fn low_bits_mask(width_bits: usize) -> u64 {
    if width_bits >= MAX_READ_WIDTH_BITS {
        u64::MAX
    } else {
        (1 << width_bits) - 1
    }
}

#[cfg(test)]
mod tests {
    use soular_test_support::TestResult;

    use super::*;

    #[test]
    fn bits_are_read_least_significant_first() -> TestResult {
        let mut reader = BitReader::new(&[0b1010_0110, 0xff]);
        assert_eq!(reader.read_bits(3)?, 0b110);
        assert_eq!(reader.read_bits(5)?, 0b10100);
        assert_eq!(reader.read_bits(8)?, 0xff);
        assert_eq!(reader.remaining_bits(), 0);
        Ok(())
    }

    #[test]
    fn reads_past_the_end_are_errors() -> TestResult {
        let mut reader = BitReader::new(&[0xff]);
        reader.read_bits(5)?;
        assert_eq!(
            reader.read_bits(4),
            Err(BitError::ReadPastEnd {
                position_bits: 5,
                requested_bits: 4,
                buffer_size_bits: 8
            })
        );
        assert_eq!(reader.position_bits(), 5, "a failed read does not move");
        let error = reader.read_bits(65).unwrap_err();
        assert!(matches!(
            error,
            BitError::LimitExceeded {
                kind: BitLimitKind::ReadWidth,
                ..
            }
        ));
        assert_eq!(
            error.to_string(),
            "the read width in bits is 65, over the limit of 64 at bit 5"
        );
        assert_eq!(
            reader.set_position_bits(9),
            Err(BitError::SeekPastEnd {
                target_position_bits: 9,
                buffer_size_bits: 8
            })
        );
        Ok(())
    }

    #[test]
    fn a_failed_string_read_leaves_the_position_and_buffer_as_they_were() -> TestResult {
        let mut buffer = b"key".to_vec();
        let mut unterminated = BitReader::new(b"ab");
        assert!(matches!(
            unterminated.append_string(16, &mut buffer),
            Err(BitError::ReadPastEnd { .. })
        ));
        let mut too_long = BitReader::new(b"abcdef\0");
        let error = too_long.append_string(5, &mut buffer).unwrap_err();
        assert!(matches!(
            error,
            BitError::LimitExceeded {
                kind: BitLimitKind::StringSize,
                ..
            }
        ));
        assert_eq!(
            error.to_string(),
            "the string size in bytes is 6, over the limit of 5 at bit 0"
        );
        assert_eq!(
            (unterminated.position_bits(), too_long.position_bits()),
            (0, 0)
        );
        assert_eq!(buffer, b"key");
        too_long.append_string(9, &mut buffer)?;
        assert_eq!(buffer, b"keyabcdef");
        assert_eq!(too_long.position_bits(), 56);
        Ok(())
    }

    #[test]
    fn boundary_width_reads_work_at_every_bit_position() -> TestResult {
        let bytes: Vec<u8> = (1..=10).collect();
        let expected = u128::from_le_bytes([1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 0, 0, 0, 0, 0, 0]);
        for position_bits in 0..8 {
            for width_bits in [0, 1, 63, 64] {
                let mut reader = BitReader::new(&bytes);
                reader.read_bits(position_bits)?;
                let mask = (1_u128 << width_bits) - 1;
                assert_eq!(
                    u128::from(reader.read_bits(width_bits)?),
                    (expected >> position_bits) & mask,
                    "{width_bits} bits at bit {position_bits}"
                );
                assert_eq!(reader.position_bits(), position_bits + width_bits);
            }
        }
        Ok(())
    }

    #[test]
    fn bits_past_the_width_of_a_varint_are_dropped() {
        let mut reader = BitReader::new(&[0xff, 0xff, 0xff, 0xff, 0x7f]);
        assert_eq!(reader.read_uvarint32(), Ok(u32::MAX));
        let mut reader =
            BitReader::new(&[0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x7f]);
        assert_eq!(reader.read_uvarint64(), Ok(u64::MAX));
    }

    #[test]
    fn varint_bytes_cross_every_alignment_and_stop_at_the_first_missing_byte() {
        for alignment_bits in 0_usize..8 {
            let bytes = (0x0181_u32 << alignment_bits).to_le_bytes();
            let size_bytes = (alignment_bits + 16).div_ceil(8);
            let mut word = BitReader::with_position_bits(&bytes[..size_bytes], alignment_bits);
            let mut wide = word.clone();
            assert_eq!(word.read_uvarint32(), Ok(129));
            assert_eq!(wide.read_uvarint64(), Ok(129));
            assert_eq!(word.position_bits(), alignment_bits + 16);
            assert_eq!(wide.position_bits(), alignment_bits + 16);

            let truncated = &bytes[..size_bytes - 1];
            let mut word = BitReader::with_position_bits(truncated, alignment_bits);
            let mut wide = word.clone();
            let expected = BitError::ReadPastEnd {
                position_bits: alignment_bits + 8,
                requested_bits: 8,
                buffer_size_bits: truncated.len() * BITS_PER_BYTE,
            };
            assert_eq!(word.read_uvarint32(), Err(expected));
            assert_eq!(wide.read_uvarint64(), Err(expected));
            assert_eq!(word.position_bits(), alignment_bits + 8);
            assert_eq!(wide.position_bits(), alignment_bits + 8);
        }
    }

    #[test]
    fn an_overlong_varint_is_an_error() {
        let mut reader = BitReader::new(&[0x80, 0x80, 0x80, 0x80, 0x80, 0x01]);
        assert_eq!(
            reader.read_uvarint32(),
            Err(BitError::InvalidVarint { position_bits: 0 })
        );
    }

    #[test]
    fn aligned_bytes_are_borrowed_and_unaligned_bytes_are_copied() -> TestResult {
        let bytes = [0xab, 0xcd, 0xef];
        let mut buffer = Vec::new();
        let mut aligned = BitReader::new(&bytes);
        let borrowed = aligned.read_bytes(2, &mut buffer)?;
        assert_eq!(borrowed, &[0xab, 0xcd]);
        assert!(std::ptr::eq(borrowed.as_ptr(), bytes.as_ptr()));

        let mut unaligned = BitReader::new(&bytes);
        unaligned.read_bits(4)?;
        assert_eq!(unaligned.read_bytes(2, &mut buffer)?, &[0xda, 0xfc]);

        let mut owned = vec![9; 5];
        BitReader::new(&bytes).read_bytes_into(2, &mut owned)?;
        assert_eq!(owned, [0xab, 0xcd]);
        let mut shifted = BitReader::new(&bytes);
        shifted.read_bits(4)?;
        shifted.read_bytes_into(2, &mut owned)?;
        assert_eq!(owned, [0xda, 0xfc]);
        Ok(())
    }
}
