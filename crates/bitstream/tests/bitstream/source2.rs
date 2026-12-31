use soular_bitstream::{BITS_PER_BYTE, BitError, BitReader};
use soular_test_support::TestResult;

#[test]
fn normal_component_literals_match_native_float_words() -> TestResult {
    for (bytes, expected) in [
        ([0x0a, 0x00], 0x3b20_1402),
        ([0x0b, 0x00], 0xbb20_1402),
        ([0x00, 0x0a], 0x3f20_1402),
        ([0xfe, 0x0f], 0x3f80_0000),
        ([0x01, 0x00], 0x8000_0000),
    ] {
        let mut reader = BitReader::new(&bytes);
        assert_eq!(
            reader.read_bit_normal(11)?.to_bits(),
            expected,
            "{bytes:x?}"
        );
        assert_eq!(reader.position_bits(), 12, "{bytes:x?}");
        let mut truncated = BitReader::new(&bytes[..1]);
        assert!(matches!(
            truncated.read_bit_normal(11),
            Err(BitError::ReadPastEnd {
                position_bits: 1,
                requested_bits: 11,
                ..
            })
        ));
        assert_eq!(truncated.position_bits(), 1);
    }
    Ok(())
}

#[test]
fn normal_vector_literals_preserve_native_rounding_and_signs() -> TestResult {
    for (bytes, expected, consumed_bits) in [
        (&[0x01, 0x28][..], [0x3f20_1402, 0, 0x3f47_c700], 15),
        (&[0x29, 0x00][..], [0x3b20_1402, 0, 0x3f7f_ffce], 15),
        (
            &[0x03, 0x85, 0x09, 0x00][..],
            [0x3da0_1402, 0x3c18_1302, 0x3f7f_34ab],
            27,
        ),
        (&[0x05, 0x00][..], [0x8000_0000, 0, 0x3f80_0000], 15),
        (&[0xf9, 0x7f][..], [0x3f80_0000, 0, 0x8000_0000], 15),
    ] {
        let mut reader = BitReader::new(bytes);
        assert_eq!(
            reader.read_bit_vector_normal(11)?.map(f32::to_bits),
            expected,
            "{bytes:x?}"
        );
        assert_eq!(reader.position_bits(), consumed_bits, "{bytes:x?}");
        for size_bytes in 0..bytes.len() {
            let mut truncated = BitReader::new(&bytes[..size_bytes]);
            assert!(matches!(
                truncated.read_bit_vector_normal(11),
                Err(BitError::ReadPastEnd { .. })
            ));
            assert!(truncated.position_bits() <= size_bytes * BITS_PER_BYTE);
        }
    }
    Ok(())
}

#[test]
fn a_coordinate_with_32_integer_bits_set_reads_two_to_the_32nd() -> TestResult {
    let bytes = [0xff; 5];
    let mut reader = BitReader::new(&bytes);
    assert_eq!(reader.read_bit_coordinate(32, 5)?, -4_294_967_296.0);
    assert_eq!(reader.position_bits(), 40);
    Ok(())
}

#[test]
fn a_u32_read_takes_up_to_32_bits_and_refuses_a_wider_width() -> TestResult {
    let bytes = [0xff; 5];
    let mut reader = BitReader::new(&bytes);
    assert_eq!(reader.read_bits_u32(32)?, u32::MAX);
    assert!(matches!(
        reader.read_bits_u32(33),
        Err(BitError::WidthOutOfRange {
            width_bits: 33,
            min_bits: 0,
            max_bits: 32,
        })
    ));
    assert_eq!(reader.position_bits(), 32);
    Ok(())
}
