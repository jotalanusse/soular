use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

use soular_corpus::DemoSelection;
use soular_demo::entities::EntityReaderOptions;
use soular_demo::events::{Event, MessageSelection};
use soular_demo::frames::CommandKind;
use soular_demo::ids::{ClassId, PlayerSlot, RowIndex};
use soular_demo::messages::MessageSource;
use soular_demo::messages::PacketMessageReader;
use soular_demo::protos::{CDemoFullPacket, CDemoPacket, Message, decode, with_proto_set};
use soular_demo::tables::{
    ModifierChangeKind, StringTableError, StringTableLimitKind, StringTableLimits,
    StringTableMessage, StringTableOptions, StringTableSnapshot, StringTables,
};
use soular_demo::{Demo, DemoError};
use soular_match_summary::{AccountKey, MatchSummary};

use crate::support::{
    INSTANCE_BASELINE_TABLE_NAME, PLAYERS_PER_MATCH, ReplaySource, TestResult, demos,
    regression_demo, try_in_parallel,
};

#[derive(Debug, Default)]
struct SnapshotComparison {
    snapshot_count: usize,
    compared_row_count: usize,
    differences: Vec<String>,
}

fn compare_with_every_snapshot(path: &Path) -> TestResult<SnapshotComparison> {
    let demo = Demo::open(path)?;
    let mut string_tables = StringTables::new(demo.info().proto_set);
    let mut reader = demo.into_frame_reader();
    let mut comparison = SnapshotComparison::default();
    while let Some(frame) = reader.next_frame()? {
        let snapshot = match frame.kind {
            CommandKind::Packet | CommandKind::SignonPacket => {
                let packet = decode::<CDemoPacket>(reader.read_body()?)?;
                let packet_data = packet.data.unwrap_or_default();
                let mut packet_message_reader = PacketMessageReader::new(&packet_data, frame.tick);
                while let Some(message) = packet_message_reader.next_message()? {
                    if let Some(table_message) =
                        StringTableMessage::from_message_id(message.message_id)
                    {
                        string_tables.apply(table_message, message.body)?;
                    }
                }
                None
            }
            CommandKind::FullPacket => Some(StringTableSnapshot::from(
                decode::<CDemoFullPacket>(reader.read_body()?)?
                    .string_table
                    .ok_or("a full packet has no string table snapshot")?,
            )),
            CommandKind::StringTables => Some(StringTableSnapshot::decode(reader.read_body()?)?),
            CommandKind::Stop
            | CommandKind::FileHeader
            | CommandKind::FileInfo
            | CommandKind::SyncTick
            | CommandKind::SendTables
            | CommandKind::ClassInfo
            | CommandKind::ConsoleCommand
            | CommandKind::CustomData
            | CommandKind::CustomDataCallbacks
            | CommandKind::UserCommand
            | CommandKind::SaveGame
            | CommandKind::SpawnGroups
            | CommandKind::AnimationData
            | CommandKind::AnimationHeader
            | CommandKind::Recovery
            | CommandKind::Unknown(_) => None,
        };
        if let Some(snapshot) = snapshot {
            comparison.snapshot_count += 1;
            comparison.compared_row_count += snapshot
                .tables
                .iter()
                .map(|table| table.rows.len())
                .sum::<usize>();
            comparison.differences.extend(
                string_tables
                    .differences_from(&snapshot)
                    .into_iter()
                    .map(|difference| format!("{}: {difference:?}", frame.tick)),
            );
        }
    }
    Ok(comparison)
}

#[test]
fn string_tables_equal_every_snapshot_in_the_demo() -> TestResult {
    try_in_parallel(&demos(DemoSelection::All)?, |demo| -> TestResult {
        let name = demo.file_name();
        let comparison = compare_with_every_snapshot(&demo.path)?;
        assert!(
            comparison.snapshot_count > 0,
            "{name}: no snapshots compared"
        );
        assert!(comparison.compared_row_count > 0, "{name}: {comparison:?}");
        let difference_count = comparison.differences.len();
        let first_differences = &comparison.differences[..difference_count.min(5)];
        assert!(
            comparison.differences.is_empty(),
            "{name}: {difference_count} differences, first: {first_differences:?}"
        );
        Ok(())
    })?;
    Ok(())
}

fn message_player_slot(message: Message) -> Option<i32> {
    with_proto_set!(message.proto_set(), protos => {
        let message = protos::Message::try_from(message).ok()?;
        if let protos::Message::CCitadelUserMsgChatMsg(chat) = &message {
            return chat.player_slot;
        }
        if let protos::Message::CCitadelUserMsgCurrencyChanged(change) = &message {
            return change.userid;
        }
        if let protos::Message::CCitadelUserMessageItemPurchaseNotification(purchase) = &message {
            return purchase.userid;
        }
        None
    })
}

