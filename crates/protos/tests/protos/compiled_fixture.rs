use soular_ids::{GameVersion, MessageId, Sha256};
use soular_protos::{
    DecodeError, FieldLayout, FieldObservation, FieldObserver, MessageFamily, MessageFields,
    ValueRef,
};
use soular_test_support::TestResult;

use crate::{Message, ProtoSet, v99901, v99902};

const TICK: [u8; 4] = [0x08, 0x05, 0x10, 0x07];

#[derive(Default)]
struct Recorder(Vec<(&'static str, Option<u32>)>);

impl FieldObserver for Recorder {
    fn observe(&mut self, field: &'static FieldLayout, value: FieldObservation<'_>) {
        let value = if let FieldObservation::Present(ValueRef::Uint32(value)) = value {
            Some(value)
        } else {
            None
        };
        self.0.push((field.name, value));
    }
}

#[test]
fn each_set_decodes_a_message_into_its_own_type() -> TestResult {
    assert_eq!(
        ProtoSet::from_game_version(GameVersion(99_902)),
        Some(ProtoSet::V99902)
    );
    let Some(Ok(first)) = ProtoSet::V99901.decode_message(MessageId(4), &TICK) else {
        return Err("the first set does not decode a tick".into());
    };
    let Message::V99901(v99901::Message::CnetMsgTick(tick)) = &first else {
        return Err(format!("the first set decoded {first:?}").into());
    };
    assert_eq!(tick.tick, Some(5));
    let Some(Ok(second)) = ProtoSet::V99902.decode_message(MessageId(4), &TICK) else {
        return Err("the second set does not decode a tick".into());
    };
    let Message::V99902(v99902::Message::CnetMsgTick(tick)) = &second else {
        return Err(format!("the second set decoded {second:?}").into());
    };
    assert_eq!((tick.tick, tick.host_frametime), (Some(5), Some(7)));
    let _: fn(v99901::CsvcMsgServerInfo) -> v99902::CsvcMsgServerInfo = std::convert::identity;
    let _: fn(v99902::CsvcMsgServerInfo) -> crate::CsvcMsgServerInfo = std::convert::identity;
    assert_eq!(first.type_name(), "CNETMsg_Tick");
    assert_eq!(second.proto_set(), ProtoSet::V99902);
    Ok(())
}

#[test]
fn a_decoded_message_reports_each_field_its_set_declares() -> TestResult {
    for (set, expected) in [
        (ProtoSet::V99901, vec![("tick", Some(5))]),
        (
            ProtoSet::V99902,
            vec![("tick", Some(5)), ("host_frametime", Some(7))],
        ),
    ] {
        let message = set
            .decode_message(MessageId(4), &TICK)
            .ok_or("no tick binding")??;
        assert_eq!(MessageFields::layout(&message).name, "CNETMsg_Tick");
        let mut recorder = Recorder::default();
        message.observe_fields(&mut recorder);
        assert_eq!(recorder.0, expected, "{}", set.name());
    }
    Ok(())
}

#[test]
fn an_id_decodes_only_in_the_sets_that_bind_it_to_a_type() -> TestResult {
    let clear = [0x0a, 0x03, b'm', b'a', b'p'];
    let Some(Ok(Message::V99902(v99902::Message::CsvcMsgClearAllStringTables(message)))) =
        ProtoSet::V99902.decode_message(MessageId(51), &clear)
    else {
        return Err("the second set does not decode id 51".into());
    };
    assert_eq!(message.mapname.as_deref(), Some("map"));
    assert!(matches!(
        ProtoSet::V99901.decode_message(MessageId(51), &clear),
        Some(Err(DecodeError::UnqualifiedMessage {
            message_id: MessageId(51),
            ..
        }))
    ));
    assert!(
        ProtoSet::V99901
            .decode_message(MessageId(41), &[])
            .is_none()
    );
    for message_id in [MessageId(42), MessageId(43)] {
        let Some(Ok(Message::V99901(v99901::Message::CsvcMsgUserCommands(message)))) =
            ProtoSet::V99901.decode_message(message_id, &[0x08, 0x09])
        else {
            return Err(format!("{message_id:?} does not decode its user commands").into());
        };
        assert_eq!(message.command_number, Some(9));
    }
    Ok(())
}

#[test]
fn each_set_names_the_data_it_was_generated_from() {
    let catalog_sha256 = |catalog: &[u8]| Sha256::from_content(catalog).to_string();
    assert_eq!(
        ProtoSet::V99901.message_catalog_sha256().to_string(),
        catalog_sha256(include_bytes!(
            "../../../codegen/tests/codegen/fixture/set-1/catalog.json"
        ))
    );
    assert_eq!(
        ProtoSet::V99902.message_catalog_sha256().to_string(),
        catalog_sha256(include_bytes!(
            "../../../codegen/tests/codegen/fixture/set-2/catalog.json"
        ))
    );
    assert_eq!(ProtoSet::V99902.sha256(), Sha256::from_bytes([2; 32]));
    assert_eq!(ProtoSet::V99902.game_versions(), [GameVersion(99_902)]);
}

#[test]
fn the_message_table_describes_an_id_by_its_value_and_type_names() {
    let describe = |set: ProtoSet, message_id: u32| {
        set.describe_message(MessageId(message_id))
            .map(|description| {
                (
                    description.value_name,
                    description.type_name,
                    description.family,
                )
            })
    };
    assert_eq!(
        describe(ProtoSet::V99901, 40),
        Some((
            "svc_ServerInfo",
            Some("CSVCMsg_ServerInfo"),
            MessageFamily::Server
        ))
    );
    assert_eq!(
        describe(ProtoSet::V99902, 41),
        Some(("svc_FlattenedSerializer", None, MessageFamily::Server))
    );
    assert_eq!(describe(ProtoSet::V99901, 41), None);
}

#[test]
fn each_engine_message_id_names_its_message_in_both_sets() {
    for (message_id, expected_id, value_name) in [
        (crate::SERVER_INFO_MESSAGE_ID, 40, "svc_ServerInfo"),
        (
            crate::CREATE_STRING_TABLE_MESSAGE_ID,
            44,
            "svc_CreateStringTable",
        ),
        (
            crate::UPDATE_STRING_TABLE_MESSAGE_ID,
            45,
            "svc_UpdateStringTable",
        ),
        (
            crate::CLEAR_ALL_STRING_TABLES_MESSAGE_ID,
            51,
            "svc_ClearAllStringTables",
        ),
        (crate::PACKET_ENTITIES_MESSAGE_ID, 55, "svc_PacketEntities"),
        (
            crate::LEGACY_GAME_EVENT_LIST_MESSAGE_ID,
            204,
            "GE_Source1LegacyGameEventList",
        ),
        (
            crate::LEGACY_GAME_EVENT_MESSAGE_ID,
            205,
            "GE_Source1LegacyGameEvent",
        ),
    ] {
        assert_eq!(message_id, MessageId(expected_id), "{value_name}");
        for set in ProtoSet::ALL {
            assert_eq!(
                set.describe_message(message_id)
                    .map(|description| description.value_name),
                Some(value_name),
                "{}",
                set.name()
            );
        }
    }
}

#[test]
fn match_details_decode_the_contents_they_embed() -> TestResult {
    let details = v99901::CCitadelUserMsgPostMatchDetails {
        match_details: Some(vec![0x08, 0x2a]),
    };
    assert_eq!(v99901::decode_match_details(&details)?.match_id, Some(42));
    Ok(())
}
