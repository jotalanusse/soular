use std::io::Read;

use crate::{ContainerError, InputPart};

pub const SOURCE_2_MAGIC: [u8; 8] = *b"PBDEMS2\0";
const SOURCE_1_MAGIC: [u8; 8] = *b"HL2DEMO\0";
pub const PREAMBLE_SIZE_BYTES: u64 = PREAMBLE_ARRAY_SIZE_BYTES as u64;

const PREAMBLE_ARRAY_SIZE_BYTES: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Preamble {
    /// The byte offset of the file-info frame from the start of the file; `None` when the preamble holds zero.
    pub file_info_offset_bytes: Option<u64>,
    /// The byte offset of the spawn-groups frame from the start of the file; `None` when the preamble holds zero.
    pub spawn_groups_offset_bytes: Option<u64>,
}

impl Preamble {
    pub(crate) fn read<R: Read>(reader: &mut R) -> Result<Self, ContainerError> {
        let mut bytes = [0_u8; PREAMBLE_ARRAY_SIZE_BYTES];
        reader.read_exact(&mut bytes).map_err(|source| {
            if source.kind() == std::io::ErrorKind::UnexpectedEof {
                ContainerError::ReadPastEnd {
                    offset_bytes: 0,
                    part: InputPart::Preamble,
                }
            } else {
                ContainerError::InputUnreadable {
                    offset_bytes: 0,
                    source,
                }
            }
        })?;
        let mut magic = [0_u8; 8];
        magic.copy_from_slice(&bytes[..8]);
        if magic == SOURCE_1_MAGIC {
            return Err(ContainerError::UnsupportedSource1Demo);
        }
        if magic != SOURCE_2_MAGIC {
            return Err(ContainerError::InvalidMagic { found_magic: magic });
        }
        Ok(Self {
            file_info_offset_bytes: optional_offset_bytes(&bytes[8..12]),
            spawn_groups_offset_bytes: optional_offset_bytes(&bytes[12..16]),
        })
    }
}

fn optional_offset_bytes(bytes: &[u8]) -> Option<u64> {
    let mut little_endian = [0_u8; 4];
    little_endian.copy_from_slice(bytes);
    let offset_bytes = u32::from_le_bytes(little_endian);
    (offset_bytes != 0).then_some(u64::from(offset_bytes))
}
