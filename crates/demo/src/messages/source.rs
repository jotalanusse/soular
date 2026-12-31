use std::io::{Read, Seek};

use soular_container::FrameReader;
use soular_ids::{GameTick, Tick};
use soular_protos::ProtoSet;

use crate::DemoError;
use crate::events::{EventReader, MessageSelection};
use crate::messages::{DemoMessage, LegacyEventList, MessageHeader};

pub trait MessageSource {
    type Input: Read;

    fn frame_reader(&self) -> &FrameReader<Self::Input>;

    fn proto_set(&self) -> ProtoSet;

    fn legacy_event_list(&self) -> &LegacyEventList;

    fn next_message(&mut self) -> Result<Option<DemoMessage<'_>>, DemoError>;

    /// Defers copying the body until `read_body` is called.
    fn next_header(&mut self) -> Result<Option<MessageHeader>, DemoError>;

    /// Stops before the first packet after `last_tick`, leaving that packet pending.
    fn next_header_up_to(&mut self, last_tick: Tick) -> Result<Option<MessageHeader>, DemoError>;

    /// May be called repeatedly for the last returned header.
    fn read_body(&mut self) -> Result<&[u8], DemoError>;

    /// Moves to the end of `tick`; the next message comes from a later packet.
    /// A seek that fails leaves the reader failed until a later seek succeeds.
    fn seek(&mut self, tick: GameTick) -> Result<(), DemoError>
    where
        Self::Input: Seek;

    fn read_to_end_of(&mut self, tick: GameTick) -> Result<(), DemoError> {
        while self.next_header_up_to(Tick::Game(tick))?.is_some() {}
        Ok(())
    }

    fn with_events(self, selection: MessageSelection) -> EventReader<Self>
    where
        Self: Sized,
    {
        EventReader::new(self, selection)
    }
}
