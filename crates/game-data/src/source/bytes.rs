use super::SourceError;

const TRUNCATED: SourceError = SourceError::Invalid("truncated source buffer");

#[derive(Debug)]
pub(super) struct Bytes<'data>(&'data [u8]);

impl<'data> Bytes<'data> {
    pub(super) fn new(bytes: &'data [u8]) -> Self {
        Self(bytes)
    }

    pub(super) fn remaining(&self) -> &'data [u8] {
        self.0
    }

    pub(super) fn take(&mut self, size_bytes: usize) -> Result<&'data [u8], SourceError> {
        let (bytes, rest) = self.0.split_at_checked(size_bytes).ok_or(TRUNCATED)?;
        self.0 = rest;
        Ok(bytes)
    }

    pub(super) fn word<const SIZE: usize>(&mut self) -> Result<[u8; SIZE], SourceError> {
        let (word, rest) = self.0.split_first_chunk::<SIZE>().ok_or(TRUNCATED)?;
        self.0 = rest;
        Ok(*word)
    }

    pub(super) fn unsigned_short(&mut self) -> Result<u16, SourceError> {
        Ok(u16::from_le_bytes(self.word()?))
    }

    pub(super) fn unsigned_integer(&mut self) -> Result<u32, SourceError> {
        Ok(u32::from_le_bytes(self.word()?))
    }

    pub(super) fn count(&mut self) -> Result<usize, SourceError> {
        let value = i32::from_le_bytes(self.word()?);
        usize::try_from(value).map_err(|_| SourceError::Invalid("negative source count"))
    }

    pub(super) fn terminated(&mut self) -> Result<&'data [u8], SourceError> {
        let size_bytes = self
            .0
            .iter()
            .position(|&character| character == 0)
            .ok_or(TRUNCATED)?;
        let string = self.take(size_bytes)?;
        self.take(1)?;
        Ok(string)
    }
}
