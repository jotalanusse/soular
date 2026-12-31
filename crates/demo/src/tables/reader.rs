use std::io::{Read, Seek};

use soular_container::{CommandKind, FrameReader};
use soular_ids::{GameTick, Tick};
use soular_protos::{CDemoFullPacket, ProtoSet};
use soular_string_tables::{
    RowChange, StringTableLimits, StringTableMessage, StringTableSnapshot, StringTables,
};

use crate::DemoError;
use crate::decode::decode_frame;
use crate::messages::{DemoMessage, LegacyEventList, MessageHeader, MessageReader, MessageSource};

/// State reflects the last returned message. A table error poisons later table
/// messages until a seek; other messages still pass through. Input errors poison all reads until a seek.
/// A seek starts from the tables of the signon, so an error before the first game tick, in the
/// input or in a table message, cannot be recovered: every later seek fails with
/// [`DemoError::SignonTablesUnreadable`].
///
/// ```no_run
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// use soular_demo::Demo;
///
/// use soular_demo::tables::StringTableOptions;
///
/// let mut reader = Demo::open("match.dem")?.into_string_table_reader(StringTableOptions::default());
/// while reader.next_header()?.is_some() {
///     let changes = reader.string_tables().modifier_changes(reader.row_changes())?;
///     for change in changes {
///         println!("{change:?}");
///     }
/// }
/// # Ok(())
/// # }
/// ```
/// The settings of a [`StringTableReader`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct StringTableOptions {
    pub limits: StringTableLimits,
}

#[derive(Debug)]
pub struct StringTableReader<R> {
    message_reader: MessageReader<R>,
    string_tables: StringTables,
    signon_tables: SignonTables,
    was_last_message_a_table_message: bool,
}

impl<R: Read> StringTableReader<R> {
    /// Requires `frame_reader` at the first frame; see [`MessageReader::new`].
    pub fn new(frame_reader: FrameReader<R>) -> Result<Self, DemoError> {
        Ok(Self::from_message_reader(
            MessageReader::new(frame_reader)?,
            StringTableOptions::default(),
        ))
    }

    pub fn from_message_reader(
        message_reader: MessageReader<R>,
        options: StringTableOptions,
    ) -> Self {
        Self {
            string_tables: StringTables::with_limits(message_reader.proto_set(), options.limits),
            message_reader,
            signon_tables: SignonTables::Unread,
            was_last_message_a_table_message: false,
        }
    }

    pub fn frame_reader(&self) -> &FrameReader<R> {
        self.message_reader.frame_reader()
    }

    pub fn message_reader(&self) -> &MessageReader<R> {
        &self.message_reader
    }

    pub(crate) fn into_message_reader(self) -> MessageReader<R> {
        self.message_reader
    }

    pub fn string_tables(&self) -> &StringTables {
        &self.string_tables
    }

    /// Empty when the last returned message was not a table message.
    pub fn row_changes(&self) -> &[RowChange] {
        if self.was_last_message_a_table_message {
            self.string_tables.changes()
        } else {
            &[]
        }
    }

    pub fn next_message(&mut self) -> Result<Option<DemoMessage<'_>>, DemoError> {
        let Some(message) = self.message_reader.next_message()? else {
            self.was_last_message_a_table_message = false;
            return Ok(None);
        };
        keep_signon_tables(&mut self.signon_tables, &self.string_tables, message.tick);
        let table_message = StringTableMessage::from_message_id(message.message_id);
        self.was_last_message_a_table_message = table_message.is_some();
        if let Some(table_message) = table_message {
            apply_table_message(
                &mut self.string_tables,
                table_message,
                message.body,
                message.tick,
            )
            .inspect_err(|_| fail_signon_tables(&mut self.signon_tables))?;
        }
        Ok(Some(message))
    }

    pub fn next_header(&mut self) -> Result<Option<MessageHeader>, DemoError> {
        let Some(header) = self.message_reader.next_header()? else {
            self.was_last_message_a_table_message = false;
            return Ok(None);
        };
        self.apply_header(header)?;
        Ok(Some(header))
    }

    pub fn next_header_up_to(
        &mut self,
        last_tick: Tick,
    ) -> Result<Option<MessageHeader>, DemoError> {
        let Some(header) = self.message_reader.next_header_up_to(last_tick)? else {
            self.was_last_message_a_table_message = false;
            return Ok(None);
        };
        self.apply_header(header)?;
        Ok(Some(header))
    }

    pub fn read_body(&mut self) -> Result<&[u8], DemoError> {
        self.message_reader.read_body()
    }

    pub(crate) fn fail_on_error<T>(
        &mut self,
        result: Result<T, DemoError>,
    ) -> Result<T, DemoError> {
        self.message_reader.fail_on_error(result)
    }

    fn apply_header(&mut self, header: MessageHeader) -> Result<(), DemoError> {
        keep_signon_tables(&mut self.signon_tables, &self.string_tables, header.tick);
        let table_message = StringTableMessage::from_message_id(header.message_id);
        self.was_last_message_a_table_message = table_message.is_some();
        if let Some(table_message) = table_message {
            let body = self.message_reader.read_body()?;
            apply_table_message(&mut self.string_tables, table_message, body, header.tick)
                .inspect_err(|_| fail_signon_tables(&mut self.signon_tables))?;
        }
        Ok(())
    }
}

