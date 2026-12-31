#[cfg(test)]
mod tests;

use std::io::{Read, Seek, SeekFrom};

use soular_ids::Tick;

use crate::varint::{VarintOutcome, read_uvarint32};
use crate::{
    COMPRESSED_FLAG, CommandKind, ContainerError, ContainerLimitKind, ContainerLimits,
    FrameContext, FullPacketIndex, InputPart, PREAMBLE_SIZE_BYTES, Preamble, SnappyError,
    SnappyLimitKind, decompress_snappy,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Frame {
    pub kind: CommandKind,
    pub tick: Tick,
    pub offset_bytes: u64,
    pub encoded_size_bytes: usize,
    pub is_compressed: bool,
}

impl Frame {
    fn context(&self) -> FrameContext {
        FrameContext {
            offset_bytes: self.offset_bytes,
            kind: self.kind,
            tick: self.tick,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DemoEnd {
    /// EOF after a `Stop` frame was seen.
    Stopped,
    /// EOF at a frame boundary without a `Stop` frame.
    Truncated,
}

impl DemoEnd {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Stopped => "stopped",
            Self::Truncated => "truncated",
        }
    }
}

/// Input errors poison later reads until [`resume_at`](Self::resume_at) moves to a known frame.
///
/// ```no_run
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// use std::fs::File;
/// use std::io::BufReader;
/// use soular_container::{CommandKind, FrameReader};
///
/// let mut reader = FrameReader::new(BufReader::new(File::open("match.dem")?))?;
/// let mut packet_size_bytes = 0;
/// while let Some(frame) = reader.next_frame()? {
///     if frame.kind == CommandKind::Packet {
///         packet_size_bytes += reader.read_body()?.len();
///     }
/// }
/// println!("{packet_size_bytes} packet bytes");
/// # Ok(())
/// # }
/// ```
#[derive(Debug)]
pub struct FrameReader<R> {
    reader: R,
    preamble: Preamble,
    limits: ContainerLimits,
    offset_bytes: u64,
    pending_frame: Option<Frame>,
    encoded_body: Vec<u8>,
    decoded_body: Vec<u8>,
    last_body: Option<BodyBuffer>,
    state: ReadState,
    full_packets: Option<FullPacketIndex>,
}

impl<R: Read> FrameReader<R> {
    /// Wrap file inputs in a `BufReader`.
    pub fn new(reader: R) -> Result<Self, ContainerError> {
        Self::with_limits(reader, ContainerLimits::default())
    }

    pub fn with_limits(mut reader: R, limits: ContainerLimits) -> Result<Self, ContainerError> {
        let preamble = Preamble::read(&mut reader)?;
        Ok(Self {
            reader,
            preamble,
            limits,
            offset_bytes: PREAMBLE_SIZE_BYTES,
            pending_frame: None,
            encoded_body: Vec::new(),
            decoded_body: Vec::new(),
            last_body: None,
            state: ReadState::Reading {
                has_seen_stop: false,
            },
            full_packets: None,
        })
    }

    pub fn preamble(&self) -> &Preamble {
        &self.preamble
    }

    pub fn offset_bytes(&self) -> u64 {
        self.offset_bytes
    }

    /// `None` until EOF. Only frames read since the last `resume_at` count towards seeing `Stop`.
    pub fn end(&self) -> Option<DemoEnd> {
        match self.state {
            ReadState::Ended(end) => Some(end),
            ReadState::Reading { .. } | ReadState::Failed => None,
        }
    }

    pub fn has_failed(&self) -> bool {
        self.state == ReadState::Failed
    }

    /// Valid until the next frame is read.
    pub fn body(&self) -> Option<&[u8]> {
        self.last_body.map(|buffer| self.body_in(buffer))
    }

    fn body_in(&self, buffer: BodyBuffer) -> &[u8] {
        match buffer {
            BodyBuffer::Encoded => &self.encoded_body,
            BodyBuffer::Decoded => &self.decoded_body,
        }
    }

    /// Skips the previous frame's unread body. `None` at EOF on a frame boundary.
    pub fn next_frame(&mut self) -> Result<Option<Frame>, ContainerError> {
        let has_seen_stop = match self.state {
            ReadState::Reading { has_seen_stop } => has_seen_stop,
            ReadState::Ended(_) => return Ok(None),
            ReadState::Failed => return Err(ContainerError::AfterError),
        };
        let end_at_input_end = if has_seen_stop {
            DemoEnd::Stopped
        } else {
            DemoEnd::Truncated
        };
        let frame_result = self.read_next_frame(end_at_input_end);
        self.fail_on_error(frame_result)
    }

    /// Decompresses the body when needed.
    pub fn read_body(&mut self) -> Result<&[u8], ContainerError> {
        if self.state == ReadState::Failed {
            return Err(ContainerError::AfterError);
        }
        let Some(frame) = self.pending_frame.take() else {
            return Err(ContainerError::NoPendingBody);
        };
        let body_result = self.read_frame_body(frame);
        let buffer = self.fail_on_error(body_result)?;
        Ok(self.body_in(buffer))
    }

    fn fail_on_error<Value>(
        &mut self,
        read_result: Result<Value, ContainerError>,
    ) -> Result<Value, ContainerError> {
        if read_result.is_err() {
            self.state = ReadState::Failed;
            self.pending_frame = None;
            self.last_body = None;
        }
        read_result
    }

    fn read_next_frame(
        &mut self,
        end_at_input_end: DemoEnd,
    ) -> Result<Option<Frame>, ContainerError> {
        self.last_body = None;
        if let Some(frame) = self.pending_frame.take() {
            self.skip_bytes(frame.encoded_size_bytes)?;
        }
        let offset_bytes = self.offset_bytes;
        let Some(raw_command_id) = self.read_first_header_varint()? else {
            self.state = ReadState::Ended(end_at_input_end);
            return Ok(None);
        };
        let raw_tick = self.read_header_varint()?;
        let raw_size_bytes = self.read_header_varint()?;

        let frame = Frame {
            kind: CommandKind::from_id(raw_command_id & !COMPRESSED_FLAG),
            tick: Tick::from_raw(raw_tick),
            offset_bytes,
            encoded_size_bytes: raw_size_bytes as usize,
            is_compressed: raw_command_id & COMPRESSED_FLAG != 0,
        };
        if frame.encoded_size_bytes > self.limits.max_encoded_body_size_bytes {
            return Err(ContainerError::LimitExceeded {
                frame: frame.context(),
                kind: ContainerLimitKind::EncodedBodySize,
                value: frame.encoded_size_bytes,
                limit: self.limits.max_encoded_body_size_bytes,
            });
        }
        if frame.kind == CommandKind::Stop {
            self.state = ReadState::Reading {
                has_seen_stop: true,
            };
        }
        self.pending_frame = Some(frame);
        Ok(Some(frame))
    }

    fn read_frame_body(&mut self, frame: Frame) -> Result<BodyBuffer, ContainerError> {
        self.encoded_body.resize(frame.encoded_size_bytes, 0);
        self.reader
            .read_exact(&mut self.encoded_body)
            .map_err(|source| self.body_read_error(source))?;
        self.offset_bytes += frame.encoded_size_bytes as u64;
        if !frame.is_compressed {
            self.last_body = Some(BodyBuffer::Encoded);
            return Ok(BodyBuffer::Encoded);
        }
        decompress_snappy(
            &self.encoded_body,
            self.limits.max_decoded_body_size_bytes,
            &mut self.decoded_body,
        )
        .map_err(|error| match error {
            SnappyError::LimitExceeded {
                kind: SnappyLimitKind::DecompressedSize,
                value,
                limit,
            } => ContainerError::LimitExceeded {
                frame: frame.context(),
                kind: ContainerLimitKind::DecodedBodySize,
                value,
                limit,
            },
            SnappyError::Decompression(source) => ContainerError::Decompression {
                frame: frame.context(),
                source,
            },
        })?;
        self.last_body = Some(BodyBuffer::Decoded);
        Ok(BodyBuffer::Decoded)
    }

    fn read_first_header_varint(&mut self) -> Result<Option<u32>, ContainerError> {
        let offset_bytes = self.offset_bytes;
        let varint_outcome = self.read_uvarint()?;
        if varint_outcome == VarintOutcome::EndBeforeStart {
            return Ok(None);
        }
        self.finish_header_varint(varint_outcome, offset_bytes)
            .map(Some)
    }

    fn read_header_varint(&mut self) -> Result<u32, ContainerError> {
        let offset_bytes = self.offset_bytes;
        let varint_outcome = self.read_uvarint()?;
        self.finish_header_varint(varint_outcome, offset_bytes)
    }

    fn read_uvarint(&mut self) -> Result<VarintOutcome, ContainerError> {
        read_uvarint32(&mut self.reader).map_err(|source| ContainerError::InputUnreadable {
            offset_bytes: self.offset_bytes,
            source,
        })
    }

    fn finish_header_varint(
        &mut self,
        varint_outcome: VarintOutcome,
        offset_bytes: u64,
    ) -> Result<u32, ContainerError> {
        match varint_outcome {
            VarintOutcome::Value { value, size_bytes } => {
                self.offset_bytes += size_bytes;
                Ok(value)
            }
            VarintOutcome::EndBeforeStart | VarintOutcome::EndInside => {
                Err(ContainerError::ReadPastEnd {
                    offset_bytes,
                    part: InputPart::FrameHeader,
                })
            }
            VarintOutcome::TooLong => Err(ContainerError::InvalidVarint { offset_bytes }),
        }
    }

    fn skip_bytes(&mut self, size_bytes: usize) -> Result<(), ContainerError> {
        let expected_size_bytes = size_bytes as u64;
        let skipped_size_bytes = std::io::copy(
            &mut (&mut self.reader).take(expected_size_bytes),
            &mut std::io::sink(),
        )
        .map_err(|source| ContainerError::InputUnreadable {
            offset_bytes: self.offset_bytes,
            source,
        })?;
        if skipped_size_bytes < expected_size_bytes {
            return Err(ContainerError::ReadPastEnd {
                offset_bytes: self.offset_bytes + skipped_size_bytes,
                part: InputPart::FrameBody,
            });
        }
        self.offset_bytes += expected_size_bytes;
        Ok(())
    }

    fn body_read_error(&self, source: std::io::Error) -> ContainerError {
        if source.kind() == std::io::ErrorKind::UnexpectedEof {
            ContainerError::ReadPastEnd {
                offset_bytes: self.offset_bytes,
                part: InputPart::FrameBody,
            }
        } else {
            ContainerError::InputUnreadable {
                offset_bytes: self.offset_bytes,
                source,
            }
        }
    }
}

impl<R: Read + Seek> FrameReader<R> {
    /// Clears the error and end state, including any `Stop` seen before the new offset.
    pub fn resume_at(&mut self, offset_bytes: u64) -> Result<(), ContainerError> {
        self.reposition(offset_bytes)?;
        self.pending_frame = None;
        self.last_body = None;
        self.state = ReadState::Reading {
            has_seen_stop: false,
        };
        Ok(())
    }

    /// The first call scans every frame header; later calls use the cached index.
    /// Restores the current frame and pending body. An unreadable frame ends the index.
    pub fn full_packet_index(&mut self) -> Result<&FullPacketIndex, ContainerError> {
        let index = match self.full_packets.take() {
            Some(index) => index,
            None => self.scan_full_packets()?,
        };
        Ok(self.full_packets.insert(index))
    }

    fn scan_full_packets(&mut self) -> Result<FullPacketIndex, ContainerError> {
        let offset_bytes = self.offset_bytes;
        let pending_frame = self.pending_frame;
        let last_body = self.last_body;
        let state = self.state;
        self.resume_at(PREAMBLE_SIZE_BYTES)?;
        let mut index = FullPacketIndex::default();
        while let Ok(Some(frame)) = self.next_frame() {
            index.record(&frame);
            if self.seek_past_body(frame).is_err() {
                break;
            }
        }
        self.reposition(offset_bytes)?;
        self.pending_frame = pending_frame;
        self.last_body = last_body;
        self.state = state;
        Ok(index)
    }

    fn seek_past_body(&mut self, frame: Frame) -> std::io::Result<()> {
        self.pending_frame = None;
        let size_bytes = i64::try_from(frame.encoded_size_bytes).map_err(std::io::Error::other)?;
        self.reader.seek_relative(size_bytes)?;
        self.offset_bytes += frame.encoded_size_bytes as u64;
        Ok(())
    }

    fn reposition(&mut self, offset_bytes: u64) -> Result<(), ContainerError> {
        let seek_result = self
            .reader
            .seek(SeekFrom::Start(offset_bytes))
            .map(|_| ())
            .map_err(|source| ContainerError::InputUnreadable {
                offset_bytes,
                source,
            });
        self.offset_bytes = offset_bytes;
        self.fail_on_error(seek_result)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReadState {
    Reading { has_seen_stop: bool },
    Ended(DemoEnd),
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BodyBuffer {
    Encoded,
    Decoded,
}
