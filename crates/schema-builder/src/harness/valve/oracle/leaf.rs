use std::num::NonZeroUsize;

use serde::Deserialize;
use soular_definitions::NativeLeafObservation;

use crate::error::{NativeOracleProblem, SchemaBuilderError};
use crate::image::{LibraryImage, Rva};
use crate::native_oracle::problem;

use super::function;

const BIT_READER_SIZE_BYTES: usize = 0x28;
const COORDINATE_STATE_WORD_COUNT: usize = 12;
const VECTOR_VARIANT_WORD_COUNT: usize = 12;
const VECTOR_COMPONENT_COUNT: u32 = 3;
const FLOAT_VECTOR_TAG: u32 = 3;
const COORDINATE_WIDTHS: [u32; 6] = [14, 5, 11, 3, 11, 20];

const _: () = {
    assert!(size_of::<Reader>() == BIT_READER_SIZE_BYTES);
    assert!(std::mem::offset_of!(Reader, size_bits) == 0x0c);
    assert!(std::mem::offset_of!(Reader, position_bits) == 0x10);
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::harness) struct LeafCodecs {
    quantized_initializer: usize,
    quantized_reader: usize,
    coordinate_initializer: usize,
    normal_reader: usize,
    precise_angle_reader: usize,
    pitch_yaw_reader: usize,
}

impl LeafCodecs {
    pub(in crate::harness) fn validate(
        &self,
        image: &LibraryImage,
    ) -> Result<(), SchemaBuilderError> {
        if [
            self.quantized_initializer,
            self.quantized_reader,
            self.coordinate_initializer,
            self.normal_reader,
            self.precise_angle_reader,
            self.pitch_yaw_reader,
        ]
        .into_iter()
        .all(|address| {
            u32::try_from(address).is_ok_and(|address| image.is_executable(Rva(address)))
        }) {
            return Ok(());
        }
        Err(problem(
            "leaf codec executable extent",
            NativeOracleProblem::MissingOracleProfile,
        ))
    }
}

type QuantizedInit = unsafe extern "C" fn(*mut u64, *const i8, u8, u8, f32, f32) -> u64;
type QuantizedRead = unsafe extern "C" fn(*const u64, *mut Reader) -> f32;
type CoordinateInit = unsafe extern "C" fn(*mut u64, *const u32) -> *mut u64;
type VectorRead = unsafe extern "C" fn(*const u64, *mut Reader, usize, *const u32, *mut u32) -> u64;

#[repr(C)]
struct Reader {
    bytes: *const u8,
    size_bytes: u32,
    size_bits: u32,
    position_bits: u32,
    state: [u8; BIT_READER_SIZE_BYTES - 20],
}

impl Reader {
    fn new(name: &str, bytes: &[u8], size_bits: u32) -> Result<Self, SchemaBuilderError> {
        let size_bytes =
            u32::try_from(bytes.len()).map_err(|_| problem(name, NativeOracleProblem::LeafRead))?;
        if size_bits > size_bytes * 8 {
            return Err(problem(name, NativeOracleProblem::LeafRead));
        }
        Ok(Self {
            bytes: bytes.as_ptr(),
            size_bytes,
            size_bits,
            position_bits: 0,
            state: [0; BIT_READER_SIZE_BYTES - 20],
        })
    }

    fn finish(
        &self,
        name: &str,
        words: Vec<u32>,
    ) -> Result<NativeLeafObservation, SchemaBuilderError> {
        if self.position_bits != self.size_bits || self.state != [0; BIT_READER_SIZE_BYTES - 20] {
            return Err(problem(name, NativeOracleProblem::LeafRead));
        }
        Ok(NativeLeafObservation {
            case_name: name.to_owned(),
            value_words: words,
            consumed_bits: self.position_bits,
        })
    }
}

pub(in crate::harness) fn observe_leaf_codecs(
    profile: &LeafCodecs,
    base: NonZeroUsize,
) -> Result<Vec<NativeLeafObservation>, SchemaBuilderError> {
    let init: QuantizedInit =
        unsafe { function(base.saturating_add(profile.quantized_initializer)) };
    let read: QuantizedRead = unsafe { function(base.saturating_add(profile.quantized_reader)) };
    let mut observed = Vec::new();
    for (name, width, flags, low, high, bytes, size_bits) in [
        ("quantized-interior", 16, 0, 0.0, 1.0, &[1, 1][..], 16),
        (
            "quantized-retry",
            20,
            2,
            0.0,
            f32::from_bits(0x4259_0f79),
            &[1, 0, 0][..],
            20,
        ),
        ("quantized-endpoint", 8, 2, 0.0, 0.0005, &[1][..], 1),
    ] {
        let mut parameters = [0_u64; 4];
        let mut reader = Reader::new(name, bytes, size_bits)?;
        let value = unsafe {
            init(
                parameters.as_mut_ptr(),
                c"soular synthetic fixture".as_ptr(),
                width,
                flags,
                low,
                high,
            );
            read(parameters.as_ptr(), &raw mut reader)
        };
        observed.push(reader.finish(name, vec![value.to_bits()])?);
    }
    let init: CoordinateInit =
        unsafe { function(base.saturating_add(profile.coordinate_initializer)) };
    let mut coordinates = [0_u64; COORDINATE_STATE_WORD_COUNT];
    let coordinate_state = unsafe { init(coordinates.as_mut_ptr(), COORDINATE_WIDTHS.as_ptr()) };
    if !std::ptr::eq(coordinate_state, coordinates.as_ptr()) {
        return Err(problem("coordinate-state", NativeOracleProblem::LeafRead));
    }
    for (name, address, width, bytes, size_bits) in [
        (
            "normal-vector",
            profile.normal_reader,
            0,
            &[1, 0x28][..],
            15,
        ),
        (
            "precise-angle-zero-width",
            profile.precise_angle_reader,
            0,
            &[0x09, 0, 0x40][..],
            23,
        ),
        (
            "precise-angle-fixed",
            profile.precise_angle_reader,
            11,
            &[0, 0, 0x10, 0, 1][..],
            33,
        ),
        (
            "pitch-yaw-raw",
            profile.pitch_yaw_reader,
            0,
            &[0, 0, 0, 0x80, 0x45, 0x23, 0xc1, 0x7f][..],
            64,
        ),
    ] {
        let mut reader = Reader::new(name, bytes, size_bits)?;
        let mut result = [0; VECTOR_VARIANT_WORD_COUNT];
        let read: VectorRead = unsafe { function(base.saturating_add(address)) };
        let status = unsafe {
            read(
                coordinates.as_ptr(),
                &raw mut reader,
                0,
                &raw const width,
                result.as_mut_ptr(),
            )
        };
        if status != 1 || result[10..] != [VECTOR_COMPONENT_COUNT, FLOAT_VECTOR_TAG] {
            return Err(problem(name, NativeOracleProblem::LeafRead));
        }
        observed.push(reader.finish(name, result[..3].to_vec())?);
    }
    Ok(observed)
}