impl<R: Read + Seek> StringTableReader<R> {
    /// Moves to the end of `tick` and clears row changes. Full packets contain only changed
    /// tables, so restoration applies each preceding snapshot to the initial tables.
    /// A seek that fails leaves the reader failed until a later seek succeeds.
    pub fn seek(&mut self, tick: GameTick) -> Result<(), DemoError> {
        let result = self
            .restore_at(tick)
            .and_then(|_| self.read_to_end_of(tick));
        self.was_last_message_a_table_message = false;
        self.fail_on_error(result)
    }

    pub(crate) fn restore_at(&mut self, tick: GameTick) -> Result<RestoredFullPacket, DemoError> {
        let mut string_tables = self.learn_signon_tables()?;
        let positions = self.message_reader.full_packets_up_to(tick)?;
        let mut restored = RestoredFullPacket {
            tick: Tick::Game(tick),
            packet_data: Vec::new(),
        };
        for (index, position) in positions.iter().enumerate() {
            let full_packet_tick = Tick::Game(position.tick);
            let body = self.message_reader.resume_at_full_packet(*position)?;
            let full_packet = FullPacket::decode(body, full_packet_tick)?;
            if let Some(snapshot) = &full_packet.string_table_snapshot {
                string_tables
                    .restore(snapshot)
                    .map_err(|source| DemoError::StringTable {
                        tick: full_packet_tick,
                        source,
                    })?;
            }
            if index + 1 == positions.len() {
                restored = RestoredFullPacket {
                    tick: full_packet_tick,
                    packet_data: full_packet.packet_data,
                };
            }
        }
        self.string_tables = string_tables;
        self.was_last_message_a_table_message = false;
        Ok(restored)
    }

    fn learn_signon_tables(&mut self) -> Result<StringTables, DemoError> {
        loop {
            match &self.signon_tables {
                SignonTables::Kept(string_tables) => return Ok(string_tables.clone()),
                SignonTables::Failed => {
                    return Err(DemoError::SignonTablesUnreadable { source: None });
                }
                SignonTables::Unread => {}
            }
            match self.next_header() {
                Ok(Some(_)) => {}
                Ok(None) => return Err(DemoError::NoSignonTables),
                Err(error) => {
                    return Err(DemoError::SignonTablesUnreadable {
                        source: error.into_cause(),
                    });
                }
            }
        }
    }
}

impl<R: Read> MessageSource for StringTableReader<R> {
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
        self.message_reader().proto_set()
    }

    #[inline]
    fn legacy_event_list(&self) -> &LegacyEventList {
        self.message_reader().legacy_event_list()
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

#[derive(Debug)]
pub(crate) struct RestoredFullPacket {
    pub(crate) tick: Tick,
    pub(crate) packet_data: Vec<u8>,
}

#[derive(Debug)]
enum SignonTables {
    Unread,
    Kept(StringTables),
    Failed,
}

struct FullPacket {
    string_table_snapshot: Option<StringTableSnapshot>,
    packet_data: Vec<u8>,
}

impl FullPacket {
    fn decode(body: &[u8], tick: Tick) -> Result<Self, DemoError> {
        let full_packet: CDemoFullPacket = decode_frame(CommandKind::FullPacket, tick, body)?;
        Ok(Self {
            string_table_snapshot: full_packet.string_table.map(StringTableSnapshot::from),
            packet_data: full_packet
                .packet
                .and_then(|packet| packet.data)
                .unwrap_or_default(),
        })
    }
}

#[inline]
fn keep_signon_tables(signon_tables: &mut SignonTables, string_tables: &StringTables, tick: Tick) {
    if matches!(signon_tables, SignonTables::Unread) && matches!(tick, Tick::Game(_)) {
        save_signon_tables(signon_tables, string_tables);
    }
}

#[cold]
#[inline(never)]
fn save_signon_tables(signon_tables: &mut SignonTables, string_tables: &StringTables) {
    *signon_tables = SignonTables::Kept(string_tables.clone());
}

#[cold]
fn fail_signon_tables(signon_tables: &mut SignonTables) {
    if matches!(signon_tables, SignonTables::Unread) {
        *signon_tables = SignonTables::Failed;
    }
}

#[inline]
fn apply_table_message(
    string_tables: &mut StringTables,
    table_message: StringTableMessage,
    body: &[u8],
    tick: Tick,
) -> Result<(), DemoError> {
    string_tables
        .apply(table_message, body)
        .map_err(|source| DemoError::StringTable { tick, source })
}
