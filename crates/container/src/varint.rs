use std::io::Read;

pub(crate) const MAX_VARINT32_BYTES: u32 = 5;
const CONTINUATION_BIT: u8 = 0x80;
const PAYLOAD_BITS: u8 = 0x7f;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum VarintOutcome {
    Value { value: u32, size_bytes: u64 },
    EndBeforeStart,
    EndInside,
    TooLong,
}

pub(crate) fn read_uvarint32<R: Read>(reader: &mut R) -> std::io::Result<VarintOutcome> {
    let mut value: u32 = 0;
    for varint_byte_number in 0..MAX_VARINT32_BYTES {
        let Some(byte) = read_byte(reader)? else {
            return Ok(if varint_byte_number == 0 {
                VarintOutcome::EndBeforeStart
            } else {
                VarintOutcome::EndInside
            });
        };
        value |= u32::from(byte & PAYLOAD_BITS) << (7 * varint_byte_number);
        if byte & CONTINUATION_BIT == 0 {
            return Ok(VarintOutcome::Value {
                value,
                size_bytes: u64::from(varint_byte_number + 1),
            });
        }
    }
    Ok(VarintOutcome::TooLong)
}

fn read_byte<R: Read>(reader: &mut R) -> std::io::Result<Option<u8>> {
    let mut byte = [0_u8; 1];
    match reader.read_exact(&mut byte) {
        Ok(()) => Ok(Some(byte[0])),
        Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => Ok(None),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use soular_test_support::TestResult;

    use super::*;

    struct InterruptedFirst<'bytes> {
        bytes: &'bytes [u8],
        was_interrupted: bool,
    }

    impl Read for InterruptedFirst<'_> {
        fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
            if !self.was_interrupted {
                self.was_interrupted = true;
                return Err(std::io::ErrorKind::Interrupted.into());
            }
            self.bytes.read(buffer)
        }
    }

    fn read_uvarint32_from(bytes: &[u8]) -> std::io::Result<VarintOutcome> {
        read_uvarint32(&mut &bytes[..])
    }

    #[test]
    fn an_interrupted_read_is_retried() -> TestResult {
        let mut reader = InterruptedFirst {
            bytes: &[0xac, 0x02],
            was_interrupted: false,
        };
        assert!(matches!(
            read_uvarint32(&mut reader)?,
            VarintOutcome::Value { value: 300, .. }
        ));
        Ok(())
    }

    #[test]
    fn single_and_multi_byte_varints_are_read() -> TestResult {
        assert!(matches!(
            read_uvarint32_from(&[0x07])?,
            VarintOutcome::Value {
                value: 7,
                size_bytes: 1
            }
        ));
        assert!(matches!(
            read_uvarint32_from(&[0xac, 0x02])?,
            VarintOutcome::Value {
                value: 300,
                size_bytes: 2
            }
        ));
        assert!(matches!(
            read_uvarint32_from(&[0xff, 0xff, 0xff, 0xff, 0x0f])?,
            VarintOutcome::Value {
                value: u32::MAX,
                size_bytes: 5
            }
        ));
        Ok(())
    }

    #[test]
    fn the_end_of_input_is_reported_before_and_inside_a_varint() -> TestResult {
        assert!(matches!(
            read_uvarint32_from(&[])?,
            VarintOutcome::EndBeforeStart
        ));
        assert!(matches!(
            read_uvarint32_from(&[0x80])?,
            VarintOutcome::EndInside
        ));
        Ok(())
    }

    #[test]
    fn bits_past_32_are_dropped() -> TestResult {
        assert!(matches!(
            read_uvarint32_from(&[0xff, 0xff, 0xff, 0xff, 0x7f])?,
            VarintOutcome::Value {
                value: u32::MAX,
                size_bytes: 5
            }
        ));
        Ok(())
    }

    #[test]
    fn an_overlong_varint_is_an_error() -> TestResult {
        assert!(matches!(
            read_uvarint32_from(&[0x80, 0x80, 0x80, 0x80, 0x80, 0x01])?,
            VarintOutcome::TooLong
        ));
        Ok(())
    }
}