#[test]
fn players_match_the_post_match_summary_and_every_event_slot() -> TestResult {
    try_in_parallel(&demos(DemoSelection::All)?, |demo| -> TestResult {
        let name = demo.file_name();
        let mut reader = Demo::open(&demo.path)?.into_event_reader(MessageSelection::new([
            "CCitadelUserMsg_ChatMsg",
            "CCitadelUserMsg_CurrencyChanged",
            "CCitadelUserMessage_ItemPurchaseNotification",
            "CCitadelUserMsg_PostMatchDetails",
        ])?);
        let mut accounts_by_slot = BTreeMap::new();
        let mut slot_event_count = 0;
        while let Some(timed) = reader.next_event()? {
            let string_tables = reader.source().string_tables();
            for player in string_tables.players()? {
                if let Some(steam_id) = player.steam_id.filter(|_| !player.is_bot) {
                    accounts_by_slot
                        .insert(player.player_slot, AccountKey::from(steam_id.account_id()));
                }
            }
            let Event::Message { message, .. } = &timed.event else {
                panic!("{name}: a legacy event was not requested");
            };
            let slot = if message.type_name() == "CCitadelUserMsg_PostMatchDetails" {
                None
            } else {
                message_player_slot(message.clone()).and_then(PlayerSlot::from_signed)
            };
            let Some(slot) = slot else {
                continue;
            };
            slot_event_count += 1;
            if let Some(player) = string_tables.player(slot)? {
                assert!(!player.is_bot, "{name}: {slot:?} is a bot");
            } else {
                let event = &timed.event;
                let tick = timed.tick;
                assert!(
                    accounts_by_slot.contains_key(&slot),
                    "{name}: {event:?} at {tick} names {slot:?}, which never had a player"
                );
            }
        }
        assert!(slot_event_count > 0, "{name}: no events with player slots");
        let accounts: BTreeSet<AccountKey> = accounts_by_slot.values().copied().collect();
        let summary_accounts: BTreeSet<AccountKey> = MatchSummary::read(&demo.path)?
            .players
            .iter()
            .map(|player| player.account_id)
            .collect();
        assert_eq!(
            accounts_by_slot.len(),
            PLAYERS_PER_MATCH,
            "{name}: player count"
        );
        assert_eq!(
            accounts, summary_accounts,
            "{name}: userinfo against the summary"
        );
        Ok(())
    })?;
    Ok(())
}

#[test]
fn instance_baselines_and_name_tables_have_the_expected_shape() -> TestResult {
    try_in_parallel(&demos(DemoSelection::All)?, |demo| -> TestResult {
        let name = demo.file_name();
        let opened = Demo::open(&demo.path)?;
        let max_classes = opened
            .info()
            .server_info
            .as_ref()
            .and_then(|server_info| server_info.max_classes)
            .unwrap();
        let mut reader = opened.into_string_table_reader(StringTableOptions::default());
        while reader.next_message()?.is_some() {}
        let string_tables = reader.string_tables();

        let baseline_table = string_tables
            .table_by_name(INSTANCE_BASELINE_TABLE_NAME)
            .unwrap();
        let baselines: Vec<_> = string_tables.instance_baselines().collect();
        assert_eq!(
            baselines.len(),
            baseline_table.rows().len(),
            "{name}: there is one baseline per row"
        );
        let class_ids: BTreeSet<ClassId> =
            baselines.iter().map(|(class_id, _)| *class_id).collect();
        assert_eq!(
            class_ids.len(),
            baselines.len(),
            "{name}: duplicate class ids"
        );
        assert!(
            class_ids
                .iter()
                .all(|class_id| class_id.as_usize() < max_classes),
            "{name}: class id above {max_classes}"
        );
        assert!(
            baselines.iter().all(|(_, baseline)| !baseline.is_empty()),
            "{name}: every baseline has bytes"
        );

        for table_name in ["EntityNames", "CombatLogNames"] {
            let table = string_tables.table_by_name(table_name).unwrap();
            assert!(!table.rows().is_empty(), "{name}: empty {table_name}");
            assert!(
                table.rows().iter().all(
                    |row| row.key().is_some_and(|key| !key.is_empty()) && row.value().is_none()
                ),
                "{name}: {table_name} rows are names only"
            );
        }
        assert_eq!(
            string_tables.entity_name(RowIndex(1)),
            Some("citadel_gamerules"),
            "{name}: entity name 1 is the game rules"
        );
        Ok(())
    })?;
    Ok(())
}

