use soular_test_support::TestResult;

use super::*;

fn assert_read(
    quantized: &QuantizedFloat,
    bytes: &[u8],
    expected_bits: u32,
    expected_size_bits: usize,
) -> Result<(), BitError> {
    let mut reader = BitReader::new(bytes);
    assert_eq!(quantized.read(&mut reader)?.to_bits(), expected_bits);
    assert_eq!(reader.position_bits(), expected_size_bits);
    Ok(())
}

#[test]
fn imported_parameter_shapes_match_native_initializer_witnesses() -> TestResult {
    for (width_bits, flags, low, high, adjusted_low, adjusted_high, effective_flags) in [
        (10, 4, 0xc280_0000, 0x4280_0000, 0xc280_0000, 0x4280_0000, 4),
        (20, 4, 0x0000_0000, 0x4300_0000, 0x0000_0000, 0x42ff_fff0, 0),
        (18, 4, 0xc580_0000, 0x4580_0000, 0xc580_0000, 0x4580_0000, 4),
        (8, 1, 0x0000_0000, 0x4080_0000, 0x0000_0000, 0x407f_0000, 0),
        (8, -8, 0x0000_0000, 0x3f80_0000, 0x0000_0000, 0x3fff_0000, 8),
        (20, 1, 0x0000_0000, 0x4380_0000, 0x0000_0000, 0x437f_fff0, 0),
        (10, 2, 0xc1c8_0000, 0x41c8_0000, 0xc1c7_9c00, 0x41c8_0000, 0),
        (10, 2, 0x0000_0000, 0x42cc_999a, 0x3dcc_999a, 0x42cc_999a, 0),
        (8, 1, 0x0000_0000, 0x4280_0000, 0x0000_0000, 0x427f_0000, 0),
        (8, 1, 0x0000_0000, 0x4380_0000, 0x0000_0000, 0x437f_0000, 0),
        (8, 0, 0x0000_0000, 0x42c8_0000, 0x0000_0000, 0x42c8_0000, 0),
        (15, 1, 0x0000_0000, 0x4480_0000, 0x0000_0000, 0x447f_fe00, 0),
        (8, 5, 0xc080_0000, 0x4140_0000, 0xc080_0000, 0x413f_0000, 0),
        (14, 4, 0xc300_0000, 0x4300_0000, 0xc300_0000, 0x4300_0000, 4),
        (12, 1, 0x0000_0000, 0x4500_0000, 0x0000_0000, 0x44ff_f000, 0),
        (17, 4, 0xc580_0000, 0x4580_0000, 0xc580_0000, 0x4580_0000, 4),
        (19, 4, 0xc680_0000, 0x4680_0000, 0xc680_0000, 0x4680_0000, 4),
        (8, 0, 0x0000_0000, 0x43b4_0000, 0x0000_0000, 0x43b4_0000, 0),
        (7, 1, 0x0000_0000, 0x43b4_0000, 0x0000_0000, 0x43b2_9800, 0),
        (8, 1, 0x0000_0000, 0x3f80_0000, 0x0000_0000, 0x3f7f_0000, 0),
        (10, 0, 0x3dcc_cccd, 0x4120_0000, 0x3dcc_cccd, 0x4120_0000, 0),
        (8, 2, 0x0000_0000, 0x4270_0000, 0x3e70_0000, 0x4270_0000, 0),
        (6, 2, 0x0000_0000, 0x4280_0000, 0x3f80_0000, 0x4280_0000, 0),
    ] {
        let quantized =
            QuantizedFloat::new(width_bits, flags, f32::from_bits(low), f32::from_bits(high))?;
        let state = (
            quantized.width_bits,
            quantized.encode_flags.0,
            quantized.low.to_bits(),
            quantized.high.to_bits(),
        );
        assert_eq!(
            state,
            (width_bits, effective_flags, adjusted_low, adjusted_high),
            "width {width_bits}, flags {flags}, low {low:08x}, high {high:08x}"
        );
    }
    Ok(())
}

#[test]
fn native_interior_literals_keep_double_precision_until_the_final_word() -> TestResult {
    for (width_bits, low, high, bytes, expected) in [
        (15, 0.0, 1023.96875, [1, 2, 0], 0x4180_4000),
        (16, 0.0, 1.0, [1, 1, 0], 0x3b80_8081),
        (8, -4.0, 11.9375, [48, 0, 0], 0xbf80_0000),
        (10, -64.0, 64.0, [16, 0, 0], 0xc277_fdff),
        (14, -128.0, 128.0, [4, 0, 0], 0xc2ff_dfff),
        (18, -4096.0, 4096.0, [0, 4, 0], 0xc57d_ffff),
        (19, -16384.0, 16384.0, [0, 16, 0], 0xc67b_ffff),
        (
            20,
            0.0,
            f32::from_bits(0x42ff_fff0),
            [17, 0, 0],
            0x3b08_0000,
        ),
    ] {
        let quantized = QuantizedFloat::new(width_bits, 0, low, high)?;
        assert_read(&quantized, &bytes, expected, width_bits)?;
    }
    Ok(())
}

#[test]
#[expect(
    clippy::cast_possible_truncation,
    reason = "every expected binary-grid value is exactly representable in f32"
)]
fn binary_grids_match_every_exactly_representable_step() -> TestResult {
    for (width_bits, high, divisor) in [
        (8, 1.0, 256.0),
        (8, 4.0, 64.0),
        (8, 64.0, 4.0),
        (8, 256.0, 1.0),
        (12, 2048.0, 2.0),
        (15, 1024.0, 32.0),
        (20, 256.0, 4096.0),
    ] {
        let quantized = QuantizedFloat::new(width_bits, 1, 0.0, high)?;
        assert_eq!(quantized.encode_flags, EncodeFlags::NONE);
        for step in 0..(1_u32 << width_bits) {
            let expected = (f64::from(step) / divisor) as f32;
            assert_read(
                &quantized,
                &step.to_le_bytes(),
                expected.to_bits(),
                width_bits,
            )?;
        }
    }
    Ok(())
}

