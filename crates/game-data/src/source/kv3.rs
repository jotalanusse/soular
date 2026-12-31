#[cfg(test)]
mod tests;
#[cfg(test)]
pub(super) mod writer;

use std::borrow::Cow;
use std::collections::BTreeMap;

use super::SourceError;
use super::bytes::Bytes;
use crate::Value;

const VERSION_FIVE: u32 = 0x4b56_3305;
const TRAILER: u32 = 0xffee_dd00;
const LZ4_FRAME_SIZE_BYTES: u16 = 16_384;
const GENERIC_FORMAT: [u8; 16] = [
    0x7c, 0x16, 0x12, 0x74, 0xe9, 0x06, 0x98, 0x46, 0xaf, 0xf2, 0xe6, 0x3e, 0xb5, 0x90, 0x37, 0xe7,
];
const MAX_DECOMPRESSED_SIZE_BYTES: usize = 16 * 1024 * 1024;
const MAX_NODE_COUNT: usize = 1_000_000;
const MAX_DEPTH: usize = 64;
const MAIN: usize = 1;
const AUXILIARY: usize = 0;

#[derive(Clone, Copy, Debug)]
enum Compression {
    Uncompressed,
    Lz4,
    Zstandard,
}

impl Compression {
    fn read(bytes: &mut Bytes<'_>) -> Result<Self, SourceError> {
        let compression = match bytes.unsigned_integer()? {
            0 => Self::Uncompressed,
            1 => Self::Lz4,
            2 => Self::Zstandard,
            _ => return Err(SourceError::Invalid("unknown KV3 compression")),
        };
        let dictionary = bytes.unsigned_short()?;
        let frame_size_bytes = bytes.unsigned_short()?;
        let expected_frame_size_bytes = if matches!(compression, Self::Lz4) {
            LZ4_FRAME_SIZE_BYTES
        } else {
            0
        };
        if dictionary != 0 || frame_size_bytes != expected_frame_size_bytes {
            return Err(SourceError::Invalid(
                "unsupported KV3 compression parameters",
            ));
        }
        Ok(compression)
    }
}

#[derive(Debug)]
struct BufferLayout {
    size_bytes: usize,
    compressed_size_bytes: usize,
    lane_counts: [usize; 4],
    object_count: usize,
}

impl BufferLayout {
    fn decompress<'data>(
        &self,
        bytes: &mut Bytes<'data>,
        compression: Compression,
    ) -> Result<Cow<'data, [u8]>, SourceError> {
        let output = match compression {
            Compression::Uncompressed => return Ok(Cow::Borrowed(bytes.take(self.size_bytes)?)),
            Compression::Lz4 => lz4_flex::block::decompress(
                bytes.take(self.compressed_size_bytes)?,
                self.size_bytes,
            )
            .map_err(|_| SourceError::Invalid("invalid KV3 LZ4 block"))?,
            Compression::Zstandard => {
                zstd::bulk::decompress(bytes.take(self.compressed_size_bytes)?, self.size_bytes)
                    .map_err(|_| SourceError::Invalid("invalid KV3 Zstandard block"))?
            }
        };
        if output.len() != self.size_bytes {
            return Err(SourceError::Invalid(
                "KV3 decompressed size disagrees with the header",
            ));
        }
        Ok(Cow::Owned(output))
    }

    fn lanes<'data>(
        &self,
        bytes: &'data [u8],
    ) -> Result<(Lanes<'data>, Bytes<'data>, Bytes<'data>), SourceError> {
        let mut remaining = Bytes::new(bytes);
        let object_lengths = Bytes::new(
            remaining.take(
                self.object_count
                    .checked_mul(4)
                    .ok_or(SourceError::Invalid("KV3 object count overflows"))?,
            )?,
        );
        let mut lanes = Lanes::empty();
        for (index, (&lane_count, lane)) in self.lane_counts.iter().zip(&mut lanes.0).enumerate() {
            if lane_count == 0 {
                continue;
            }
            let width_bytes = 1 << index;
            let offset_bytes = bytes.len() - remaining.remaining().len();
            let padding_bytes = offset_bytes.next_multiple_of(width_bytes) - offset_bytes;
            remaining.take(padding_bytes)?;
            *lane = Bytes::new(
                remaining.take(
                    lane_count
                        .checked_mul(width_bytes)
                        .ok_or(SourceError::Invalid("KV3 lane size overflows"))?,
                )?,
            );
        }
        Ok((lanes, object_lengths, remaining))
    }
}