#[test]
fn modifier_changes_follow_a_consistent_lifecycle() -> TestResult {
    try_in_parallel(&demos(DemoSelection::All)?, |demo| -> TestResult {
        let name = demo.file_name();
        let mut reader =
            Demo::open(&demo.path)?.into_string_table_reader(StringTableOptions::default());
        let mut active_by_row_index: HashMap<RowIndex, u32> = HashMap::new();
        let mut counts_by_kind: BTreeMap<ModifierChangeKind, u64> = BTreeMap::new();
        while reader.next_message()?.is_some() {
            for change in reader
                .string_tables()
                .modifier_changes(reader.row_changes())?
            {
                let row_index = change.modifier.row_index;
                let modifier_serial_number = change.modifier.modifier_serial_number;
                *counts_by_kind.entry(change.kind).or_default() += 1;
                match change.kind {
                    ModifierChangeKind::Applied => {
                        assert!(
                            active_by_row_index
                                .insert(row_index, modifier_serial_number)
                                .is_none(),
                            "{name}: {row_index:?} applied over an active modifier"
                        );
                    }
                    ModifierChangeKind::Refreshed => {
                        assert_eq!(
                            active_by_row_index.get(&row_index),
                            Some(&modifier_serial_number),
                            "{name}: refresh"
                        );
                    }
                    ModifierChangeKind::Removed => {
                        assert_eq!(
                            active_by_row_index.remove(&row_index),
                            Some(modifier_serial_number),
                            "{name}: removal"
                        );
                    }
                }
            }
        }
        let active_now: HashMap<RowIndex, u32> = reader
            .string_tables()
            .active_modifiers()?
            .into_iter()
            .map(|modifier| (modifier.row_index, modifier.modifier_serial_number))
            .collect();
        assert_eq!(active_by_row_index, active_now, "{name}: active modifiers");
        for kind in [
            ModifierChangeKind::Applied,
            ModifierChangeKind::Refreshed,
            ModifierChangeKind::Removed,
        ] {
            assert!(
                counts_by_kind.get(&kind).is_some_and(|count| *count > 0),
                "{name}: {counts_by_kind:?}"
            );
        }
        Ok(())
    })?;
    Ok(())
}

#[test]
fn the_string_table_reader_passes_every_message_on() -> TestResult {
    try_in_parallel(&demos(DemoSelection::Tracked)?, |demo| -> TestResult {
        let name = demo.file_name();
        let replay = ReplaySource::new(&demo.path)?;
        let mut plain = replay.open()?.into_message_reader();
        let mut with_tables = replay
            .open()?
            .into_string_table_reader(StringTableOptions::default());
        let mut message_count = 0_u64;
        loop {
            let expected = plain.next_header()?;
            let actual = with_tables.next_header()?;
            assert_eq!(actual, expected, "{name}: message {message_count}");
            let Some(header) = actual else {
                break;
            };
            let expected_body = plain.read_body()?;
            let actual_body = with_tables.read_body()?;
            assert!(
                actual_body == expected_body,
                "{name}: body bytes at message {message_count}, first difference {:?}",
                expected_body
                    .iter()
                    .zip(actual_body)
                    .position(|(expected, actual)| expected != actual)
            );
            assert!(
                with_tables.row_changes().is_empty()
                    || StringTableMessage::from_message_id(header.message_id).is_some(),
                "{name}: changes belong to table messages only"
            );
            message_count += 1;
        }
        assert!(message_count > 0, "{name}: no messages compared");
        Ok(())
    })?;
    Ok(())
}

fn first_error(reader: &mut impl MessageSource) -> TestResult<DemoError> {
    loop {
        match reader.next_header() {
            Ok(Some(_)) => {}
            Ok(None) => return Err("the demo ends without an error".into()),
            Err(error) => return Ok(error),
        }
    }
}

#[test]
fn string_table_limits_set_through_demo_apply_to_both_readers() -> TestResult {
    let Some(demo) = regression_demo()? else {
        return Ok(());
    };
    let string_tables = StringTableOptions {
        limits: StringTableLimits {
            max_tables: 1,
            ..StringTableLimits::default()
        },
    };
    let is_table_limit = |error: &DemoError| {
        matches!(
            error,
            DemoError::StringTable {
                source: StringTableError::LimitExceeded {
                    kind: StringTableLimitKind::Tables,
                    limit: 1,
                    ..
                },
                ..
            }
        )
    };
    let mut string_table_reader = Demo::open(&demo.path)?.into_string_table_reader(string_tables);
    let error = first_error(&mut string_table_reader)?;
    assert!(is_table_limit(&error), "{error:?}");
    let mut entity_reader = Demo::open(&demo.path)?.into_entity_reader(EntityReaderOptions {
        string_tables,
        ..EntityReaderOptions::default()
    });
    let error = first_error(&mut entity_reader)?;
    assert!(is_table_limit(&error), "{error:?}");
    Ok(())
}
