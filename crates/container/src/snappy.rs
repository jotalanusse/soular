use std::fmt;

use crate::DecompressionError;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SnappyError {
    #[error("{kind} is {value}, over the limit of {limit}")]
    LimitExceeded {
        kind: SnappyLimitKind,
        value: usize,
        limit: usize,
    },
    #[error(transparent)]
    Decompression(#[from] DecompressionError),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SnappyLimitKind {
    DecompressedSize,
}

impl fmt::Display for SnappyLimitKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::DecompressedSize => "the decompressed size in bytes",
        })
    }
}

/// Checks the declared decompressed size before allocating.
pub fn decompress_snappy<'buffer>(
    compressed_bytes: &[u8],
    max_decompressed_size_bytes: usize,
    buffer: &'buffer mut Vec<u8>,
) -> Result<&'buffer [u8], SnappyError> {
    let size_bytes = snap::raw::decompress_len(compressed_bytes).map_err(DecompressionError)?;
    if size_bytes > max_decompressed_size_bytes {
        return Err(SnappyError::LimitExceeded {
            kind: SnappyLimitKind::DecompressedSize,
            value: size_bytes,
            limit: max_decompressed_size_bytes,
        });
    }
    buffer.resize(size_bytes, 0);
    let decompressed_size_bytes = snap::raw::Decoder::new()
        .decompress(compressed_bytes, buffer)
        .map_err(DecompressionError)?;
    buffer.truncate(decompressed_size_bytes);
    Ok(buffer)
}