#[derive(Debug)]
struct Header {
    compression: Compression,
    type_size_bytes: usize,
    blob_count: usize,
    blob_size_bytes: usize,
    blob_source_size_bytes: usize,
    auxiliary: BufferLayout,
    main: BufferLayout,
}

impl Header {
    fn read(bytes: &mut Bytes<'_>) -> Result<Self, SourceError> {
        if bytes.unsigned_integer()? != VERSION_FIVE || bytes.word::<16>()? != GENERIC_FORMAT {
            return Err(SourceError::UnsupportedKv3Format);
        }
        let compression = Compression::read(bytes)?;
        let byte_count = bytes.count()?;
        let word_count = bytes.count()?;
        let double_word_count = bytes.count()?;
        let type_size_bytes = bytes.count()?;
        bytes.take(4)?;
        let total_size_bytes = bytes.count()?;
        let compressed_size_bytes = bytes.count()?;
        let blob_count = bytes.count()?;
        let blob_size_bytes = bytes.count()?;
        let short_count = bytes.count()?;
        let blob_table_size_bytes = bytes.count()?;
        if blob_table_size_bytes != 0
            || blob_count > MAX_NODE_COUNT
            || (blob_count == 0 && blob_size_bytes != 0)
            || (matches!(compression, Compression::Lz4) && blob_size_bytes != 0)
        {
            return Err(SourceError::Invalid("unsupported KV3 blob frames"));
        }
        let auxiliary_size_bytes = bytes.count()?;
        let auxiliary_compressed_size_bytes = bytes.count()?;
        let main_size_bytes = bytes.count()?;
        let main_compressed_size_bytes = bytes.count()?;
        let main_counts = [
            bytes.count()?,
            bytes.count()?,
            bytes.count()?,
            bytes.count()?,
        ];
        bytes.take(4)?;
        let object_count = bytes.count()?;
        bytes.take(8)?;
        let lane_source_size_bytes = if matches!(compression, Compression::Uncompressed) {
            if auxiliary_compressed_size_bytes != 0 || main_compressed_size_bytes != 0 {
                return Err(SourceError::Invalid(
                    "uncompressed KV3 has compressed buffer sizes",
                ));
            }
            auxiliary_size_bytes + main_size_bytes
        } else {
            auxiliary_compressed_size_bytes + main_compressed_size_bytes
        };
        if matches!(compression, Compression::Uncompressed)
            && compressed_size_bytes != lane_source_size_bytes + blob_size_bytes
        {
            return Err(SourceError::Invalid(
                "uncompressed KV3 has conflicting sizes",
            ));
        }
        let blob_source_size_bytes = compressed_size_bytes
            .checked_sub(lane_source_size_bytes)
            .ok_or(SourceError::Invalid(
                "KV3 compressed buffers exceed the source size",
            ))?;
        let trailer_size_bytes = if blob_count == 0 { 0 } else { 4 };
        if auxiliary_size_bytes + main_size_bytes != total_size_bytes
            || total_size_bytes.saturating_add(blob_size_bytes) > MAX_DECOMPRESSED_SIZE_BYTES
            || (blob_count == 0 && blob_source_size_bytes != 0)
            || compressed_size_bytes + trailer_size_bytes != bytes.remaining().len()
        {
            return Err(SourceError::Invalid("KV3 buffer sizes disagree"));
        }
        Ok(Self {
            compression,
            type_size_bytes,
            blob_count,
            blob_size_bytes,
            blob_source_size_bytes,
            auxiliary: BufferLayout {
                size_bytes: auxiliary_size_bytes,
                compressed_size_bytes: auxiliary_compressed_size_bytes,
                lane_counts: [byte_count, short_count, word_count, double_word_count],
                object_count: 0,
            },
            main: BufferLayout {
                size_bytes: main_size_bytes,
                compressed_size_bytes: main_compressed_size_bytes,
                lane_counts: main_counts,
                object_count,
            },
        })
    }
}

#[derive(Debug)]
struct Lanes<'data>([Bytes<'data>; 4]);

