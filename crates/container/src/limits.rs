const BYTES_PER_MEBIBYTE: usize = 1 << 20;

/// Checked before allocation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContainerLimits {
    pub max_encoded_body_size_bytes: usize,
    pub max_decoded_body_size_bytes: usize,
}

impl Default for ContainerLimits {
    fn default() -> Self {
        Self {
            max_encoded_body_size_bytes: 16 * BYTES_PER_MEBIBYTE,
            max_decoded_body_size_bytes: 64 * BYTES_PER_MEBIBYTE,
        }
    }
}
