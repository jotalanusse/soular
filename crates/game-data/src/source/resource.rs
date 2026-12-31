#[cfg(test)]
mod tests;

use super::SourceError;
use super::bytes::Bytes;
use super::kv3;
use crate::Value;

const HEADER_VERSION: u16 = 12;
const HEADER_SIZE_BYTES: usize = 16;
const BLOCK_OFFSET_POSITION_BYTES: usize = 8;
const BLOCK_ENTRY_SIZE_BYTES: usize = 12;
const DATA_TAG: [u8; 4] = *b"DATA";
const EXTERNAL_REFERENCES_TAG: [u8; 4] = *b"RERL";

pub fn decode_vdata(bytes: &[u8]) -> Result<Value, SourceError> {
    let mut header = Bytes::new(bytes);
    if header.unsigned_integer()? as usize != bytes.len() {
        return Err(SourceError::Invalid(
            "resource size differs from its header",
        ));
    }
    if header.unsigned_short()? != HEADER_VERSION || header.unsigned_short()? != 0 {
        return Err(SourceError::Invalid("unsupported VData resource version"));
    }
    decode_resource_data(bytes)
}

pub fn decode_resource_data(bytes: &[u8]) -> Result<Value, SourceError> {
    kv3::decode(
        resource_block(bytes, DATA_TAG)?
            .ok_or(SourceError::Invalid("resource has no DATA block"))?,
    )
}

pub fn panorama_style(bytes: &[u8]) -> Result<&str, SourceError> {
    let version = Bytes::new(
        bytes
            .get(6..)
            .ok_or(SourceError::Invalid("truncated compiled resource header"))?,
    )
    .unsigned_short()?;
    let block = resource_block(bytes, DATA_TAG)?
        .ok_or(SourceError::Invalid("Panorama style has no DATA block"))?;
    let mut data = Bytes::new(block);
    data.unsigned_integer()?;
    let image_count = data.unsigned_short()?;
    for _ in 0..image_count {
        data.terminated()?;
        data.take(if version >= 3 { 8 } else { 4 })?;
    }
    str::from_utf8(data.remaining())
        .map_err(|_| SourceError::Invalid("invalid UTF-8 in Panorama style"))
}

pub fn external_references(bytes: &[u8]) -> Result<Vec<&str>, SourceError> {
    let Some(block) = resource_block(bytes, EXTERNAL_REFERENCES_TAG)? else {
        return Ok(Vec::new());
    };
    let mut header = Bytes::new(block);
    let start_bytes = header.unsigned_integer()? as usize;
    let reference_count = header.unsigned_integer()? as usize;
    if reference_count == 0 {
        return Ok(Vec::new());
    }
    let end_bytes = reference_count
        .checked_mul(16)
        .and_then(|size| start_bytes.checked_add(size))
        .ok_or(SourceError::Invalid(
            "resource reference directory overflows",
        ))?;
    let entries = block
        .get(start_bytes..end_bytes)
        .filter(|_| start_bytes >= 8)
        .ok_or(SourceError::Invalid("invalid resource reference directory"))?;
    entries
        .as_chunks::<16>()
        .0
        .iter()
        .enumerate()
        .map(|(index, entry)| {
            let mut record = Bytes::new(&entry[8..]);
            let offset = record.unsigned_integer()? as usize;
            let start = start_bytes + index * 16 + 8;
            let name_bytes = start
                .checked_add(offset)
                .filter(|&start| start >= end_bytes)
                .and_then(|start| block.get(start..))
                .ok_or(SourceError::Invalid("invalid resource reference offset"))?;
            str::from_utf8(Bytes::new(name_bytes).terminated()?)
                .map_err(|_| SourceError::Invalid("invalid UTF-8 in resource reference"))
        })
        .collect()
}

fn resource_block(bytes: &[u8], requested: [u8; 4]) -> Result<Option<&[u8]>, SourceError> {
    let mut header = Bytes::new(bytes);
    let size_bytes = header.unsigned_integer()? as usize;
    let bytes = bytes.get(..size_bytes).ok_or(SourceError::Invalid(
        "resource is shorter than its declared extent",
    ))?;
    if header.unsigned_short()? != HEADER_VERSION {
        return Err(SourceError::Invalid("unsupported compiled resource header"));
    }
    header.unsigned_short()?;
    let directory_offset_bytes = (header.unsigned_integer()? as usize)
        .checked_add(BLOCK_OFFSET_POSITION_BYTES)
        .filter(|&offset_bytes| offset_bytes >= HEADER_SIZE_BYTES)
        .ok_or(SourceError::Invalid(
            "invalid resource block directory offset",
        ))?;
    let block_count = header.unsigned_integer()? as usize;
    let directory_end_bytes = block_count
        .checked_mul(BLOCK_ENTRY_SIZE_BYTES)
        .and_then(|size_bytes| directory_offset_bytes.checked_add(size_bytes))
        .ok_or(SourceError::Invalid("resource block directory overflows"))?;
    let directory = bytes
        .get(directory_offset_bytes..directory_end_bytes)
        .ok_or(SourceError::Invalid(
            "resource block directory extends beyond the file",
        ))?;
    let mut data = None;
    for (index, entry) in directory
        .as_chunks::<BLOCK_ENTRY_SIZE_BYTES>()
        .0
        .iter()
        .enumerate()
    {
        let mut record = Bytes::new(entry);
        let tag = record.word::<4>()?;
        let offset_bytes = record.unsigned_integer()? as usize;
        let size_bytes = record.unsigned_integer()? as usize;
        let field_position_bytes = directory_offset_bytes + index * BLOCK_ENTRY_SIZE_BYTES + 4;
        let start_bytes = field_position_bytes
            .checked_add(offset_bytes)
            .ok_or(SourceError::Invalid("resource block offset overflows"))?;
        let end_bytes = start_bytes
            .checked_add(size_bytes)
            .ok_or(SourceError::Invalid("resource block size overflows"))?;
        let block = bytes
            .get(start_bytes..end_bytes)
            .ok_or(SourceError::Invalid(
                "resource block extends beyond the file",
            ))?;
        if size_bytes > 0 && start_bytes < directory_end_bytes {
            return Err(SourceError::Invalid(
                "resource block overlaps its directory",
            ));
        }
        if tag == requested && data.replace(block).is_some() {
            return Err(SourceError::Invalid(
                "resource has a duplicate requested block",
            ));
        }
    }
    Ok(data)
}
