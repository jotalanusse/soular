use std::fs::File;
use std::io::{BufReader, Read, Seek};
use std::ops::ControlFlow;
use std::path::Path;

use soular_container::{ContainerLimits, FrameReader, PREAMBLE_SIZE_BYTES};

use crate::entities::{EntityReader, EntityReaderOptions};
use crate::events::{EventReader, MessageSelection};
use crate::messages::{MessageReader, MessageSource};
use crate::tables::{StringTableOptions, StringTableReader};
use crate::{DemoError, DemoInfo};

const BYTES_PER_MEBIBYTE: usize = 1 << 20;
const READ_BUFFER_SIZE_BYTES: usize = BYTES_PER_MEBIBYTE;

/// Reads demo info up front; readers start at the first frame.
/// Rejects versions whose protos have not been imported into `stores/definitions/`.
/// String-table limits are set with [`StringTableOptions`](crate::tables::StringTableOptions),
/// for the entity reader inside [`EntityReaderOptions`](crate::entities::EntityReaderOptions).
///
/// ```no_run
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// use soular_demo::Demo;
/// use soular_demo::entities::EntityOptions;
/// use soular_demo::events::{Event, MessageSelection};
/// use soular_demo::ids::{EntityIndex, GameTick};
/// use soular_demo::messages::MessageSource;
/// use soular_demo::protos::with_proto_set;
///
/// let demo = Demo::open("match.dem")?;
/// let proto_set = demo.info().proto_set;
/// let mut reader = demo
///     .into_entity_reader(EntityOptions::default())
///     .with_events(MessageSelection::new(["CCitadelUserMsg_HeroKilled"])?);
/// reader.source_mut().seek(GameTick(20_000))?;
/// while let Some(timed) = reader.next_event()? {
///     let Event::Message { message, .. } = timed.event else {
///         continue;
///     };
///     let victim_entity_index = with_proto_set!(proto_set, protos => {
///         let Ok(protos::Message::CCitadelUserMsgHeroKilled(kill)) =
///             protos::Message::try_from(message)
///         else {
///             continue;
///         };
///         kill.entindex_victim
///     });
///     let victim = victim_entity_index
///         .and_then(EntityIndex::from_signed)
///         .and_then(|entity_index| reader.source().entities()?.get(entity_index));
///     let _ = victim;
/// }
/// # Ok(())
/// # }
/// ```
#[derive(Debug)]
pub struct Demo<R> {
    frame_reader: FrameReader<R>,
    info: DemoInfo,
}

impl Demo<BufReader<File>> {
    /// Opens a raw demo or a Zstandard archive as a seekable demo.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, DemoError> {
        Self::open_with_progress(path, |_, _| ControlFlow::Continue(()))
    }

    /// Reports decoded and total bytes during decompression. Return `Break` to cancel.
    pub fn open_with_progress(
        path: impl AsRef<Path>,
        progress: impl FnMut(u64, u64) -> ControlFlow<()>,
    ) -> Result<Self, DemoError> {
        let path = path.as_ref();
        let file = soular_replay_file::open_with_progress(path, progress).map_err(|source| {
            DemoError::DemoUnreadable {
                path: path.to_path_buf(),
                source,
            }
        })?;
        Self::from_file(file)
    }

    /// Reads an open, uncompressed demo positioned at its first byte.
    pub fn from_file(file: File) -> Result<Self, DemoError> {
        Self::new(BufReader::with_capacity(READ_BUFFER_SIZE_BYTES, file))
    }
}

impl<R: Read + Seek> Demo<R> {
    /// Reads metadata from seekable, uncompressed demo bytes using the default container limits.
    pub fn new(input: R) -> Result<Self, DemoError> {
        Self::with_limits(input, ContainerLimits::default())
    }

    /// Reads metadata with caller-supplied limits on the demo container.
    pub fn with_limits(input: R, limits: ContainerLimits) -> Result<Self, DemoError> {
        let mut frame_reader = FrameReader::with_limits(input, limits)?;
        let info = DemoInfo::read(&mut frame_reader)?;
        frame_reader.resume_at(PREAMBLE_SIZE_BYTES)?;
        Ok(Self { frame_reader, info })
    }

    /// The metadata loaded when opening this demo. No further reads are needed.
    pub fn info(&self) -> &DemoInfo {
        &self.info
    }

    /// Starts at the first container frame, immediately after the preamble.
    pub fn into_frame_reader(self) -> FrameReader<R> {
        self.frame_reader
    }

    /// Starts a packet message scan without maintaining string tables or entities.
    pub fn into_message_reader(self) -> MessageReader<R> {
        MessageReader::with_proto_set(
            self.frame_reader,
            self.info.game_version,
            self.info.proto_set,
            self.info.server_start_tick,
        )
    }

    /// Starts a message scan that applies string table changes as they arrive.
    pub fn into_string_table_reader(self, options: StringTableOptions) -> StringTableReader<R> {
        StringTableReader::from_message_reader(self.into_message_reader(), options)
    }

    /// Takes an [`EntityOptions`](crate::entities::EntityOptions) for default string-table settings.
    pub fn into_entity_reader(self, options: impl Into<EntityReaderOptions>) -> EntityReader<R> {
        let options = options.into();
        EntityReader::from_string_table_reader(
            self.into_string_table_reader(options.string_tables),
            options.entities,
        )
    }

    /// Decodes the selected events with default string table limits. For entity lookups, call [`MessageSource::with_events`] on an [`EntityReader`].
    pub fn into_event_reader(
        self,
        selection: MessageSelection,
    ) -> EventReader<StringTableReader<R>> {
        self.into_string_table_reader(StringTableOptions::default())
            .with_events(selection)
    }
}
