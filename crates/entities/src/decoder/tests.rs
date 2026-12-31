use soular_bitstream::BITS_PER_BYTE;
use soular_test_support::{BitWriter, TestResult};

use super::*;
use crate::error::SchemaError;

struct AngleLiteral {
    name: &'static str,
    encoder: Option<&'static str>,
    width_bits: i32,
    bytes: &'static [u8],
    words: [u64; 3],
    consumed_bits: usize,
}

fn parameters(encoder: Option<&'static str>, width_bits: Option<i32>) -> WireParameters<'static> {
    WireParameters {
        field_name: "m_value",
        encoder: encoder.map(Encoder::from_name),
        encoding: FieldEncoding {
            width_bits,
            ..FieldEncoding::default()
        },
    }
}

fn select(
    type_name: &str,
    parameters: &WireParameters<'_>,
) -> Result<Result<Decoder, DecoderProblem>, SchemaError> {
    Ok(select_decoder(
        &FieldType::parse(type_name)?,
        parameters,
        CoordinateSettings::default(),
        &[],
    ))
}

fn read_words(decoder: Decoder, writer: &BitWriter) -> Result<([u64; 3], Vec<u8>), BitError> {
    let mut words = [0_u64; 3];
    let mut blob = Vec::new();
    decoder.read(
        &mut BitReader::new(writer.as_bytes()),
        &mut words,
        &mut blob,
    )?;
    Ok((words, blob))
}

fn floats_from_words(words: [u64; 3]) -> [f32; 3] {
    words.map(|word| f32::from_bits(u32::try_from(word).unwrap_or(u32::MAX)))
}

fn assert_angle_literal(literal: &AngleLiteral) -> TestResult {
    let decoder = select(
        "QAngle",
        &parameters(literal.encoder, Some(literal.width_bits)),
    )??;
    let mut reader = BitReader::new(literal.bytes);
    let mut words = [0; 3];
    decoder.read(&mut reader, &mut words, &mut Vec::new())?;
    assert_eq!(words, literal.words, "{}", literal.name);
    assert_eq!(
        reader.position_bits(),
        literal.consumed_bits,
        "{}",
        literal.name
    );
    for size_bytes in 0..literal.bytes.len() {
        let mut truncated = BitReader::new(&literal.bytes[..size_bytes]);
        assert!(
            matches!(
                decoder.read(&mut truncated, &mut [0; 3], &mut Vec::new()),
                Err(BitError::ReadPastEnd { .. })
            ),
            "{}: truncated to {size_bytes} bytes",
            literal.name
        );
        assert!(truncated.position_bits() <= size_bytes * BITS_PER_BYTE);
    }
    Ok(())
}

#[test]
fn precise_angle_literals_match_native_presence_offset_and_rounding() -> TestResult {
    for literal in [
        AngleLiteral {
            name: "zero, half turn and maximum code",
            encoder: Some("qangle_precise"),
            width_bits: 0,
            bytes: &[0x07, 0, 0, 0, 0, 0xfc, 0xff, 0x7f],
            words: [0xc334_0000, 0, 0x4333_ffea],
            consumed_bits: 63,
        },
        AngleLiteral {
            name: "float32 rounding before subtraction",
            encoder: Some("qangle_precise"),
            width_bits: 0,
            bytes: &[0x09, 0, 0x40],
            words: [0x39b0_0000, 0, 0],
            consumed_bits: 23,
        },
        AngleLiteral {
            name: "missing components with nonzero residual bits",
            encoder: Some("qangle_precise"),
            width_bits: 0,
            bytes: &[0xf8],
            words: [0, 0, 0],
            consumed_bits: 3,
        },
    ] {
        assert_angle_literal(&literal)?;
    }
    Ok(())
}

#[test]
fn nonzero_precise_widths_use_native_fixed_angle_literals() -> TestResult {
    for literal in [
        AngleLiteral {
            name: "eleven-bit precise angles omit presence flags",
            encoder: Some("qangle_precise"),
            width_bits: 11,
            bytes: &[0, 0, 0x10, 0, 1],
            words: [0, 0x42b4_0000, 0x4334_0000],
            consumed_bits: 33,
        },
        AngleLiteral {
            name: "32-bit native signed angle codes",
            encoder: Some("qangle_precise"),
            width_bits: 32,
            bytes: &[1, 0, 0, 0, 0, 0, 0, 0x80, 0xff, 0xff, 0xff, 0xff],
            words: [0x43b4_0000, 0xd334_0000, 0xc3b4_0000],
            consumed_bits: 96,
        },
    ] {
        assert_angle_literal(&literal)?;
    }
    Ok(())
}

#[test]
fn raw_angle_literals_preserve_nan_payloads_and_signed_zero() -> TestResult {
    for width_bits in [0, 32] {
        assert_angle_literal(&AngleLiteral {
            name: "pitch/yaw zero and 32 widths are raw float32",
            encoder: Some("qangle_pitch_yaw"),
            width_bits,
            bytes: &[0, 0, 0, 0x80, 0x45, 0x23, 0xc1, 0x7f],
            words: [0x8000_0000, 0x7fc1_2345, 0],
            consumed_bits: 64,
        })?;
    }
    assert_angle_literal(&AngleLiteral {
        name: "ordinary width 32 is raw float32",
        encoder: Some("qangle"),
        width_bits: 32,
        bytes: &[0, 0, 0, 0x80, 0x45, 0x23, 0xc1, 0x7f, 0, 0, 0x80, 0x40],
        words: [0x8000_0000, 0x7fc1_2345, 0x4080_0000],
        consumed_bits: 96,
    })
}

#[test]
fn ordinary_angle_literals_retain_native_encodings() -> TestResult {
    for literal in [
        AngleLiteral {
            name: "eleven-bit ordinary angles",
            encoder: Some("qangle"),
            width_bits: 11,
            bytes: &[0, 0, 0xd0, 0xff, 1],
            words: [0, 0x42b4_0000, 0x43b3_e980],
            consumed_bits: 33,
        },
        AngleLiteral {
            name: "thirteen-bit ordinary angles",
            encoder: Some("qangle"),
            width_bits: 13,
            bytes: &[0, 0, 0, 0xfd, 0x7f],
            words: [0, 0x42b4_0000, 0x43b3_fa60],
            consumed_bits: 39,
        },
        AngleLiteral {
            name: "implicit ordinary angles use coordinate presence",
            encoder: None,
            width_bits: 0,
            bytes: &[0x4d, 0x02, 0xe0, 0],
            words: [0x4120_0000, 0, 0xbd00_0000],
            consumed_bits: 28,
        },
    ] {
        assert_angle_literal(&literal)?;
    }
    Ok(())
}

#[test]
fn fixed_angle_widths_outside_the_native_range_read_nothing() {
    for width_bits in [0, 33, usize::MAX] {
        let mut reader = BitReader::new(&[0xff; 16]);
        assert!(matches!(
            read_fixed_angle(width_bits, &mut reader),
            Err(BitError::WidthOutOfRange { .. })
        ));
        assert_eq!(reader.position_bits(), 0);
    }
}

#[test]
fn the_encoder_wins_over_the_type() -> Result<(), SchemaError> {
    assert_eq!(
        select("MoveType_t", &parameters(Some("fixed8"), None))?,
        Ok(Decoder::Fixed8 {
            sign: IntegerSign::Unsigned
        })
    );
    assert_eq!(
        select("AnimationAlgorithm_t", &parameters(Some("fixed8"), None))?,
        Ok(Decoder::Fixed8 {
            sign: IntegerSign::Signed
        })
    );
    assert_eq!(
        select("uint64", &parameters(Some("fixed64"), None))?,
        Ok(Decoder::Fixed64)
    );
    Ok(())
}

#[test]
fn a_missing_zero_or_negative_width_is_not_quantized() -> Result<(), SchemaError> {
    let settings = CoordinateSettings::default();
    for width_bits in [None, Some(0), Some(-3)] {
        assert_eq!(
            select("float32", &parameters(None, width_bits))?,
            Ok(Decoder::Float(FloatDecoder::NoScale)),
            "{width_bits:?}"
        );
        assert_eq!(
            select("QAngle", &parameters(None, width_bits))?,
            Ok(Decoder::Angle(AngleDecoder::PresentCoordinates {
                integer_bits: settings.coordinate_integer_bits,
                fractional_bits: settings.coordinate_fractional_bits,
            })),
            "{width_bits:?}"
        );
        assert_eq!(
            select("QAngle", &parameters(Some("qangle_pitch_yaw"), width_bits))?,
            Ok(Decoder::Angle(AngleDecoder::PitchYawNoScale)),
            "{width_bits:?}"
        );
    }
    Ok(())
}

#[test]
fn floats_pick_no_scale_coordinate_or_quantized() -> Result<(), SchemaError> {
    assert_eq!(
        select("float32", &parameters(None, Some(32)))?,
        Ok(Decoder::Float(FloatDecoder::NoScale))
    );
    assert_eq!(
        select("VectorWS", &parameters(Some("coord"), None))?,
        Ok(Decoder::Floats {
            float_count: 3,
            element: coordinate_decoder(CoordinateSettings::default())
        })
    );
    assert!(matches!(
        select("CNetworkedQuantizedFloat", &parameters(None, Some(15)))?,
        Ok(Decoder::Float(FloatDecoder::Quantized(_)))
    ));
    assert!(matches!(
        select("CTransform", &parameters(None, Some(32)))?,
        Ok(Decoder::Floats { float_count: 6, .. })
    ));
    Ok(())
}

#[test]
fn every_encoder_name_reads_back() {
    for (encoder_name, encoder) in ENCODERS {
        assert_eq!(Encoder::from_name(encoder_name), encoder);
        assert_eq!(encoder.name(), encoder_name);
    }
    assert_eq!(Encoder::from_name("fixed16").name(), "fixed16");
}

#[test]
fn a_float_count_over_what_a_value_holds_is_unsupported() {
    assert_eq!(
        floats_decoder(
            MAX_FLOATS + 1,
            &parameters(None, Some(32)),
            CoordinateSettings::default()
        ),
        Err(DecoderProblem::UnsupportedFloatCount {
            float_count: MAX_FLOATS + 1
        })
    );
}

#[test]
fn angles_follow_the_encoder_and_width() -> Result<(), SchemaError> {
    assert_eq!(
        select("QAngle", &parameters(Some("qangle"), Some(11)))?,
        Ok(Decoder::Angle(AngleDecoder::ThreeAngles { width_bits: 11 }))
    );
    assert_eq!(
        select("QAngle", &parameters(Some("qangle_precise"), None))?,
        Ok(Decoder::Angle(AngleDecoder::Precise { width_bits: 20 }))
    );
    assert!(matches!(
        select("QAngle", &parameters(None, None))?,
        Ok(Decoder::Angle(AngleDecoder::PresentCoordinates { .. }))
    ));
    Ok(())
}

#[test]
fn simulation_time_and_minus_one_follow_valves_overrides() -> Result<(), SchemaError> {
    let mut simulation_time = parameters(None, Some(32));
    simulation_time.field_name = "m_flSimulationTime";
    assert_eq!(select("float32", &simulation_time)?, Ok(Decoder::Unsigned));
    let mut minus_one_field = parameters(None, None);
    minus_one_field.encoding.value_serializer = Some(MINUS_ONE_SERIALIZER.to_owned());
    assert_eq!(select("int32", &minus_one_field)?, Ok(Decoder::MinusOne));
    Ok(())
}

#[test]
fn an_alias_fills_in_quantized_float_parameters() -> TestResult {
    let alias = QuantizedFloatAlias {
        name: "origin_cell_offset".to_string(),
        width_bits: Some(15),
        low: Some(0.0),
        high: Some(1024.0),
        encode_flags: Some(1),
    };
    let decoder = select_decoder(
        &FieldType::parse("float32")?,
        &parameters(Some("origin_cell_offset"), None),
        CoordinateSettings::default(),
        &[alias],
    )?;
    for (bytes, expected) in [([0, 0], 0.0_f32), ([0xff, 0x7f], 1024.0 - 1.0 / 32.0)] {
        let mut reader = BitReader::new(&bytes);
        let mut words = [0; 3];
        decoder.read(&mut reader, &mut words, &mut Vec::new())?;
        assert_eq!(words[0], u64::from(expected.to_bits()));
        assert_eq!(reader.position_bits(), 15, "the alias supplies the width");
    }
    Ok(())
}

#[test]
fn unknown_types_and_encoders_are_errors() -> Result<(), SchemaError> {
    assert_eq!(
        select("CBrandNewType", &parameters(None, None))?,
        Err(DecoderProblem::UnknownType {
            type_name: "CBrandNewType".to_string()
        })
    );
    assert_eq!(
        select("uint32", &parameters(Some("fixed16"), None))?,
        Err(DecoderProblem::UnknownEncoder {
            encoder_name: "fixed16".to_string()
        })
    );
    assert_eq!(
        select("float32", &parameters(Some("runetime"), None))?,
        Err(DecoderProblem::UnknownEncoder {
            encoder_name: "runetime".to_string()
        })
    );
    Ok(())
}

#[test]
fn signed_and_minus_one_words_hold_twos_complement() -> Result<(), BitError> {
    let mut words = [0_u64; 3];
    let mut blob = Vec::new();
    Decoder::Signed.read(&mut BitReader::new(&[0x03]), &mut words, &mut blob)?;
    assert_eq!(words[0].cast_signed(), -2);
    Decoder::MinusOne.read(&mut BitReader::new(&[0x00]), &mut words, &mut blob)?;
    assert_eq!(words[0].cast_signed(), -1);
    Decoder::Fixed8 {
        sign: IntegerSign::Signed,
    }
    .read(&mut BitReader::new(&[0xff]), &mut words, &mut blob)?;
    assert_eq!(words[0].cast_signed(), -1);
    Ok(())
}

#[test]
fn scalar_decoders_read_what_a_bit_writer_wrote() -> Result<(), BitError> {
    const COORDINATE: FloatDecoder = FloatDecoder::Coordinate {
        integer_bits: 14,
        fractional_bits: 5,
    };
    let mut writer = BitWriter::new();
    writer.write_bit(true);
    assert_eq!(read_words(Decoder::Bool, &writer)?.0[0], 1);

    let mut writer = BitWriter::new();
    writer.write_uvarint(300);
    assert_eq!(read_words(Decoder::Unsigned, &writer)?.0[0], 300);

    let mut writer = BitWriter::new();
    writer.write_bits(0xfe, 8);
    let unsigned_byte = Decoder::Fixed8 {
        sign: IntegerSign::Unsigned,
    };
    assert_eq!(read_words(unsigned_byte, &writer)?.0[0], 254);

    let mut writer = BitWriter::new();
    writer.write_bits(u64::MAX - 5, 64);
    assert_eq!(read_words(Decoder::Fixed64, &writer)?.0[0], u64::MAX - 5);

    let mut writer = BitWriter::new();
    writer.write_bits(float_word(1.5), 32);
    let no_scale = Decoder::Float(FloatDecoder::NoScale);
    assert_eq!(read_words(no_scale, &writer)?.0[0], float_word(1.5));

    let mut writer = BitWriter::new();
    writer
        .write_bit(true)
        .write_bit(true)
        .write_bit(false)
        .write_bits(2, 14)
        .write_bits(16, 5);
    assert_eq!(
        read_words(Decoder::Float(COORDINATE), &writer)?.0[0],
        float_word(3.5)
    );

    let mut writer = BitWriter::new();
    writer.write_bit(true).write_bits(2047, 11);
    let normal = Decoder::Float(FloatDecoder::Normal {
        fractional_bits: 11,
    });
    assert_eq!(read_words(normal, &writer)?.0[0], float_word(-1.0));

    let mut writer = BitWriter::new();
    writer.write_bytes(b"abc\0");
    assert_eq!(read_words(Decoder::String, &writer)?.1, b"abc");

    let mut writer = BitWriter::new();
    writer.write_bits(1, 4).write_uvarint(3).write_bytes(b"xyz");
    let mut reader = BitReader::new(writer.as_bytes());
    reader.read_bits(4)?;
    let mut blob = Vec::new();
    Decoder::BinaryBlock.read(&mut reader, &mut [], &mut blob)?;
    assert_eq!(blob, b"xyz", "an unaligned block is copied whole");
    Ok(())
}

#[test]
fn vector_and_angle_decoders_read_what_a_bit_writer_wrote() -> Result<(), BitError> {
    let mut writer = BitWriter::new();
    writer
        .write_bits(float_word(1.0), 32)
        .write_bits(float_word(-2.0), 32)
        .write_bits(float_word(0.25), 32);
    let vector = Decoder::Floats {
        float_count: 3,
        element: FloatDecoder::NoScale,
    };
    assert_eq!(
        floats_from_words(read_words(vector, &writer)?.0),
        [1.0, -2.0, 0.25]
    );
    let three_floats = Decoder::Angle(AngleDecoder::ThreeFloats);
    assert_eq!(
        floats_from_words(read_words(three_floats, &writer)?.0),
        [1.0, -2.0, 0.25]
    );
    let pitch_yaw = Decoder::Angle(AngleDecoder::PitchYawNoScale);
    assert_eq!(
        floats_from_words(read_words(pitch_yaw, &writer)?.0),
        [1.0, -2.0, 0.0]
    );

    let mut writer = BitWriter::new();
    writer
        .write_bit(true)
        .write_bit(false)
        .write_bit(false)
        .write_bits(2047, 11)
        .write_bit(false);
    let vector_normal = Decoder::VectorNormal {
        fractional_bits: 11,
    };
    assert_eq!(
        floats_from_words(read_words(vector_normal, &writer)?.0),
        [1.0, 0.0, 0.0]
    );

    let mut writer = BitWriter::new();
    writer
        .write_bits(64, 8)
        .write_bits(128, 8)
        .write_bits(192, 8);
    let angles = Decoder::Angle(AngleDecoder::ThreeAngles { width_bits: 8 });
    assert_eq!(
        floats_from_words(read_words(angles, &writer)?.0),
        [90.0, 180.0, 270.0]
    );
    let pitch_yaw = Decoder::Angle(AngleDecoder::PitchYaw { width_bits: 8 });
    assert_eq!(
        floats_from_words(read_words(pitch_yaw, &writer)?.0),
        [90.0, 180.0, 0.0]
    );

    let mut writer = BitWriter::new();
    writer
        .write_bit(true)
        .write_bit(false)
        .write_bit(true)
        .write_bits(64, 8)
        .write_bits(192, 8);
    let precise = Decoder::Angle(AngleDecoder::Precise { width_bits: 8 });
    assert_eq!(
        floats_from_words(read_words(precise, &writer)?.0),
        [-90.0, 0.0, 90.0]
    );

    let mut writer = BitWriter::new();
    writer
        .write_bit(false)
        .write_bit(true)
        .write_bit(false)
        .write_bit(true)
        .write_bit(true)
        .write_bit(false)
        .write_bits(2, 14)
        .write_bits(16, 5);
    let coordinates = Decoder::Angle(AngleDecoder::PresentCoordinates {
        integer_bits: 14,
        fractional_bits: 5,
    });
    assert_eq!(
        floats_from_words(read_words(coordinates, &writer)?.0),
        [0.0, 3.5, 0.0]
    );
    Ok(())
}
