use std::fmt;
use std::io::{self, Read, Write};

use sha2::Digest;

const SHA256_SIZE_BYTES: usize = 32;
const SHA256_HEX_DIGIT_COUNT: usize = 2 * SHA256_SIZE_BYTES;
const BYTES_PER_MEBIBYTE: usize = 1 << 20;

/// Parses and serializes as 64 lowercase hexadecimal digits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Sha256([u8; SHA256_SIZE_BYTES]);

impl Sha256 {
    /// The size of the buffer [`Self::from_reader`] reads into, which is all the memory one
    /// hash holds.
    pub const READ_BUFFER_SIZE_BYTES: usize = BYTES_PER_MEBIBYTE;

    pub const fn from_bytes(bytes: [u8; SHA256_SIZE_BYTES]) -> Self {
        Self(bytes)
    }

    pub fn from_content(bytes: &[u8]) -> Self {
        Self(sha2::Sha256::digest(bytes).into())
    }

    /// Reads to the end; the number is the count of bytes read.
    pub fn from_reader(reader: impl Read) -> io::Result<(Self, u64)> {
        Self::copy(reader, io::sink())
    }

    pub fn copy(mut reader: impl Read, mut writer: impl Write) -> io::Result<(Self, u64)> {
        let mut hasher = Sha256Hasher::default();
        let mut buffer = vec![0; Self::READ_BUFFER_SIZE_BYTES];
        let mut size_bytes = 0;
        loop {
            let read_size_bytes = match reader.read(&mut buffer) {
                Ok(read_size_bytes) => read_size_bytes,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(error),
            };
            if read_size_bytes == 0 {
                return Ok((hasher.into_sha256(), size_bytes));
            }
            writer.write_all(&buffer[..read_size_bytes])?;
            hasher.update(&buffer[..read_size_bytes]);
            size_bytes += read_size_bytes as u64;
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        if text.len() != SHA256_HEX_DIGIT_COUNT {
            return None;
        }
        let mut bytes = [0; SHA256_SIZE_BYTES];
        for (byte, [high, low]) in bytes.iter_mut().zip(text.as_bytes().as_chunks::<2>().0) {
            *byte = (hex_digit_value(*high)? << 4) | hex_digit_value(*low)?;
        }
        Some(Self(bytes))
    }

    pub const fn as_bytes(&self) -> &[u8; SHA256_SIZE_BYTES] {
        &self.0
    }
}

impl fmt::Display for Sha256 {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        for byte in self.0 {
            write!(formatter, "{byte:02x}")?;
        }
        Ok(())
    }
}

impl serde::Serialize for Sha256 {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> serde::Deserialize<'de> for Sha256 {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = <std::borrow::Cow<'de, str>>::deserialize(deserializer)?;
        Self::parse(&text).ok_or_else(|| {
            serde::de::Error::invalid_value(
                serde::de::Unexpected::Str(&text),
                &"64 lowercase hex digits",
            )
        })
    }
}

#[derive(Debug, Clone, Default)]
pub struct Sha256Hasher(sha2::Sha256);

impl Sha256Hasher {
    pub fn update(&mut self, bytes: &[u8]) {
        self.0.update(bytes);
    }

    pub fn into_sha256(self) -> Sha256 {
        Sha256(self.0.finalize().into())
    }
}

fn hex_digit_value(digit: u8) -> Option<u8> {
    match digit {
        b'0'..=b'9' => Some(digit - b'0'),
        b'a'..=b'f' => Some(digit - b'a' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ABC_SHA256: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

    #[test]
    fn the_sha256_of_abc_is_the_known_vector() {
        assert_eq!(Sha256::from_content(b"abc").to_string(), ABC_SHA256);
    }

    #[test]
    fn only_64_lowercase_hex_digits_parse() {
        assert_eq!(
            Sha256::parse(ABC_SHA256)
                .map(|sha256| sha256.to_string())
                .as_deref(),
            Some(ABC_SHA256)
        );
        assert_eq!(Sha256::parse(&ABC_SHA256.to_uppercase()), None);
        assert_eq!(Sha256::parse(&ABC_SHA256[1..]), None);
        assert_eq!(Sha256::parse(&format!("{ABC_SHA256}0")), None);
        assert_eq!(Sha256::parse(&ABC_SHA256.replace('b', "g")), None);
    }

    #[test]
    fn parts_hash_like_the_whole() {
        let mut hasher = Sha256Hasher::default();
        hasher.update(b"a");
        hasher.update(b"bc");
        assert_eq!(hasher.into_sha256(), Sha256::from_content(b"abc"));
    }

    #[test]
    fn a_reader_hashes_like_its_content_across_buffers() -> io::Result<()> {
        assert_eq!(
            Sha256::from_reader(b"abc".as_slice())?,
            (Sha256::from_content(b"abc"), 3)
        );
        let content: Vec<u8> = (0..=u8::MAX)
            .cycle()
            .take(Sha256::READ_BUFFER_SIZE_BYTES + 3)
            .collect();
        let expected = (Sha256::from_content(&content), content.len() as u64);
        assert_eq!(Sha256::from_reader(content.as_slice())?, expected);
        let mut copy = Vec::new();
        assert_eq!(Sha256::copy(content.as_slice(), &mut copy)?, expected);
        assert_eq!(copy, content);
        assert_eq!(
            Sha256::copy(content.as_slice(), &mut [0; 4][..]).map_err(|error| error.kind()),
            Err(io::ErrorKind::WriteZero)
        );
        Ok(())
    }

    #[test]
    fn an_interrupted_read_is_retried() -> io::Result<()> {
        struct InterruptedOnce<'a> {
            is_interrupted: bool,
            content: &'a [u8],
        }
        impl Read for InterruptedOnce<'_> {
            fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
                if std::mem::take(&mut self.is_interrupted) {
                    return Err(io::ErrorKind::Interrupted.into());
                }
                self.content.read(buffer)
            }
        }
        let reader = InterruptedOnce {
            is_interrupted: true,
            content: b"abc",
        };
        assert_eq!(
            Sha256::from_reader(reader)?,
            (Sha256::from_content(b"abc"), 3)
        );
        Ok(())
    }
}