impl Lanes<'_> {
    fn empty() -> Self {
        Self(std::array::from_fn(|_| Bytes::new(&[])))
    }

    fn is_empty(&self) -> bool {
        self.0.iter().all(|lane| lane.remaining().is_empty())
    }
}

#[derive(Clone, Copy, Debug)]
struct Type {
    id: u8,
    flag: Option<u8>,
}

#[derive(Debug)]
struct Decoder<'data> {
    lanes: [Lanes<'data>; 2],
    strings: Vec<&'data str>,
    types: Bytes<'data>,
    object_lengths: Bytes<'data>,
    remaining_node_count: usize,
    blob_lengths: Bytes<'data>,
    blob_bytes: Bytes<'data>,
}

impl Decoder<'_> {
    fn next_type(&mut self) -> Result<Type, SourceError> {
        let [header] = self.types.word()?;
        if header & 0x40 != 0 {
            return Err(SourceError::Invalid("unsupported extended KV3 type"));
        }
        let flag = if header & 0x80 == 0 {
            None
        } else {
            let [flag] = self.types.word()?;
            if flag == 0 {
                return Err(SourceError::Invalid("zero KV3 flag"));
            }
            Some(flag)
        };
        Ok(Type {
            id: header & 0x3f,
            flag,
        })
    }

    fn string(&mut self) -> Result<String, SourceError> {
        let id = i32::from_le_bytes(self.lanes[MAIN].0[2].word()?);
        if id == -1 {
            return Ok(String::new());
        }
        usize::try_from(id)
            .ok()
            .and_then(|index| self.strings.get(index))
            .map(|value| (*value).to_owned())
            .ok_or(SourceError::Invalid(
                "KV3 string index is outside its table",
            ))
    }

    fn value(&mut self, kind: Type, lane: usize, depth: usize) -> Result<Value, SourceError> {
        if depth >= MAX_DEPTH || self.remaining_node_count == 0 {
            return Err(SourceError::Invalid(
                "KV3 tree exceeds the supported limits",
            ));
        }
        self.remaining_node_count -= 1;
        let values = &mut self.lanes[lane].0;
        let value = match kind.id {
            1 => Value::Null,
            2 => {
                let [value] = values[0].word()?;
                match value {
                    0 | 1 => Value::Boolean(value == 1),
                    _ => return Err(SourceError::Invalid("invalid KV3 boolean")),
                }
            }
            3 => Value::Int64(i64::from_le_bytes(values[3].word()?)),
            4 => Value::UInt64(u64::from_le_bytes(values[3].word()?)),
            5 => Value::Float64(u64::from_le_bytes(values[3].word()?)),
            6 => Value::String(self.string()?),
            7 => {
                let size_bytes = self.blob_lengths.count()?;
                Value::BinaryBlob(self.blob_bytes.take(size_bytes)?.to_vec())
            }
            8 | 10 | 24 | 25 => self.array(kind.id, depth)?,
            9 => self.object(depth)?,
            11 => Value::Int32(i32::from_le_bytes(values[2].word()?)),
            12 => Value::UInt32(values[2].unsigned_integer()?),
            13 => Value::Boolean(true),
            14 => Value::Boolean(false),
            15 => Value::Int64(0),
            16 => Value::Int64(1),
            17 => Value::Float64(0.0_f64.to_bits()),
            18 => Value::Float64(1.0_f64.to_bits()),
            19 => Value::Float32(values[2].unsigned_integer()?),
            20 => Value::Int16(i16::from_le_bytes(values[1].word()?)),
            21 => Value::UInt16(values[1].unsigned_short()?),
            22 => Value::Int32(i32::from(i8::from_le_bytes(values[0].word()?))),
            23 => Value::UInt32(u32::from(u8::from_le_bytes(values[0].word()?))),
            26 => Value::UInt32(0),
            27 => Value::UInt32(1),
            _ => return Err(SourceError::Invalid("unsupported KV3 value type")),
        };
        Ok(match kind.flag {
            Some(flag) => Value::Tagged {
                flag,
                value: Box::new(value),
            },
            None => value,
        })
    }

    fn array(&mut self, id: u8, depth: usize) -> Result<Value, SourceError> {
        let element_count = if id == 8 || id == 10 {
            self.lanes[MAIN].0[2].count()?
        } else {
            let [short_count] = self.lanes[MAIN].0[0].word()?;
            usize::from(short_count)
        };
        if element_count > self.remaining_node_count || (element_count == 0 && id != 8) {
            return Err(SourceError::Invalid("invalid KV3 array length"));
        }
        let shared_type = if id == 8 {
            None
        } else {
            Some(self.next_type()?)
        };
        let lane = if id == 25 { AUXILIARY } else { MAIN };
        let mut elements = Vec::new();
        for _ in 0..element_count {
            let kind = match shared_type {
                Some(kind) => kind,
                None => self.next_type()?,
            };
            elements.push(self.value(kind, lane, depth + 1)?);
        }
        Ok(Value::Array(elements))
    }

    fn object(&mut self, depth: usize) -> Result<Value, SourceError> {
        let element_count = self.object_lengths.count()?;
        if element_count > self.remaining_node_count {
            return Err(SourceError::Invalid("invalid KV3 object length"));
        }
        let mut object = BTreeMap::new();
        for _ in 0..element_count {
            let kind = self.next_type()?;
            let name = self.string()?;
            let value = self.value(kind, MAIN, depth + 1)?;
            if object.insert(name, value).is_some() {
                return Err(SourceError::Invalid("duplicate KV3 object member"));
            }
        }
        Ok(Value::Object(object))
    }
}

