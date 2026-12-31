use std::path::PathBuf;

use soular_bitstream::BitError;
use soular_container::{CommandKind, ContainerError};
use soular_entities::EntityError;
use soular_ids::{GameTick, GameVersion, MessageId, Tick};
use soular_protos::{DecodeError, MessageAssociation, ProtoSet};
use soular_string_tables::StringTableError;

#[derive(Debug, thiserror::Error)]
pub enum DemoError {
    #[error("cannot open {path}")]
    DemoUnreadable {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error(transparent)]
    Container(ContainerError),
    #[error("the first frame is {kind}, not FileHeader")]
    MissingFileHeader { kind: CommandKind },
    #[error("the demo has no frames")]
    NoFrames,
    #[error("game version {game_version} has no imported proto set")]
    UnknownGameVersion { game_version: GameVersion },
    #[error("the file header has no game version")]
    MissingGameVersion,
    #[error("no message id has the type {type_name}")]
    UnknownMessageType { type_name: String },
    #[error(
        "{type_name} has an unqualified {} association at id {message_id} in {}",
        association.as_str(),
        proto_set.name()
    )]
    UnqualifiedMessageType {
        type_name: String,
        message_id: MessageId,
        proto_set: ProtoSet,
        association: MessageAssociation,
    },
    #[error("cannot decode the {kind} frame at tick {tick}")]
    Decode {
        kind: CommandKind,
        tick: Tick,
        source: DecodeError,
    },
    #[error("the {kind} frame at tick {tick} is not a valid CDemoPacket")]
    InvalidPacketFrame { kind: CommandKind, tick: Tick },
    #[error("the frame at byte {offset_bytes} is not a full packet")]
    InvalidFullPacketPosition { offset_bytes: u64 },
    #[error("no full packet at or before tick {tick}")]
    NoFullPacketAtOrBefore { tick: GameTick },
    #[error("the demo ends before its first game tick, so there are no string tables to seek from")]
    NoSignonTables,
    /// An error in the input or in a table message before the first game tick. `source` is
    /// `None` when an earlier call returned the error.
    #[error("an error before the first game tick left no string tables to seek from")]
    SignonTablesUnreadable {
        /// The error that caused it.
        source: Option<Box<DemoError>>,
    },
    #[error("the demo has no entity data to seek in")]
    NoEntities,
    /// An error before the reader built the entity schema at its first entity message. `source`
    /// is `None` when an earlier call returned the error.
    #[error("an error before the entity schema was built left no entities to seek in")]
    EntitiesUnreadable {
        /// The error that caused it.
        source: Option<Box<DemoError>>,
    },
    #[error("entity data at tick {tick} arrived before the schema")]
    MissingSchema { tick: Tick },
    #[error("an earlier error left the reader at an unknown position; seek to read on")]
    AfterError,
    #[error("no message body to read: call next_header first")]
    NoPendingBody,
    #[error("invalid message list in the packet at tick {tick}")]
    InvalidMessageList { tick: Tick, source: BitError },
    #[error("cannot update the entities at tick {tick}")]
    Entity { tick: Tick, source: EntityError },
    #[error("cannot update the string tables at tick {tick}")]
    StringTable {
        tick: Tick,
        source: StringTableError,
    },
    #[error("cannot decode message {message_id} ({}) at tick {tick}", message_name.unwrap_or("no message type"))]
    DecodeMessage {
        message_id: MessageId,
        message_name: Option<&'static str>,
        tick: Tick,
        source: DecodeError,
    },
}

impl DemoError {
    pub(crate) fn into_cause(self) -> Option<Box<Self>> {
        if matches!(self, Self::AfterError) {
            None
        } else {
            Some(Box::new(self))
        }
    }
}

impl From<ContainerError> for DemoError {
    fn from(error: ContainerError) -> Self {
        match error {
            ContainerError::AfterError => Self::AfterError,
            other @ (ContainerError::InputUnreadable { .. }
            | ContainerError::UnsupportedSource1Demo
            | ContainerError::InvalidMagic { .. }
            | ContainerError::ReadPastEnd { .. }
            | ContainerError::InvalidVarint { .. }
            | ContainerError::LimitExceeded { .. }
            | ContainerError::Decompression { .. }
            | ContainerError::NoPendingBody) => Self::Container(other),
        }
    }
}
