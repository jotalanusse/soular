use std::io::Seek;

use soular_ids::GameTick;
use soular_protos::{LEGACY_GAME_EVENT_LIST_MESSAGE_ID, LEGACY_GAME_EVENT_MESSAGE_ID, ProtoSet};

use crate::DemoError;
use crate::events::{EventDecoder, MessageSelection, TimedEvent};
use crate::messages::{MessageHeader, MessageSource};

/// The source state is at the last returned event, so the entities of an
/// [`EntityReader`](crate::entities::EntityReader) source are those the event saw.
///
/// ```no_run
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// use soular_demo::Demo;
/// use soular_demo::entities::EntityOptions;
/// use soular_demo::events::MessageSelection;
/// use soular_demo::messages::MessageSource;
///
/// let mut reader = Demo::open("match.dem")?
///     .into_entity_reader(EntityOptions::default())
///     .with_events(MessageSelection::new(["CCitadelUserMsg_HeroKilled"])?);
/// while let Some(timed) = reader.next_event()? {
///     let entity_count = reader
///         .source()
///         .entities()
///         .map_or(0, |entities| entities.iter().count());
///     println!("{:?} with {entity_count} entities", timed.tick);
/// }
/// # Ok(())
/// # }
/// ```
#[derive(Debug)]
pub struct EventReader<S> {
    source: S,
    decoder: EventDecoder,
}

impl<S: MessageSource> EventReader<S> {
    pub(crate) fn new(source: S, selection: MessageSelection) -> Self {
        Self {
            source,
            decoder: EventDecoder::new(selection),
        }
    }

    /// The source as of the last event, including any decoded string tables or entities.
    pub fn source(&self) -> &S {
        &self.source
    }

    /// Mutable access to the underlying reader. Advancing it directly skips events.
    pub fn source_mut(&mut self) -> &mut S {
        &mut self.source
    }

    /// The next event comes after `tick`.
    pub fn seek(&mut self, tick: GameTick) -> Result<(), DemoError>
    where
        S::Input: Seek,
    {
        self.source.seek(tick)
    }

    /// Reads through the next selected event, or yields `None` at the end of the demo.
    pub fn next_event(&mut self) -> Result<Option<TimedEvent>, DemoError> {
        loop {
            match self.source.next_header() {
                Ok(Some(ref header))
                    if !self
                        .decoder
                        .needs_body(self.source.proto_set(), header.message_id) => {}
                Ok(Some(header)) => {
                    if let Some(event) = self.decode_timed_event(self.source.proto_set(), header)? {
                        return Ok(Some(event));
                    }
                }
                Ok(None) => return Ok(None),
                Err(error) => return Err(error),
            }
        }
    }

    #[inline(never)]
    fn decode_timed_event(
        &mut self,
        proto_set: ProtoSet,
        header: MessageHeader,
    ) -> Result<Option<TimedEvent>, DemoError> {
        if header.message_id == LEGACY_GAME_EVENT_MESSAGE_ID
            || header.message_id == LEGACY_GAME_EVENT_LIST_MESSAGE_ID
        {
            self.decoder
                .learn_legacy_event_list(proto_set, self.source.legacy_event_list())?;
        }
        let body = self.source.read_body()?;
        let event = self.decoder.decode(proto_set, header, body)?;
        Ok(event.map(|event| TimedEvent {
            tick: header.tick,
            event,
        }))
    }
}
