use soular_ids::MessageId;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum MessageFamily {
    Net,
    Bidirectional,
    Server,
    UserMessage,
    EntityMessage,
    GameEvent,
    TempEntity,
    CitadelUserMessage,
    CitadelEntityMessage,
    CitadelGameEvent,
}

impl MessageFamily {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Net => "net",
            Self::Bidirectional => "bidirectional",
            Self::Server => "server",
            Self::UserMessage => "user_message",
            Self::EntityMessage => "entity_message",
            Self::GameEvent => "game_event",
            Self::TempEntity => "temp_entity",
            Self::CitadelUserMessage => "citadel_user_message",
            Self::CitadelEntityMessage => "citadel_entity_message",
            Self::CitadelGameEvent => "citadel_game_event",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MessageDescription {
    pub message_id: MessageId,
    pub family: MessageFamily,
    pub value_name: &'static str,
    /// The uniquely qualified outer protobuf type; absent for unresolved or competing bindings.
    pub type_name: Option<&'static str>,
    pub association: MessageAssociation,
    pub candidates: &'static [&'static str],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MessageAssociation {
    Protobuf,
    Adapter,
    Ambiguous,
    Unresolved,
}

impl MessageAssociation {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Protobuf => "protobuf",
            Self::Adapter => "adapter",
            Self::Ambiguous => "ambiguous",
            Self::Unresolved => "unresolved",
        }
    }
}

#[cfg(test)]
mod tests {
    use soular_container::CommandKind;

    use super::*;
    use crate::{ProtoSet, SvcMessages};

    #[test]
    fn every_frame_message_type_resolves_in_every_set() {
        for proto_set in ProtoSet::ALL {
            for kind in CommandKind::KNOWN {
                let type_name = kind.message_type_name();
                assert!(
                    type_name
                        .and_then(|name| proto_set.message_type(name))
                        .is_some(),
                    "{}: {kind} is {type_name:?}",
                    proto_set.name()
                );
            }
        }
    }

    #[test]
    fn every_set_has_unique_ids_sorted_for_lookup() {
        for proto_set in ProtoSet::ALL {
            let table = proto_set.message_table();
            assert!(
                table
                    .windows(2)
                    .all(|pair| pair[0].message_id < pair[1].message_id),
                "{}: ids sorted and unique",
                proto_set.name()
            );
        }
    }

    #[test]
    fn qualified_payloads_resolve_to_their_ids_in_every_set() {
        let type_names = [
            "CSVCMsg_ServerInfo",
            "CSVCMsg_UserCommands",
            "CCitadelUserMessage_Damage",
            "CCitadelUserMsg_HeroKilled",
            "CMsgCitadelCombatLogEntry",
            "CMsgTEEffectDispatch",
            "CMsgFireBullets",
        ];
        for proto_set in ProtoSet::ALL {
            for type_name in type_names {
                let message_ids: Vec<_> = proto_set.message_ids_by_type_name(type_name).collect();
                assert!(!message_ids.is_empty(), "{}: {type_name}", proto_set.name());
                for message_id in message_ids {
                    assert_eq!(
                        proto_set
                            .describe_message(message_id)
                            .and_then(|description| description.type_name),
                        Some(type_name),
                        "{}: {type_name} has a message id that resolves to it",
                        proto_set.name()
                    );
                }
            }
            assert_eq!(
                proto_set
                    .describe_message(MessageId(SvcMessages::SvcServerInfo as u32))
                    .map(|description| description.family),
                Some(MessageFamily::Server),
                "{}: the server info id is an svc message",
                proto_set.name()
            );
            assert_eq!(proto_set.describe_message(MessageId(u32::MAX)), None);
        }
    }

    #[test]
    fn native_aliases_adapters_and_competing_registrations_keep_their_contracts()
    -> soular_test_support::TestResult {
        for set in ProtoSet::ALL {
            assert_eq!(
                set.message_ids_by_type_name("CSVCMsg_UserCommands")
                    .collect::<Vec<_>>(),
                [MessageId(76), MessageId(79)]
            );
            for (id, name) in [
                (41, "CSVCMsg_FlattenedSerializer"),
                (312, "CCitadelUserMsg_PingWheel"),
            ] {
                let description = set
                    .describe_message(MessageId(id))
                    .ok_or("missing native description")?;
                assert_eq!(description.type_name, Some(name));
                assert_eq!(description.association, MessageAssociation::Protobuf);
            }
            let ambiguous = set
                .describe_message(MessageId(317))
                .ok_or("missing competing registration")?;
            assert_eq!(ambiguous.type_name, None);
            assert_eq!(ambiguous.association, MessageAssociation::Ambiguous);
            assert_eq!(
                ambiguous.candidates,
                [
                    "CCitadelUserMsg_ChatEvent",
                    "CCitadelUserMsg_GetDamageStatsResponse"
                ]
            );
            let error = set
                .decode_message(MessageId(317), &[])
                .ok_or("no decoder for the competing registration")?
                .err()
                .ok_or("the competing registration decodes")?;
            assert!(matches!(
                error,
                crate::DecodeError::UnqualifiedMessage {
                    association: MessageAssociation::Ambiguous,
                    ..
                }
            ));
            assert_eq!(
                error.to_string(),
                "message 317 has an unqualified ambiguous association"
            );
            assert!(set.decode_message(MessageId(u32::MAX), &[]).is_none());
        }
        Ok(())
    }
}
