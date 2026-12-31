use soular_ids::{MessageId, Tick};
use soular_protos::{LEGACY_GAME_EVENT_MESSAGE_ID, Message};

use crate::events::LegacyGameEvent;

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Message {
        message_id: MessageId,
        message: Message,
    },
    LegacyGameEvent(LegacyGameEvent),
}

impl Event {
    /// The original wire id, including aliases of the same payload type.
    pub fn message_id(&self) -> MessageId {
        match self {
            Self::Message { message_id, .. } => *message_id,
            Self::LegacyGameEvent(_) => LEGACY_GAME_EVENT_MESSAGE_ID,
        }
    }

    pub fn type_name(&self) -> &'static str {
        match self {
            Self::Message { message, .. } => message.type_name(),
            Self::LegacyGameEvent(_) => crate::events::LEGACY_GAME_EVENT_TYPE_NAME,
        }
    }
}

/// The tick belongs to the carrying packet.
#[derive(Debug, Clone, PartialEq)]
pub struct TimedEvent {
    pub tick: Tick,
    pub event: Event,
}
