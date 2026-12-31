use std::io::{Read, Seek};
use std::ops::Range;

use soular_container::{CommandKind, Frame, FrameReader, FullPacketPosition};
use soular_ids::{GameTick, GameVersion, MessageId, Tick};
use soular_protos::{LEGACY_GAME_EVENT_LIST_MESSAGE_ID, ProtoSet};

use crate::DemoError;
use crate::info::{header_proto_set, read_file_header};
use crate::messages::MessageSource;
use crate::messages::packet::{
    HeaderPosition, PacketMessageReader, has_message, packet_data_range, read_body, read_header,
    read_header_and_body,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DemoMessage<'bytes> {
    pub tick: Tick,
    pub command_kind: CommandKind,
    pub message_id: MessageId,
    pub body: &'bytes [u8],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MessageHeader {
    pub tick: Tick,
    pub command_kind: CommandKind,
    pub message_id: MessageId,
    pub size_bytes: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SchemaFrames {
    pub send_tables: Option<Vec<u8>>,
    pub class_info: Option<Vec<u8>>,
    pub schema_frame_count: usize,
}

/// Caches signon lists so decoders can restore legacy names after a seek.
/// Lists sent after signon reach decoders only as messages.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LegacyEventList {
    pub body: Option<Vec<u8>>,
    pub list_count: usize,
}

/// Skips full packets, which are snapshots of earlier state. Header-only reads defer body copies.
/// Rejects headers without an imported game version. Input errors poison reads until
/// a seek; `NoPendingBody` is a usage error and does not poison the reader.
///
/// ```no_run
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// use soular_demo::Demo;
/// use soular_demo::protos::SERVER_INFO_MESSAGE_ID;
///
/// let mut reader = Demo::open("match.dem")?.into_message_reader();
/// while let Some(header) = reader.next_header()? {
///     if header.message_id == SERVER_INFO_MESSAGE_ID {
///         let description = reader.proto_set().describe_message(header.message_id);
///         let size_bytes = reader.read_body()?.len();
///         if let Some(description) = description {
///             println!("{}: {size_bytes} bytes", description.value_name);
///         }
///     }
/// }
/// # Ok(())
/// # }
/// ```
#[derive(Debug)]
pub struct MessageReader<R> {
    frame_reader: FrameReader<R>,
    packet_data_range: Range<usize>,
    position_bits: usize,
    tick: Tick,
    command_kind: CommandKind,
    unaligned_body: Vec<u8>,
    pending_header: Option<HeaderPosition>,
    schema_frames: SchemaFrames,
    legacy_event_list: LegacyEventList,
    game_version: GameVersion,
    server_start_tick: Option<GameTick>,
    proto_set: ProtoSet,
    held_packet: Option<Frame>,
    has_passed_signon: bool,
    has_failed: bool,
}

impl<R: Read> MessageReader<R> {
    /// Requires `frame_reader` at the first frame, a file header with an imported game version.
    pub fn new(mut frame_reader: FrameReader<R>) -> Result<Self, DemoError> {
        let header = read_file_header(&mut frame_reader)?;
        let (game_version, proto_set) = header_proto_set(&header)?;
        Ok(Self::with_proto_set(
            frame_reader,
            game_version,
            proto_set,
            header.server_start_tick.and_then(GameTick::from_signed),
        ))
    }

    pub(crate) fn with_proto_set(
        frame_reader: FrameReader<R>,
        game_version: GameVersion,
        proto_set: ProtoSet,
        server_start_tick: Option<GameTick>,
    ) -> Self {
        Self {
            frame_reader,
            packet_data_range: 0..0,
            position_bits: 0,
            tick: Tick::Signon,
            command_kind: CommandKind::SignonPacket,
            unaligned_body: Vec::new(),
            pending_header: None,
            schema_frames: SchemaFrames::default(),
            legacy_event_list: LegacyEventList::default(),
            game_version,
            server_start_tick,
            proto_set,
            held_packet: None,
            has_passed_signon: false,
            has_failed: false,
        }
    }

    pub fn frame_reader(&self) -> &FrameReader<R> {
        &self.frame_reader
    }

    pub fn game_version(&self) -> GameVersion {
        self.game_version
    }

    pub fn server_start_tick(&self) -> Option<GameTick> {
        self.server_start_tick
    }

    #[inline]
    pub fn proto_set(&self) -> ProtoSet {
        self.proto_set
    }

    pub fn schema_frames(&self) -> &SchemaFrames {
        &self.schema_frames
    }

    pub fn legacy_event_list(&self) -> &LegacyEventList {
        &self.legacy_event_list
    }

