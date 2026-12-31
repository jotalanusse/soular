const BYTES_PER_MEBIBYTE: usize = 1 << 20;

/// Checked before allocation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StringTableLimits {
    pub max_tables: usize,
    pub max_rows_per_table: usize,
    pub max_key_size_bytes: usize,
    /// Applies to a value's size on the wire and after decompression, and to a fixed
    /// value size.
    pub max_value_size_bytes: usize,
    /// Bounds the whole decompressed create-message entry block.
    pub max_table_data_size_bytes: usize,
}

impl Default for StringTableLimits {
    fn default() -> Self {
        Self {
            max_tables: 256,
            max_rows_per_table: 1 << 20,
            max_key_size_bytes: 4096,
            max_value_size_bytes: BYTES_PER_MEBIBYTE,
            max_table_data_size_bytes: 64 * BYTES_PER_MEBIBYTE,
        }
    }
}
