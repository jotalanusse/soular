#[cfg(test)]
mod tests {
    use crate::{
        CLEAR_ALL_STRING_TABLES_MESSAGE_ID, CREATE_STRING_TABLE_MESSAGE_ID,
        LEGACY_GAME_EVENT_LIST_MESSAGE_ID, LEGACY_GAME_EVENT_MESSAGE_ID,
        PACKET_ENTITIES_MESSAGE_ID, ProtoSet, SERVER_INFO_MESSAGE_ID,
        UPDATE_STRING_TABLE_MESSAGE_ID,
    };

    #[test]
    fn each_engine_message_id_names_its_message_in_every_proto_set() {
        let expected = [
            (SERVER_INFO_MESSAGE_ID, "svc_ServerInfo"),
            (PACKET_ENTITIES_MESSAGE_ID, "svc_PacketEntities"),
            (CREATE_STRING_TABLE_MESSAGE_ID, "svc_CreateStringTable"),
            (UPDATE_STRING_TABLE_MESSAGE_ID, "svc_UpdateStringTable"),
            (
                CLEAR_ALL_STRING_TABLES_MESSAGE_ID,
                "svc_ClearAllStringTables",
            ),
            (LEGACY_GAME_EVENT_MESSAGE_ID, "GE_Source1LegacyGameEvent"),
            (
                LEGACY_GAME_EVENT_LIST_MESSAGE_ID,
                "GE_Source1LegacyGameEventList",
            ),
        ];
        for proto_set in ProtoSet::ALL {
            for (message_id, value_name) in expected {
                assert_eq!(
                    proto_set
                        .describe_message(message_id)
                        .map(|description| description.value_name),
                    Some(value_name),
                    "{}: {message_id}",
                    proto_set.name()
                );
            }
        }
    }
}