pub(super) fn decode(bytes: &[u8]) -> Result<Value, SourceError> {
    let mut source = Bytes::new(bytes);
    let header = Header::read(&mut source)?;
    let auxiliary = header
        .auxiliary
        .decompress(&mut source, header.compression)?;
    let main = header.main.decompress(&mut source, header.compression)?;
    let (mut auxiliary, _, after_auxiliary) = header.auxiliary.lanes(&auxiliary)?;
    let (main, object_lengths, mut after_main) = header.main.lanes(&main)?;
    let types = Bytes::new(after_main.take(header.type_size_bytes)?);
    let blob_lengths = Bytes::new(after_main.take(header.blob_count * 4)?);
    let blob_source = source.take(header.blob_source_size_bytes)?;
    let blob_bytes = match header.compression {
        Compression::Zstandard if !blob_source.is_empty() => Cow::Owned(
            zstd::bulk::decompress(blob_source, header.blob_size_bytes)
                .map_err(|_| SourceError::Invalid("invalid KV3 Zstandard blobs"))?,
        ),
        Compression::Uncompressed | Compression::Lz4 | Compression::Zstandard => {
            Cow::Borrowed(blob_source)
        }
    };
    if blob_bytes.len() != header.blob_size_bytes
        || (header.blob_count > 0 && source.unsigned_integer()? != TRAILER)
        || !source.remaining().is_empty()
    {
        return Err(SourceError::Invalid("invalid KV3 blob extent"));
    }
    if after_main.unsigned_integer()? != TRAILER
        || !after_main.remaining().is_empty()
        || !after_auxiliary.remaining().is_empty()
    {
        return Err(SourceError::Invalid(
            "invalid KV3 trailer or extra buffer bytes",
        ));
    }
    let string_count = auxiliary.0[2].count()?;
    if string_count > auxiliary.0[0].remaining().len() {
        return Err(SourceError::Invalid(
            "KV3 string count exceeds the string lane",
        ));
    }
    let mut strings = Vec::new();
    for _ in 0..string_count {
        let string = str::from_utf8(auxiliary.0[0].terminated()?)
            .map_err(|_| SourceError::Invalid("invalid UTF-8 in KV3 string table"))?;
        strings.push(string);
    }
    let mut decoder = Decoder {
        lanes: [auxiliary, main],
        strings,
        types,
        object_lengths,
        remaining_node_count: MAX_NODE_COUNT,
        blob_lengths,
        blob_bytes: Bytes::new(&blob_bytes),
    };
    let kind = decoder.next_type()?;
    let root = decoder.value(kind, MAIN, 0)?;
    if !decoder.types.remaining().is_empty()
        || !decoder.object_lengths.remaining().is_empty()
        || !decoder.blob_lengths.remaining().is_empty()
        || !decoder.blob_bytes.remaining().is_empty()
        || decoder.lanes.iter().any(|lane| !lane.is_empty())
    {
        return Err(SourceError::Invalid("unconsumed KV3 lanes or types"));
    }
    Ok(root)
}
