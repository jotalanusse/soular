use std::collections::HashMap;

use soular_ids::{LegacyEventId, MessageId, Tick};
use soular_protos::{
    CMsgSource1LegacyGameEvent, CMsgSource1LegacyGameEventList, LEGACY_GAME_EVENT_LIST_MESSAGE_ID,
    LEGACY_GAME_EVENT_MESSAGE_ID, ProtoSet, ProtobufMessage,
};

use crate::DemoError;
use crate::decode::decode_message;
use crate::events::legacy::{LegacyEventDescriptor, legacy_descriptors, legacy_event};
use crate::events::{Event, MessageSelection};
use crate::messages::{LegacyEventList, MessageHeader};

#[derive(Debug, Clone)]
pub(crate) struct EventDecoder {
    selection: MessageSelection,
    legacy_descriptors: HashMap<LegacyEventId, LegacyEventDescriptor>,
    legacy_event_list_count: usize,
}

impl EventDecoder {
    pub(crate) fn new(selection: MessageSelection) -> Self {
        Self {
            selection,
            legacy_descriptors: HashMap::new(),
            legacy_event_list_count: 0,
        }
    }

    #[inline]
    pub(crate) fn needs_body(&self, proto_set: ProtoSet, message_id: MessageId) -> bool {
        if message_id == LEGACY_GAME_EVENT_LIST_MESSAGE_ID {
            return self
                .selection
                .contains(proto_set, LEGACY_GAME_EVENT_MESSAGE_ID);
        }
        self.selection.contains(proto_set, message_id)
    }

    pub(crate) fn learn_legacy_event_list(
        &mut self,
        proto_set: ProtoSet,
        legacy_event_list: &LegacyEventList,
    ) -> Result<(), DemoError> {
        if legacy_event_list.list_count == self.legacy_event_list_count {
            return Ok(());
        }
        self.legacy_event_list_count = legacy_event_list.list_count;
        let Some(body) = &legacy_event_list.body else {
            return Ok(());
        };
        if self
            .selection
            .contains(proto_set, LEGACY_GAME_EVENT_MESSAGE_ID)
        {
            let list = decode_message::<CMsgSource1LegacyGameEventList>(
                proto_set,
                LEGACY_GAME_EVENT_LIST_MESSAGE_ID,
                Tick::Signon,
                body,
            )?;
            self.legacy_descriptors = legacy_descriptors(&list);
        }
        Ok(())
    }

    pub(crate) fn decode(
        &mut self,
        proto_set: ProtoSet,
        header: MessageHeader,
        body: &[u8],
    ) -> Result<Option<Event>, DemoError> {
        if header.message_id == LEGACY_GAME_EVENT_LIST_MESSAGE_ID {
            if self
                .selection
                .contains(proto_set, LEGACY_GAME_EVENT_MESSAGE_ID)
            {
                let list = decode_body::<CMsgSource1LegacyGameEventList>(proto_set, header, body)?;
                self.legacy_descriptors = legacy_descriptors(&list);
            }
            return Ok(None);
        }
        if !self.selection.contains(proto_set, header.message_id) {
            return Ok(None);
        }
        if header.message_id == LEGACY_GAME_EVENT_MESSAGE_ID {
            let message = decode_body::<CMsgSource1LegacyGameEvent>(proto_set, header, body)?;
            return Ok(Some(Event::LegacyGameEvent(legacy_event(
                &message,
                &self.legacy_descriptors,
            ))));
        }
        match proto_set.decode_message(header.message_id, body) {
            None => Ok(None),
            Some(Ok(message)) => Ok(Some(Event::Message {
                message_id: header.message_id,
                message,
            })),
            Some(Err(source)) => Err(DemoError::DecodeMessage {
                message_id: header.message_id,
                message_name: proto_set
                    .describe_message(header.message_id)
                    .map(|description| description.value_name),
                tick: header.tick,
                source,
            }),
        }
    }
}

fn decode_body<M: ProtobufMessage>(
    proto_set: ProtoSet,
    header: MessageHeader,
    body: &[u8],
) -> Result<M, DemoError> {
    decode_message::<M>(proto_set, header.message_id, header.tick, body)
}

#[cfg(test)]
mod tests {
    use soular_test_support::TestResult;

    use super::*;
    use crate::frames::CommandKind;

    #[test]
    fn direct_events_retain_every_selected_source_message_id() -> TestResult {
        for proto_set in ProtoSet::ALL {
            let mut decoder = EventDecoder::new(MessageSelection::all());
            for description in proto_set.message_table() {
                if description.type_name.is_none()
                    || description.message_id == LEGACY_GAME_EVENT_LIST_MESSAGE_ID
                {
                    continue;
                }
                let header = MessageHeader {
                    tick: Tick::Signon,
                    command_kind: CommandKind::SignonPacket,
                    message_id: description.message_id,
                    size_bytes: 0,
                };
                let event = decoder
                    .decode(proto_set, header, &[])?
                    .ok_or("no selected event")?;
                assert_eq!(
                    event.message_id(),
                    header.message_id,
                    "{}: {}",
                    proto_set.name(),
                    description.value_name
                );
            }
        }
        Ok(())
    }
}
