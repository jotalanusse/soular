#[cfg(test)]
mod tests;

use soular_bitstream::{BitError, BitReader};

use crate::data::{IntegerSign, type_encodings};
use crate::error::DecoderProblem;
use crate::field_type::FieldType;
use crate::quantized_float::{NO_SCALE_WIDTH_BITS, QuantizedFloat};
use crate::schema::QuantizedFloatAlias;
use crate::value::{MAX_FLOATS, ValueKind};

const MAX_STRING_SIZE_BYTES: usize = 4096;
const MINUS_ONE_SERIALIZER: &str = "minusone";

const DEFAULT_COORDINATE_INTEGER_BITS: usize = 14;
const DEFAULT_COORDINATE_FRACTIONAL_BITS: usize = 5;
const DEFAULT_NORMAL_FRACTIONAL_BITS: usize = 11;
const DEFAULT_ANGLE_BITS: usize = 20;

const ENCODERS: [(&str, Encoder<'static>); 7] = [
    ("coord", Encoder::Coordinate),
    ("normal", Encoder::Normal),
    ("fixed8", Encoder::Fixed8),
    ("fixed64", Encoder::Fixed64),
    ("qangle", Encoder::QAngle),
    ("qangle_pitch_yaw", Encoder::QAnglePitchYaw),
    ("qangle_precise", Encoder::QAnglePrecise),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CoordinateSettings {
    pub(crate) coordinate_integer_bits: usize,
    pub(crate) coordinate_fractional_bits: usize,
    pub(crate) normal_fractional_bits: usize,
    pub(crate) angle_bits: usize,
}

impl Default for CoordinateSettings {
    fn default() -> Self {
        Self {
            coordinate_integer_bits: DEFAULT_COORDINATE_INTEGER_BITS,
            coordinate_fractional_bits: DEFAULT_COORDINATE_FRACTIONAL_BITS,
            normal_fractional_bits: DEFAULT_NORMAL_FRACTIONAL_BITS,
            angle_bits: DEFAULT_ANGLE_BITS,
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct WireParameters<'field> {
    pub(crate) field_name: &'field str,
    pub(crate) encoder: Option<Encoder<'field>>,
    pub(crate) encoding: FieldEncoding,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Encoder<'field> {
    Coordinate,
    Normal,
    Fixed8,
    Fixed64,
    QAngle,
    QAnglePitchYaw,
    QAnglePrecise,
    Named(&'field str),
}

impl<'field> Encoder<'field> {
    pub(crate) fn from_name(name: &'field str) -> Self {
        ENCODERS
            .iter()
            .find(|(encoder_name, _)| *encoder_name == name)
            .map_or(Self::Named(name), |(_, encoder)| *encoder)
    }

    fn name(self) -> &'field str {
        match self {
            Self::Coordinate => "coord",
            Self::Normal => "normal",
            Self::Fixed8 => "fixed8",
            Self::Fixed64 => "fixed64",
            Self::QAngle => "qangle",
            Self::QAnglePitchYaw => "qangle_pitch_yaw",
            Self::QAnglePrecise => "qangle_precise",
            Self::Named(name) => name,
        }
    }

    fn unknown(self) -> DecoderProblem {
        DecoderProblem::UnknownEncoder {
            encoder_name: self.name().to_owned(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct FieldEncoding {
    pub(crate) value_serializer: Option<String>,
    pub(crate) width_bits: Option<i32>,
    pub(crate) low: Option<f32>,
    pub(crate) high: Option<f32>,
    pub(crate) encode_flags: Option<i32>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum FloatDecoder {
    NoScale,
    Coordinate {
        integer_bits: usize,
        fractional_bits: usize,
    },
    Normal {
        fractional_bits: usize,
    },
    Quantized(QuantizedFloat),
}

impl FloatDecoder {
    fn read(&self, reader: &mut BitReader<'_>) -> Result<f32, BitError> {
        match self {
            Self::NoScale => reader.read_float32(),
            Self::Coordinate {
                integer_bits,
                fractional_bits,
            } => reader.read_bit_coordinate(*integer_bits, *fractional_bits),
            Self::Normal { fractional_bits } => reader.read_bit_normal(*fractional_bits),
            Self::Quantized(quantized) => quantized.read(reader),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum AngleDecoder {
    PitchYaw {
        width_bits: usize,
    },
    PitchYawNoScale,
    Precise {
        width_bits: usize,
    },
    PresentCoordinates {
        integer_bits: usize,
        fractional_bits: usize,
    },
    ThreeAngles {
        width_bits: usize,
    },
    ThreeFloats,
}

impl AngleDecoder {
    fn read(self, reader: &mut BitReader<'_>) -> Result<[f32; 3], BitError> {
        match self {
            Self::PitchYaw { width_bits } => Ok([
                read_fixed_angle(width_bits, reader)?,
                read_fixed_angle(width_bits, reader)?,
                0.0,
            ]),
            Self::PitchYawNoScale => Ok([reader.read_float32()?, reader.read_float32()?, 0.0]),
            Self::Precise { width_bits } => read_present_components(reader, |reader| {
                Ok(reader.read_bit_angle(width_bits)? - 180.0)
            }),
            Self::PresentCoordinates {
                integer_bits,
                fractional_bits,
            } => read_present_components(reader, |reader| {
                reader.read_bit_coordinate(integer_bits, fractional_bits)
            }),
            Self::ThreeAngles { width_bits } => Ok([
                read_fixed_angle(width_bits, reader)?,
                read_fixed_angle(width_bits, reader)?,
                read_fixed_angle(width_bits, reader)?,
            ]),
            Self::ThreeFloats => Ok([
                reader.read_float32()?,
                reader.read_float32()?,
                reader.read_float32()?,
            ]),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Decoder {
    Bool,
    Signed,
    Unsigned,
    MinusOne,
    Fixed8 {
        sign: IntegerSign,
    },
    Fixed64,
    Float(FloatDecoder),
    Floats {
        float_count: usize,
        element: FloatDecoder,
    },
    VectorNormal {
        fractional_bits: usize,
    },
    Angle(AngleDecoder),
    String,
    BinaryBlock,
}

impl Decoder {
    pub(crate) fn word_count(self) -> usize {
        match self {
            Self::Floats { float_count, .. } => float_count,
            Self::VectorNormal { .. } | Self::Angle(_) => 3,
            Self::String | Self::BinaryBlock => 0,
            Self::Bool
            | Self::Signed
            | Self::Unsigned
            | Self::MinusOne
            | Self::Fixed8 { .. }
            | Self::Fixed64
            | Self::Float(_) => 1,
        }
    }

    pub(crate) fn is_stored_as_blob(self) -> bool {
        matches!(self, Self::String | Self::BinaryBlock)
    }

    pub(crate) fn value_kind(self) -> ValueKind {
        match self {
            Self::Bool => ValueKind::Bool,
            Self::Signed
            | Self::MinusOne
            | Self::Fixed8 {
                sign: IntegerSign::Signed,
            } => ValueKind::Signed,
            Self::Unsigned | Self::Fixed8 { .. } | Self::Fixed64 => ValueKind::Unsigned,
            Self::Float(_) => ValueKind::Float,
            Self::Floats { float_count, .. } => ValueKind::Floats { float_count },
            Self::VectorNormal { .. } | Self::Angle(_) => ValueKind::Floats { float_count: 3 },
            Self::String => ValueKind::String,
            Self::BinaryBlock => ValueKind::Bytes,
        }
    }

    pub(crate) fn read(
        &self,
        reader: &mut BitReader<'_>,
        words: &mut [u64],
        blob: &mut Vec<u8>,
    ) -> Result<(), BitError> {
        match self {
            Self::Bool => words[0] = u64::from(reader.read_bit()?),
            Self::Signed => words[0] = reader.read_signed_varint64()?.cast_unsigned(),
            Self::Unsigned => words[0] = reader.read_uvarint64()?,
            Self::MinusOne => {
                words[0] = reader
                    .read_uvarint64()?
                    .cast_signed()
                    .wrapping_sub(1)
                    .cast_unsigned();
            }
            Self::Fixed8 { sign } => {
                let byte = reader.read_bits(8)?;
                words[0] = match *sign {
                    IntegerSign::Signed => {
                        i64::from(byte.to_le_bytes()[0].cast_signed()).cast_unsigned()
                    }
                    IntegerSign::Unsigned => byte,
                };
            }
            Self::Fixed64 => words[0] = reader.read_bits(64)?,
            Self::Float(decoder) => words[0] = float_word(decoder.read(reader)?),
            Self::Floats {
                float_count,
                element,
            } => {
                for word in &mut words[..*float_count] {
                    *word = float_word(element.read(reader)?);
                }
            }
            Self::VectorNormal { fractional_bits } => {
                store_floats(words, reader.read_bit_vector_normal(*fractional_bits)?);
            }
            Self::Angle(decoder) => store_floats(words, decoder.read(reader)?),
            Self::String => {
                reader.read_string(MAX_STRING_SIZE_BYTES, blob)?;
            }
            Self::BinaryBlock => {
                let size_bytes = reader.read_uvarint32()? as usize;
                reader.read_bytes_into(size_bytes, blob)?;
            }
        }
        Ok(())
    }
}

pub(crate) fn select_decoder(
    field_type: &FieldType,
    parameters: &WireParameters<'_>,
    coordinate_settings: CoordinateSettings,
    aliases: &[QuantizedFloatAlias],
) -> Result<Decoder, DecoderProblem> {
    let encodings =
        type_encodings().map_err(|invalid_data_file| DecoderProblem::InvalidDataFile {
            file_name: invalid_data_file.file_name,
        })?;
    let parameters = resolve_alias(parameters, aliases);
    if encodings.sends_field_as_unsigned(parameters.field_name) {
        return Ok(Decoder::Unsigned);
    }
    let type_name = field_type.name.as_str();
    if field_type.is_fixed_string() {
        return Ok(Decoder::String);
    }
    match type_name {
        "bool" => without_encoder(&parameters, Decoder::Bool),
        "float32" | "float64" | "CNetworkedQuantizedFloat" | "GameTime_t" => Ok(Decoder::Float(
            float_decoder(&parameters, coordinate_settings)?,
        )),
        "Vector" | "VectorWS" if parameters.encoder == Some(Encoder::Normal) => {
            Ok(Decoder::VectorNormal {
                fractional_bits: coordinate_settings.normal_fractional_bits,
            })
        }
        "Vector" | "VectorWS" => floats_decoder(3, &parameters, coordinate_settings),
        "Vector2D" => floats_decoder(2, &parameters, coordinate_settings),
        "Vector4D" | "Quaternion" => floats_decoder(4, &parameters, coordinate_settings),
        "CTransform" => floats_decoder(6, &parameters, coordinate_settings),
        "QAngle" => Ok(Decoder::Angle(angle_decoder(
            &parameters,
            coordinate_settings,
        )?)),
        "CUtlString" | "CUtlSymbolLarge" | "CGlobalSymbol" => {
            without_encoder(&parameters, Decoder::String)
        }
        "CUtlBinaryBlock" => without_encoder(&parameters, Decoder::BinaryBlock),
        "CHandle" => integer_decoder(IntegerSign::Unsigned, &parameters),
        _ => match encodings.integer_sign(type_name) {
            Some(sign) => integer_decoder(sign, &parameters),
            None => Err(DecoderProblem::UnknownType {
                type_name: type_name.to_string(),
            }),
        },
    }
}

fn resolve_alias<'field>(
    parameters: &WireParameters<'field>,
    aliases: &[QuantizedFloatAlias],
) -> WireParameters<'field> {
    let Some(alias) = parameters
        .encoder
        .and_then(|encoder| aliases.iter().find(|alias| alias.name == encoder.name()))
    else {
        return parameters.clone();
    };
    WireParameters {
        field_name: parameters.field_name,
        encoder: None,
        encoding: FieldEncoding {
            value_serializer: parameters.encoding.value_serializer.clone(),
            width_bits: parameters.encoding.width_bits.or(alias.width_bits),
            encode_flags: parameters.encoding.encode_flags.or(alias.encode_flags),
            low: parameters.encoding.low.or(alias.low),
            high: parameters.encoding.high.or(alias.high),
        },
    }
}

fn without_encoder(
    parameters: &WireParameters<'_>,
    decoder: Decoder,
) -> Result<Decoder, DecoderProblem> {
    match parameters.encoder {
        None => Ok(decoder),
        Some(encoder) => Err(encoder.unknown()),
    }
}

fn integer_decoder(
    sign: IntegerSign,
    parameters: &WireParameters<'_>,
) -> Result<Decoder, DecoderProblem> {
    match parameters.encoder {
        Some(Encoder::Fixed8) => Ok(Decoder::Fixed8 { sign }),
        Some(Encoder::Fixed64) => Ok(Decoder::Fixed64),
        Some(encoder) => Err(encoder.unknown()),
        None if parameters.encoding.value_serializer.as_deref() == Some(MINUS_ONE_SERIALIZER) => {
            Ok(Decoder::MinusOne)
        }
        None => Ok(match sign {
            IntegerSign::Signed => Decoder::Signed,
            IntegerSign::Unsigned => Decoder::Unsigned,
        }),
    }
}

fn floats_decoder(
    float_count: usize,
    parameters: &WireParameters<'_>,
    coordinate_settings: CoordinateSettings,
) -> Result<Decoder, DecoderProblem> {
    if float_count > MAX_FLOATS {
        return Err(DecoderProblem::UnsupportedFloatCount { float_count });
    }
    Ok(Decoder::Floats {
        float_count,
        element: float_decoder(parameters, coordinate_settings)?,
    })
}

fn float_decoder(
    parameters: &WireParameters<'_>,
    coordinate_settings: CoordinateSettings,
) -> Result<FloatDecoder, DecoderProblem> {
    match parameters.encoder {
        Some(Encoder::Coordinate) => return Ok(coordinate_decoder(coordinate_settings)),
        Some(Encoder::Normal) => {
            return Ok(FloatDecoder::Normal {
                fractional_bits: coordinate_settings.normal_fractional_bits,
            });
        }
        Some(encoder) => return Err(encoder.unknown()),
        None => {}
    }
    let width_bits = declared_width_bits(&parameters.encoding);
    if width_bits == 0 || width_bits >= NO_SCALE_WIDTH_BITS {
        return Ok(FloatDecoder::NoScale);
    }
    QuantizedFloat::new(
        width_bits,
        parameters.encoding.encode_flags.unwrap_or_default(),
        parameters.encoding.low.unwrap_or(0.0),
        parameters.encoding.high.unwrap_or(1.0),
    )
    .map(FloatDecoder::Quantized)
    .map_err(|source| DecoderProblem::QuantizedFloat { source })
}

fn coordinate_decoder(coordinate_settings: CoordinateSettings) -> FloatDecoder {
    FloatDecoder::Coordinate {
        integer_bits: coordinate_settings.coordinate_integer_bits,
        fractional_bits: coordinate_settings.coordinate_fractional_bits,
    }
}

fn angle_decoder(
    parameters: &WireParameters<'_>,
    coordinate_settings: CoordinateSettings,
) -> Result<AngleDecoder, DecoderProblem> {
    let width_bits = declared_width_bits(&parameters.encoding);
    let is_no_scale = width_bits >= NO_SCALE_WIDTH_BITS;
    match parameters.encoder {
        Some(Encoder::QAnglePitchYaw) if width_bits == 0 || is_no_scale => {
            Ok(AngleDecoder::PitchYawNoScale)
        }
        Some(Encoder::QAnglePitchYaw) => Ok(AngleDecoder::PitchYaw { width_bits }),
        Some(Encoder::QAnglePrecise) if width_bits == 0 => Ok(AngleDecoder::Precise {
            width_bits: coordinate_settings.angle_bits,
        }),
        Some(Encoder::QAngle) | None if width_bits == 0 => Ok(AngleDecoder::PresentCoordinates {
            integer_bits: coordinate_settings.coordinate_integer_bits,
            fractional_bits: coordinate_settings.coordinate_fractional_bits,
        }),
        Some(Encoder::QAngle) | None if is_no_scale => Ok(AngleDecoder::ThreeFloats),
        Some(Encoder::QAngle | Encoder::QAnglePrecise) | None => {
            Ok(AngleDecoder::ThreeAngles { width_bits })
        }
        Some(encoder) => Err(encoder.unknown()),
    }
}

fn declared_width_bits(encoding: &FieldEncoding) -> usize {
    encoding
        .width_bits
        .and_then(|width_bits| usize::try_from(width_bits).ok())
        .unwrap_or(0)
}

fn read_fixed_angle(width_bits: usize, reader: &mut BitReader<'_>) -> Result<f32, BitError> {
    if width_bits != 32 {
        return reader.read_bit_angle(width_bits);
    }
    let code = reader.read_bits_u32(32)?.cast_signed();
    #[expect(
        clippy::cast_possible_truncation,
        reason = "the native angle helper narrows the double product to float32"
    )]
    let angle = (f64::from(code) * 360.0) as f32;
    Ok(angle)
}

fn read_present_components(
    reader: &mut BitReader<'_>,
    mut read_component: impl FnMut(&mut BitReader<'_>) -> Result<f32, BitError>,
) -> Result<[f32; 3], BitError> {
    let is_component_present = [reader.read_bit()?, reader.read_bit()?, reader.read_bit()?];
    let mut components = [0.0; 3];
    for (component, is_present) in components.iter_mut().zip(is_component_present) {
        if is_present {
            *component = read_component(reader)?;
        }
    }
    Ok(components)
}

fn float_word(value: f32) -> u64 {
    u64::from(value.to_bits())
}

fn store_floats(words: &mut [u64], values: [f32; 3]) {
    for (word, value) in words.iter_mut().zip(values) {
        *word = float_word(value);
    }
}
