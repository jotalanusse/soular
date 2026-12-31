pub(crate) const FAMILIES: [Family; 10] = [
    Family {
        enum_name: "NET_Messages",
        variant: "Net",
    },
    Family {
        enum_name: "Bidirectional_Messages",
        variant: "Bidirectional",
    },
    Family {
        enum_name: "SVC_Messages",
        variant: "Server",
    },
    Family {
        enum_name: "EBaseUserMessages",
        variant: "UserMessage",
    },
    Family {
        enum_name: "EBaseEntityMessages",
        variant: "EntityMessage",
    },
    Family {
        enum_name: "EBaseGameEvents",
        variant: "GameEvent",
    },
    Family {
        enum_name: "ETEProtobufIds",
        variant: "TempEntity",
    },
    Family {
        enum_name: "CitadelUserMessageIds",
        variant: "CitadelUserMessage",
    },
    Family {
        enum_name: "CitadelEntityMessageIds",
        variant: "CitadelEntityMessage",
    },
    Family {
        enum_name: "ECitadelGameEvents",
        variant: "CitadelGameEvent",
    },
];

pub(crate) const MARKER_VALUES: [&str; 1] = ["UM_MAX_BASE"];

pub(crate) const ID_ENUM_NAME_SUFFIXES: [&str; 4] =
    ["Messages", "MessageIds", "GameEvents", "ProtobufIds"];

pub(crate) const ID_ENUMS_NOT_IN_DEMOS: [&str; 2] = ["CLC_Messages", "EGCCitadelCommonMessages"];

pub(crate) const ENGINE_MESSAGES: [(&str, &str); 7] = [
    ("svc_ServerInfo", "SERVER_INFO_MESSAGE_ID"),
    ("svc_PacketEntities", "PACKET_ENTITIES_MESSAGE_ID"),
    ("svc_CreateStringTable", "CREATE_STRING_TABLE_MESSAGE_ID"),
    ("svc_UpdateStringTable", "UPDATE_STRING_TABLE_MESSAGE_ID"),
    (
        "svc_ClearAllStringTables",
        "CLEAR_ALL_STRING_TABLES_MESSAGE_ID",
    ),
    ("GE_Source1LegacyGameEvent", "LEGACY_GAME_EVENT_MESSAGE_ID"),
    (
        "GE_Source1LegacyGameEventList",
        "LEGACY_GAME_EVENT_LIST_MESSAGE_ID",
    ),
];

pub(crate) const EMBEDDED_MESSAGES: [EmbeddedMessage; 1] = [EmbeddedMessage {
    decoder_function: "decode_match_details",
    message_type: "CCitadelUserMsg_PostMatchDetails",
    bytes_field: "match_details",
    embedded_type: "CMsgMatchMetaDataContents",
}];

pub(crate) struct Family {
    pub(crate) enum_name: &'static str,
    pub(crate) variant: &'static str,
}

pub(crate) struct EmbeddedMessage {
    pub(crate) decoder_function: &'static str,
    pub(crate) message_type: &'static str,
    pub(crate) bytes_field: &'static str,
    pub(crate) embedded_type: &'static str,
}
