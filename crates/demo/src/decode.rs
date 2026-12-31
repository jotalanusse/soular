use soular_container::CommandKind;
use soular_ids::{MessageId, Tick};
use soular_protos::{ProtoSet, ProtobufMessage, decode};

use crate::DemoError;

pub(crate) fn decode_frame<M: ProtobufMessage>(
    kind: CommandKind,
    tick: Tick,
    body: &[u8],
) -> Result<M, DemoError> {
    decode::<M>(body).map_err(|source| DemoError::Decode { kind, tick, source })
}

pub(crate) fn decode_message<M: ProtobufMessage>(
    proto_set: ProtoSet,
    message_id: MessageId,
    tick: Tick,
    body: &[u8],
) -> Result<M, DemoError> {
    decode::<M>(body).map_err(|source| DemoError::DecodeMessage {
        message_id,
        message_name: proto_set
            .describe_message(message_id)
            .map(|description| description.value_name),
        tick,
        source,
    })
}