    /// Reads the next message with its body, copying a body that is not byte-aligned. A reader that needs few bodies calls `next_header` and `read_body` only for the messages it wants.
    pub fn next_message(&mut self) -> Result<Option<DemoMessage<'_>>, DemoError> {
        if self.has_failed {
            return Err(DemoError::AfterError);
        }
        if !self.load_packet_with_messages(None)? {
            return Ok(None);
        }
        let tick = self.tick;
        let has_failed = &mut self.has_failed;
        let (header, body) = read_header_and_body(
            packet_data(&self.frame_reader, &self.packet_data_range),
            &mut self.position_bits,
            &mut self.unaligned_body,
        )
        .map_err(|source| {
            *has_failed = true;
            DemoError::InvalidMessageList { tick, source }
        })?;
        self.pending_header = Some(header);
        Ok(Some(DemoMessage {
            tick,
            command_kind: self.command_kind,
            message_id: header.message_id,
            body,
        }))
    }

    /// Advances to the next header and discards any unread body from the previous message.
    #[inline]
    pub fn next_header(&mut self) -> Result<Option<MessageHeader>, DemoError> {
        self.next_header_bounded(None)
    }

    /// Stops before the first packet after `last_tick`. A later call can resume at that packet.
    pub fn next_header_up_to(
        &mut self,
        last_tick: Tick,
    ) -> Result<Option<MessageHeader>, DemoError> {
        self.next_header_bounded(Some(last_tick))
    }

    /// Borrows the most recent message body. Calling this before a header fails with [`DemoError::NoPendingBody`].
    pub fn read_body(&mut self) -> Result<&[u8], DemoError> {
        if self.has_failed || self.frame_reader.has_failed() {
            return Err(DemoError::AfterError);
        }
        let Some(header) = self.pending_header else {
            return Err(DemoError::NoPendingBody);
        };
        let tick = self.tick;
        let has_failed = &mut self.has_failed;
        read_body(
            packet_data(&self.frame_reader, &self.packet_data_range),
            header,
            &mut self.unaligned_body,
        )
        .map_err(|source| {
            *has_failed = true;
            DemoError::InvalidMessageList { tick, source }
        })
    }

    pub(crate) fn fail_on_error<T>(
        &mut self,
        result: Result<T, DemoError>,
    ) -> Result<T, DemoError> {
        if result.is_err() {
            self.has_failed = true;
        }
        result
    }

    #[inline]
    fn next_header_bounded(
        &mut self,
        last_tick: Option<Tick>,
    ) -> Result<Option<MessageHeader>, DemoError> {
        if self.has_failed {
            return Err(DemoError::AfterError);
        }
        if !self.load_packet_with_messages(last_tick)? {
            return Ok(None);
        }
        let tick = self.tick;
        let has_failed = &mut self.has_failed;
        let header = read_header(
            packet_data(&self.frame_reader, &self.packet_data_range),
            &mut self.position_bits,
        )
        .map_err(|source| {
            *has_failed = true;
            DemoError::InvalidMessageList { tick, source }
        })?;
        self.pending_header = Some(header);
        Ok(Some(MessageHeader {
            tick,
            command_kind: self.command_kind,
            message_id: header.message_id,
            size_bytes: header.size_bytes,
        }))
    }

    fn load_packet_with_messages(&mut self, last_tick: Option<Tick>) -> Result<bool, DemoError> {
        self.pending_header = None;
        while !has_message(
            packet_data(&self.frame_reader, &self.packet_data_range),
            self.position_bits,
        ) {
            if !self.load_next_packet(last_tick)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn load_next_packet(&mut self, last_tick: Option<Tick>) -> Result<bool, DemoError> {
        if let Some(frame) = self.held_packet {
            if last_tick.is_some_and(|last_tick| frame.tick > last_tick) {
                return Ok(false);
            }
            self.held_packet = None;
            return self.load_packet(frame);
        }
        while let Some(frame) = self.frame_reader.next_frame()? {
            match frame.kind {
                CommandKind::Packet | CommandKind::SignonPacket => {}
                CommandKind::SendTables => {
                    self.schema_frames.send_tables = Some(self.frame_reader.read_body()?.to_vec());
                    self.schema_frames.schema_frame_count += 1;
                    continue;
                }
                CommandKind::ClassInfo => {
                    self.schema_frames.class_info = Some(self.frame_reader.read_body()?.to_vec());
                    self.schema_frames.schema_frame_count += 1;
                    continue;
                }
                CommandKind::FileHeader
                | CommandKind::Stop
                | CommandKind::FileInfo
                | CommandKind::SyncTick
                | CommandKind::StringTables
                | CommandKind::ConsoleCommand
                | CommandKind::CustomData
                | CommandKind::CustomDataCallbacks
                | CommandKind::UserCommand
                | CommandKind::FullPacket
                | CommandKind::SaveGame
                | CommandKind::SpawnGroups
                | CommandKind::AnimationData
                | CommandKind::AnimationHeader
                | CommandKind::Recovery
                | CommandKind::Unknown(_) => continue,
            }
            if last_tick.is_some_and(|last_tick| frame.tick > last_tick) {
                self.held_packet = Some(frame);
                return Ok(false);
            }
            return self.load_packet(frame);
        }
        Ok(false)
    }

    fn load_packet(&mut self, frame: Frame) -> Result<bool, DemoError> {
        let body = self.frame_reader.read_body()?;
        let Some(packet_data_range) = packet_data_range(body) else {
            self.has_failed = true;
            return Err(DemoError::InvalidPacketFrame {
                kind: frame.kind,
                tick: frame.tick,
            });
        };
        self.packet_data_range = packet_data_range;
        self.position_bits = 0;
        self.tick = frame.tick;
        self.command_kind = frame.kind;
        if frame.tick == Tick::Signon {
            keep_legacy_event_list(
                &mut self.legacy_event_list,
                packet_data(&self.frame_reader, &self.packet_data_range),
            );
        } else {
            self.has_passed_signon = true;
        }
        Ok(true)
    }
}

impl<R: Read + Seek> MessageReader<R> {
    /// Moves to the end of `tick`; the next message comes from a later packet.
    /// Indexes full packets on first use and learns signon first if needed. Clears the pending body.
    /// A seek that fails leaves the reader failed until a later seek succeeds.
    pub fn seek(&mut self, tick: GameTick) -> Result<(), DemoError> {
        let result = self.move_to_end_of(tick);
        self.fail_on_error(result)
    }

    fn move_to_end_of(&mut self, tick: GameTick) -> Result<(), DemoError> {
        if !self.has_passed_signon && !self.has_failed {
            while self.next_header_up_to(Tick::Signon)?.is_some() {}
            self.has_passed_signon = true;
        }
        let position = self.full_packet_at_or_before(tick)?;
        self.resume_at_full_packet(position)?;
        self.read_to_end_of(tick)?;
        Ok(())
    }

    pub(crate) fn full_packet_at_or_before(
        &mut self,
        tick: GameTick,
    ) -> Result<FullPacketPosition, DemoError> {
        self.frame_reader
            .full_packet_index()?
            .last_at_or_before(tick)
            .ok_or(DemoError::NoFullPacketAtOrBefore { tick })
    }

    pub(crate) fn full_packets_up_to(
        &mut self,
        tick: GameTick,
    ) -> Result<Vec<FullPacketPosition>, DemoError> {
        let positions: Vec<FullPacketPosition> = self
            .frame_reader
            .full_packet_index()?
            .positions()
            .iter()
            .filter(|position| position.tick <= tick)
            .copied()
            .collect();
        if positions.is_empty() {
            return Err(DemoError::NoFullPacketAtOrBefore { tick });
        }
        Ok(positions)
    }

    pub(crate) fn resume_at_full_packet(
        &mut self,
        position: FullPacketPosition,
    ) -> Result<&[u8], DemoError> {
        self.frame_reader.resume_at(position.offset_bytes)?;
        self.packet_data_range = 0..0;
        self.position_bits = 0;
        self.pending_header = None;
        self.held_packet = None;
        self.has_failed = false;
        let frame =
            self.frame_reader
                .next_frame()?
                .ok_or(DemoError::InvalidFullPacketPosition {
                    offset_bytes: position.offset_bytes,
                })?;
        if frame.kind != CommandKind::FullPacket {
            return Err(DemoError::InvalidFullPacketPosition {
                offset_bytes: position.offset_bytes,
            });
        }
        self.tick = frame.tick;
        Ok(self.frame_reader.read_body()?)
    }
}

impl<R: Read> MessageSource for MessageReader<R> {
    type Input = R;

    #[inline]
    fn next_message(&mut self) -> Result<Option<DemoMessage<'_>>, DemoError> {
        self.next_message()
    }

    fn seek(&mut self, tick: GameTick) -> Result<(), DemoError>
    where
        R: Seek,
    {
        self.seek(tick)
    }

    #[inline]
    fn frame_reader(&self) -> &FrameReader<R> {
        self.frame_reader()
    }

    #[inline]
    fn proto_set(&self) -> ProtoSet {
        self.proto_set()
    }

    #[inline]
    fn legacy_event_list(&self) -> &LegacyEventList {
        self.legacy_event_list()
    }

    #[inline]
    fn next_header(&mut self) -> Result<Option<MessageHeader>, DemoError> {
        self.next_header()
    }

    #[inline]
    fn next_header_up_to(&mut self, last_tick: Tick) -> Result<Option<MessageHeader>, DemoError> {
        self.next_header_up_to(last_tick)
    }

    #[inline]
    fn read_body(&mut self) -> Result<&[u8], DemoError> {
        self.read_body()
    }
}

#[cold]
fn keep_legacy_event_list(legacy_event_list: &mut LegacyEventList, packet_data: &[u8]) {
    let mut packet_message_reader = PacketMessageReader::new(packet_data, Tick::Signon);
    while let Ok(Some(message)) = packet_message_reader.next_message() {
        if message.message_id == LEGACY_GAME_EVENT_LIST_MESSAGE_ID {
            legacy_event_list.body = Some(message.body.to_vec());
            legacy_event_list.list_count += 1;
        }
    }
}

fn packet_data<'bytes, R: Read>(
    frame_reader: &'bytes FrameReader<R>,
    packet_data_range: &Range<usize>,
) -> &'bytes [u8] {
    frame_reader
        .body()
        .and_then(|body| body.get(packet_data_range.clone()))
        .unwrap_or_default()
}
