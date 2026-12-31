use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum BitError {
    #[error(
        "read of {requested_bits} bits at bit {position_bits} overruns the {buffer_size_bits}-bit buffer"
    )]
    ReadPastEnd {
        position_bits: usize,
        requested_bits: usize,
        buffer_size_bits: usize,
    },
    #[error("cannot move to bit {target_position_bits} of a {buffer_size_bits}-bit buffer")]
    SeekPastEnd {
        target_position_bits: usize,
        buffer_size_bits: usize,
    },
    #[error("{kind} is {value}, over the limit of {limit} at bit {position_bits}")]
    LimitExceeded {
        kind: BitLimitKind,
        value: usize,
        limit: usize,
        position_bits: usize,
    },
    #[error("a width of {width_bits} bits is outside {min_bits} to {max_bits}")]
    WidthOutOfRange {
        width_bits: usize,
        min_bits: usize,
        max_bits: usize,
    },
    #[error("invalid varint at bit {position_bits}: it does not end within its maximum size")]
    InvalidVarint { position_bits: usize },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BitLimitKind {
    ReadWidth,
    StringSize,
}

impl fmt::Display for BitLimitKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::ReadWidth => "the read width in bits",
            Self::StringSize => "the string size in bytes",
        })
    }
}