#[test]
fn multiplier_retries_preserve_the_wire_grammar() -> TestResult {
    let quantized = QuantizedFloat::new(20, 2, 0.0, f32::from_bits(0x4259_0f79))?;
    assert_eq!(
        range_multiplier(quantized.width_bits, quantized.high - quantized.low)?.to_bits(),
        0x40d2_decd_443e_c5f5,
        "{quantized:?}"
    );
    assert_eq!(quantized.decode_multiplier.to_bits(), 0x3eb0_0001_0000_1000);
    assert_eq!(quantized.encode_flags, EncodeFlags::NONE);
    assert_read(&quantized, &[1, 0, 0, 0], 0x38d9_0f79, 20)?;
    Ok(())
}

#[test]
fn integer_ranges_use_the_ascending_span_and_widen_when_needed() -> TestResult {
    let quantized = QuantizedFloat::new(8, 8, 0.0, 100.0)?;
    assert_eq!(quantized.high.to_bits(), 127.5_f32.to_bits());
    assert_read(&quantized, &[128], 64.0_f32.to_bits(), 8)?;
    assert_read(&quantized, &[255], 127.5_f32.to_bits(), 8)?;
    let widened = QuantizedFloat::new(2, 15, 0.0, 100.0)?;
    assert_eq!(widened.encode_flags, EncodeFlags::ENCODE_INTEGERS_EXACTLY);
    assert_read(&widened, &[64], 64.0_f32.to_bits(), 7)?;
    Ok(())
}

#[test]
fn high_clamping_preserves_a_negative_zero_endpoint() -> TestResult {
    let quantized = QuantizedFloat::new(8, 0, -1.0, -0.0)?;
    assert_read(&quantized, &[255], 0x8000_0000, 8)?;
    let clamped = QuantizedFloat::new(8, 0, -100_000.0, -0.001)?;
    assert_read(&clamped, &[255], (-0.001_f32).to_bits(), 8)?;
    Ok(())
}

#[test]
fn endpoint_and_zero_flags_consume_only_the_selected_bits() -> TestResult {
    let endpoint = QuantizedFloat::new(8, 2, 0.0, 0.0005)?;
    assert_eq!(endpoint.encode_flags, EncodeFlags::ROUND_UP);
    assert_read(&endpoint, &[1], 0.0005_f32.to_bits(), 1)?;
    let zero = QuantizedFloat::new(10, 4, -64.0, 64.0)?;
    assert_eq!(zero.encode_flags, EncodeFlags::ENCODE_ZERO_EXACTLY);
    assert_read(&zero, &[1], 0, 1)?;
    let mut truncated = BitReader::new(&[0]);
    assert!(endpoint.read(&mut truncated).is_err());
    assert_eq!(truncated.position_bits(), 1);
    Ok(())
}

#[test]
fn rounding_can_collapse_a_valid_range_to_a_constant() -> TestResult {
    let quantized = QuantizedFloat::new(1, 1, 1.0, f32::from_bits(0x3f80_0001))?;
    assert_eq!(quantized.encode_flags, EncodeFlags::NONE);
    assert_read(&quantized, &[0], 1.0_f32.to_bits(), 1)?;
    assert_read(&quantized, &[1], 1.0_f32.to_bits(), 1)?;
    Ok(())
}

#[test]
fn unflagged_31_bit_values_retain_the_full_unsigned_code() -> TestResult {
    let quantized = QuantizedFloat::new(31, 0, 0.0, 1.0)?;
    assert_read(&quantized, &[0xff, 0xff, 0xff, 0x7f], 1.0_f32.to_bits(), 31)?;
    assert_read(&quantized, &[0, 0, 0, 0], 0, 31)?;
    Ok(())
}

#[test]
fn unqualified_signed_integer_parameters_are_explicit_errors() {
    for (width_bits, encode_flags, low, high) in [
        (31, 1, -1.0, 0.0),
        (31, 2, 0.0, 1.0),
        (31, -8, 0.0, 1.0),
        (8, 8, 0.0, 3.0e9),
        (8, 8, -3.0e9, 0.0),
        (8, 8, -2.0e9, 2.0e9),
        (8, 8, 0.0, 1_073_741_824.0),
    ] {
        assert_eq!(
            QuantizedFloat::new(width_bits, encode_flags, low, high),
            Err(QuantizedFloatProblem::UnsupportedParameters {
                width_bits,
                encode_flags,
            })
        );
    }
}

#[test]
fn invalid_parameters_fail_before_integer_shifts_or_arithmetic() {
    for width_bits in [0, 32, usize::MAX] {
        assert_eq!(
            QuantizedFloat::new(width_bits, 0, 0.0, 1.0),
            Err(QuantizedFloatProblem::WidthOutOfRange { width_bits })
        );
    }
    for (low, high) in [
        (1.0, 0.0),
        (1.0, 1.0),
        (-0.0, 0.0),
        (f32::NAN, 1.0),
        (0.0, f32::NAN),
        (f32::NEG_INFINITY, 1.0),
        (0.0, f32::INFINITY),
        (-f32::MAX, f32::MAX),
    ] {
        assert_eq!(
            QuantizedFloat::new(8, 0, low, high),
            Err(QuantizedFloatProblem::InvalidRange)
        );
    }
    assert_eq!(
        QuantizedFloat::new(8, 3, -1.0, 1.0),
        Err(QuantizedFloatProblem::InvalidRoundingFlags)
    );
}
