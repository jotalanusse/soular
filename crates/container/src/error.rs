use std::fmt;

use soular_ids::Tick;

use crate::CommandKind;

#[derive(Debug, thiserror::Error)]
pub enum ContainerError {
    #[error("read failed at byte {offset_bytes}")]
    InputUnreadable {
        offset_bytes: u64,
        source: std::io::Error,
    },
    #[error("this is a Source 1 demo (HL2DEMO), not a Source 2 demo")]
    UnsupportedSource1Demo,
    #[error("not a Source 2 demo: the file starts with {found_magic:?} instead of PBDEMS2")]
    InvalidMagic { found_magic: [u8; 8] },
    #[error("input ended inside the {part} at byte {offset_bytes}")]
    ReadPastEnd { offset_bytes: u64, part: InputPart },
    #[error(
        "invalid varint in a frame header at byte {offset_bytes}: it does not end within {max_bytes} bytes",
        max_bytes = crate::varint::MAX_VARINT32_BYTES
    )]
    InvalidVarint { offset_bytes: u64 },
    #[error("{kind} is {value}, over the limit of {limit} in the {frame}")]
    LimitExceeded {
        frame: FrameContext,
        kind: ContainerLimitKind,
        value: usize,
        limit: usize,
    },
    #[error("cannot decompress the body of the {frame}")]
    Decompression {
        frame: FrameContext,
        /// The error that caused it.
        source: DecompressionError,
    },
    #[error("an earlier error left the reader at an unknown position; resume at a known frame")]
    AfterError,
    #[error("no frame body to read: call next_frame first, and read each body only once")]
    NoPendingBody,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputPart {
    Preamble,
    FrameHeader,
    FrameBody,
}

impl fmt::Display for InputPart {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Preamble => "preamble",
            Self::FrameHeader => "frame header",
            Self::FrameBody => "frame body",
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameContext {
    pub offset_bytes: u64,
    pub kind: CommandKind,
    pub tick: Tick,
}

impl fmt::Display for FrameContext {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{} frame at byte {} (tick {})",
            self.kind, self.offset_bytes, self.tick
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ContainerLimitKind {
    EncodedBodySize,
    DecodedBodySize,
}

impl fmt::Display for ContainerLimitKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::EncodedBodySize => "the encoded body size in bytes",
            Self::DecodedBodySize => "the decoded body size in bytes",
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct DecompressionError(pub(crate) snap::Error);
