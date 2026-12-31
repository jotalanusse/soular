mod allowance;
pub mod death_position;
pub mod field_path_codes;
mod qualification;
pub mod valve_names;

pub use allowance::Allowance;
pub use qualification::{
    QUALIFICATION_DIRECTORY_VARIABLE, QualificationComponent, write_qualification_report,
};

const PAYLOAD_BITS: u8 = 0x7f;
const CONTINUATION_BIT: u8 = 0x80;

const SOURCE_2_MAGIC: &[u8; 8] = b"PBDEMS2\0";

const PREAMBLE_OFFSETS_START_BYTES: usize = 8;

/// The environment variable that, when set to `1`, lets the tests of game files that
/// are not on disk pass without reading them. Unset, missing game files fail them.
pub const SKIP_MISSING_GAME_VARIABLE: &str = "SOULAR_SKIP_MISSING_GAME";

/// The environment variable that names the new directory the app's screenshot capture
/// writes; unset, the capture does nothing.
pub const SCREENSHOT_DIRECTORY_VARIABLE: &str = "SOULAR_SCREENSHOT_DIRECTORY";

/// Observed corpus interval for tests, not a reader constraint.
pub const FULL_PACKET_INTERVAL_TICKS: u32 = 3840;

/// A directory of its own under the system's temporary directory, removed recursively
/// on drop.
#[derive(Debug)]
pub struct TemporaryDirectory(tempfile::TempDir);

impl TemporaryDirectory {
    /// `name` starts the directory's name, so one left behind by a killed test can be
    /// traced. Two calls with one name get two directories.
    pub fn new(name: &str) -> std::io::Result<Self> {
        tempfile::Builder::new()
            .prefix(&format!("soular-{name}-"))
            .tempdir()
            .map(Self)
    }

    pub fn path(&self) -> &std::path::Path {
        self.0.path()
    }
}

#[derive(Debug)]
pub struct OneByteAtATime<R>(pub R);

impl<R: std::io::Read> std::io::Read for OneByteAtATime<R> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        match buffer.first_mut() {
            Some(first) => self.0.read(std::slice::from_mut(first)),
            None => Ok(0),
        }
    }
}

pub type TestResult<Success = ()> = Result<Success, Box<dyn std::error::Error + Send + Sync>>;

/// Writes least significant bit first; final bytes are zero-padded.
#[derive(Debug, Clone, Default)]
pub struct BitWriter {
    bytes: Vec<u8>,
    size_bits: usize,
}

impl BitWriter {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn size_bits(&self) -> usize {
        self.size_bits
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }

    pub fn into_bytes(self) -> Vec<u8> {
        self.bytes
    }

    /// Writes only the lowest `width_bits` bits.
    pub fn write_bits(&mut self, value: u64, width_bits: usize) -> &mut Self {
        for bit_index in 0..width_bits {
            self.write_bit((value >> bit_index) & 1 == 1);
        }
        self
    }

    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "the bool is the bit written"
    )]
    pub fn write_bit(&mut self, bit: bool) -> &mut Self {
        if self.size_bits.is_multiple_of(8) {
            self.bytes.push(0);
        }
        if let Some(last) = self.bytes.last_mut() {
            *last |= u8::from(bit) << (self.size_bits % 8);
        }
        self.size_bits += 1;
        self
    }

    pub fn write_code(&mut self, code: &str) -> &mut Self {
        for character in code.chars() {
            self.write_bit(character == '1');
        }
        self
    }

    pub fn write_bytes(&mut self, bytes: &[u8]) -> &mut Self {
        for byte in bytes {
            self.write_bits(u64::from(*byte), 8);
        }
        self
    }

    pub fn write_uvarint(&mut self, mut value: u64) -> &mut Self {
        loop {
            let low_seven_bits = value & u64::from(PAYLOAD_BITS);
            value >>= 7;
            if value == 0 {
                return self.write_bits(low_seven_bits, 8);
            }
            self.write_bits(low_seven_bits | u64::from(CONTINUATION_BIT), 8);
        }
    }

    /// Uses zigzag encoding.
    pub fn write_signed_varint(&mut self, value: i64) -> &mut Self {
        self.write_uvarint(value.cast_unsigned() << 1 ^ (value >> 63).cast_unsigned())
    }

    pub fn write_ubitvar(&mut self, value: u32) -> &mut Self {
        let value = u64::from(value);
        let (selector, rest_bits) = match value {
            0..=15 => return self.write_bits(value, 6),
            16..=255 => (0x10, 4),
            256..=4095 => (0x20, 8),
            _ => (0x30, 28),
        };
        self.write_bits(value & 0x0f | selector, 6)
            .write_bits(value >> 4, rest_bits)
    }

    pub fn write_ubitvar_field_path(&mut self, value: u32) -> &mut Self {
        for (flag_count, value_bits) in [2_usize, 4, 10, 17].into_iter().enumerate() {
            if u64::from(value) < 1 << value_bits {
                return self
                    .write_bits(1 << flag_count, flag_count + 1)
                    .write_bits(u64::from(value), value_bits);
            }
        }
        self.write_bits(0, 4).write_bits(u64::from(value), 31)
    }

    pub fn append_writer(&mut self, source: &BitWriter) -> &mut Self {
        for bit_index in 0..source.size_bits {
            self.write_bit(source.bytes[bit_index / 8] >> (bit_index % 8) & 1 == 1);
        }
        self
    }
}

#[derive(Debug, Clone)]
pub struct DemoWriter {
    bytes: Vec<u8>,
}

impl DemoWriter {
    pub fn new() -> Self {
        let mut bytes = SOURCE_2_MAGIC.to_vec();
        bytes.extend_from_slice(&[0; 8]);
        Self { bytes }
    }

    pub fn set_offsets(
        &mut self,
        file_info_offset_bytes: u32,
        spawn_groups_offset_bytes: u32,
    ) -> &mut Self {
        let offsets = [file_info_offset_bytes, spawn_groups_offset_bytes]
            .into_iter()
            .flat_map(u32::to_le_bytes);
        for (byte, offset_byte) in self.bytes[PREAMBLE_OFFSETS_START_BYTES..]
            .iter_mut()
            .zip(offsets)
        {
            *byte = offset_byte;
        }
        self
    }

    /// `raw_command_id` includes any compression flag; `raw_tick` is `u32::MAX` for signon.
    pub fn frame(&mut self, raw_command_id: u32, raw_tick: u32, stored_body: &[u8]) -> &mut Self {
        push_uvarint(&mut self.bytes, u64::from(raw_command_id));
        push_uvarint(&mut self.bytes, u64::from(raw_tick));
        push_uvarint(&mut self.bytes, stored_body.len() as u64);
        self.bytes.extend_from_slice(stored_body);
        self
    }

    pub fn bytes(&mut self, bytes: &[u8]) -> &mut Self {
        self.bytes.extend_from_slice(bytes);
        self
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }

    pub fn size_bytes(&self) -> usize {
        self.bytes.len()
    }

    pub fn into_bytes(self) -> Vec<u8> {
        self.bytes
    }
}

impl Default for DemoWriter {
    fn default() -> Self {
        Self::new()
    }
}

/// Whether missing game files fail a test: always, unless `SOULAR_SKIP_MISSING_GAME=1`.
pub fn game_is_required() -> bool {
    !std::env::var(SKIP_MISSING_GAME_VARIABLE).is_ok_and(|value| value == "1")
}

pub fn push_uvarint(bytes: &mut Vec<u8>, mut value: u64) {
    loop {
        let low_seven_bits = value.to_le_bytes()[0] & PAYLOAD_BITS;
        value >>= 7;
        if value == 0 {
            bytes.push(low_seven_bits);
            return;
        }
        bytes.push(low_seven_bits | CONTINUATION_BIT);
    }
}
