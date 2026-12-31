use prost::Message;

use soular_ids::{AccountId, ClassId, EntityHandle, EntityIndex, PlayerSlot, SteamId, UserId};
use soular_ids::{RowIndex, TableId};
use soular_protos::{CModifierTableEntry, CMsgPlayerInfo, ModifierEntryType};
use soular_string_tables::{
    InstanceBaselineRow, InstanceBaselineRowChange, ModifierChangeKind, StringTableError,
    StringTableMessage, StringTables,
};
use soular_test_support::TestResult;

use crate::support::{Entry, Key, Layout, RowStep, Value, create_body, named_rows, update_body};

const ALPHA_STEAM_ID: u64 = 0x0100_0000_0000_002a;
const ACTIVE: i32 = ModifierEntryType::Active as i32;
const REMOVED: i32 = ModifierEntryType::Removed as i32;

#[derive(Debug, PartialEq, Eq)]
struct ModifierChangeSummary {
    kind: ModifierChangeKind,
    row_index: u32,
    modifier_serial_number: u32,
}

impl ModifierChangeSummary {
    fn new(kind: ModifierChangeKind, row_index: u32, modifier_serial_number: u32) -> Self {
        Self {
            kind,
            row_index,
            modifier_serial_number,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Controller {
    Person,
    Bot,
}

fn player_value(name: &str, steam_id: u64, controller: Controller) -> Value {
    Value::Bytes(
        CMsgPlayerInfo {
            name: Some(name.to_owned()),
            steamid: Some(steam_id),
            xuid: Some(steam_id),
            userid: Some(3),
            fakeplayer: Some(controller == Controller::Bot),
            ishltv: Some(false),
            ..CMsgPlayerInfo::default()
        }
        .encode_to_vec(),
    )
}

fn modifier_value(entry_type: i32, serial_number: u32, stack_count: i32) -> Value {
    Value::Bytes(
        CModifierTableEntry {
            entry_type: Some(entry_type),
            parent: Some(0x0004_0083),
            serial_number: Some(serial_number),
            modifier_subclass: Some(1234),
            stack_count: Some(stack_count),
            duration: Some(-1.0),
            ..CModifierTableEntry::default()
        }
        .encode_to_vec(),
    )
}

fn modifiers_with(rows: &[Entry]) -> Result<StringTables, StringTableError> {
    let mut tables = StringTables::new(crate::support::PROTO_SET);
    tables.apply(
        StringTableMessage::Create,
        &create_body("ActiveModifiers", rows, Layout::default()),
    )?;
    Ok(tables)
}

fn apply_modifier_update(
    tables: &mut StringTables,
    rows: &[Entry],
) -> Result<Vec<ModifierChangeSummary>, StringTableError> {
    tables.apply(
        StringTableMessage::Update,
        &update_body(0, rows, Layout::default()),
    )?;
    Ok(tables
        .modifier_changes(tables.changes())?
        .into_iter()
        .map(|change| {
            ModifierChangeSummary::new(
                change.kind,
                change.modifier.row_index.0,
                change.modifier.modifier_serial_number,
            )
        })
        .collect())
}

#[test]
fn players_are_decoded_by_slot_with_their_account_id() -> TestResult {
    let rows = [
        Entry::new(
            RowStep::Next,
            Key::plain("0"),
            player_value("alpha", ALPHA_STEAM_ID, Controller::Person),
        ),
        Entry::new(RowStep::Next, Key::plain("1"), Value::Missing),
        Entry::new(
            RowStep::Next,
            Key::plain("2"),
            player_value("bot", 0, Controller::Bot),
        ),
    ];
    let mut tables = StringTables::new(crate::support::PROTO_SET);
    tables.apply(
        StringTableMessage::Create,
        &create_body("userinfo", &rows, Layout::default()),
    )?;
    let alpha = tables
        .player(PlayerSlot(0))?
        .ok_or("no player in the slot")?;
    assert_eq!(alpha.name, "alpha");
    assert_eq!(alpha.steam_id, Some(SteamId(ALPHA_STEAM_ID)));
    assert_eq!(alpha.steam_id.map(SteamId::account_id), Some(AccountId(42)));
    assert_eq!(alpha.user_id, Some(UserId(3)));
    assert!(
        tables.player(PlayerSlot(1))?.is_none(),
        "an empty row is no player"
    );
    assert!(
        tables.player(PlayerSlot(9))?.is_none(),
        "a missing row is no player"
    );
    let bot = tables
        .player(PlayerSlot(2))?
        .ok_or("no player in the slot")?;
    assert!(bot.is_bot);
    assert_eq!(bot.steam_id, None, "a zero Steam id means none");
    let slots: Vec<PlayerSlot> = tables
        .players()?
        .into_iter()
        .map(|player| player.player_slot)
        .collect();
    assert_eq!(slots, [PlayerSlot(0), PlayerSlot(2)]);
    Ok(())
}

#[test]
fn player_changes_list_the_players_a_write_set() -> TestResult {
    let rows = [
        Entry::new(
            RowStep::Next,
            Key::plain("0"),
            player_value("alpha", ALPHA_STEAM_ID, Controller::Person),
        ),
        Entry::new(RowStep::Next, Key::plain("1"), Value::Missing),
        Entry::new(
            RowStep::Next,
            Key::plain("2"),
            player_value("bot", 0, Controller::Bot),
        ),
    ];
    let mut tables = StringTables::new(crate::support::PROTO_SET);
    tables.apply(
        StringTableMessage::Create,
        &create_body("userinfo", &rows, Layout::default()),
    )?;
    let written: Vec<(PlayerSlot, String)> = tables
        .player_changes(tables.changes())?
        .into_iter()
        .map(|player| (player.player_slot, player.name))
        .collect();
    assert_eq!(
        written,
        [
            (PlayerSlot(0), "alpha".to_owned()),
            (PlayerSlot(2), "bot".to_owned())
        ],
        "an empty row gives no player"
    );
    assert_eq!(tables.player_changes(&[])?, Vec::new());
    Ok(())
}

#[test]
fn a_player_row_that_is_not_player_info_is_an_error_naming_the_row() -> TestResult {
    let rows = [Entry::new(
        RowStep::Next,
        Key::plain("0"),
        Value::Bytes(vec![0xff, 0xff, 0xff]),
    )];
    let mut tables = StringTables::new(crate::support::PROTO_SET);
    tables.apply(
        StringTableMessage::Create,
        &create_body("userinfo", &rows, Layout::default()),
    )?;
    let error = tables.player(PlayerSlot(0)).unwrap_err();
    assert!(matches!(error, StringTableError::DecodeValue { .. }));
    assert!(error.to_string().contains("userinfo, row 0"), "{error}");
    Ok(())
}

#[test]
fn names_and_baselines_are_looked_up_by_row_index_and_class_id() -> TestResult {
    let mut tables = StringTables::new(crate::support::PROTO_SET);
    tables.apply(
        StringTableMessage::Create,
        &create_body(
            "EntityNames",
            &named_rows(&["BigNet", "rules"]),
            Layout::default(),
        ),
    )?;
    tables.apply(
        StringTableMessage::Create,
        &create_body(
            "CombatLogNames",
            &named_rows(&["hero_a"]),
            Layout::default(),
        ),
    )?;
    let baselines = [
        Entry::new(RowStep::Next, Key::plain("812"), Value::Bytes(vec![4, 5])),
        Entry::new(RowStep::Next, Key::plain("3"), Value::Bytes(vec![6])),
    ];
    tables.apply(
        StringTableMessage::Create,
        &create_body("instancebaseline", &baselines, Layout::default()),
    )?;
    assert_eq!(tables.entity_name(RowIndex(1)), Some("rules"));
    assert_eq!(tables.entity_name(RowIndex(2)), None);
    assert_eq!(tables.combat_log_name(RowIndex(0)), Some("hero_a"));
    let baseline = |class_id: ClassId| {
        tables
            .instance_baselines()
            .find(|(row_class_id, _)| *row_class_id == class_id)
            .map(|(_, baseline)| baseline)
    };
    assert_eq!(baseline(ClassId(3)), Some(&[6][..]));
    assert_eq!(baseline(ClassId(812)), Some(&[4, 5][..]));
    assert_eq!(baseline(ClassId(4)), None);
    Ok(())
}

#[test]
fn modifiers_are_applied_refreshed_and_removed() -> TestResult {
    let mut tables = modifiers_with(&[Entry::new(
        RowStep::Next,
        Key::plain("0"),
        modifier_value(ACTIVE, 10, 1),
    )])?;
    let applied = tables.modifier_changes(tables.changes())?;
    assert_eq!(applied.len(), 1);
    assert_eq!(applied[0].kind, ModifierChangeKind::Applied);
    assert_eq!(applied[0].modifier.parent, EntityHandle(0x0004_0083));
    assert_eq!(
        applied[0].modifier.parent.entity_index(),
        EntityIndex::new(0x83)
    );
    assert_eq!(
        applied[0].modifier.caster.entity_index(),
        None,
        "the default handle names no entity"
    );
    assert_eq!(
        applied[0].modifier.duration_seconds, None,
        "a negative duration means no end"
    );

    let refresh = [Entry::new(
        RowStep::Next,
        Key::Missing,
        modifier_value(ACTIVE, 10, 3),
    )];
    assert_eq!(
        apply_modifier_update(&mut tables, &refresh)?,
        [ModifierChangeSummary::new(
            ModifierChangeKind::Refreshed,
            0,
            10
        )]
    );
    assert_eq!(tables.active_modifiers()?[0].stack_count, 3);

    let removal = [Entry::new(
        RowStep::Next,
        Key::Missing,
        modifier_value(REMOVED, 10, 0),
    )];
    tables.apply(
        StringTableMessage::Update,
        &update_body(0, &removal, Layout::default()),
    )?;
    let removed = tables.modifier_changes(tables.changes())?;
    assert_eq!(removed.len(), 1);
    assert_eq!(removed[0].kind, ModifierChangeKind::Removed);
    assert_eq!(
        removed[0].modifier.stack_count, 3,
        "a removal reports the last active state"
    );
    assert_eq!(tables.active_modifiers()?.len(), 0);
    Ok(())
}

#[test]
fn a_new_serial_number_in_a_row_removes_the_modifier_that_was_there() -> TestResult {
    let mut tables = modifiers_with(&[Entry::new(
        RowStep::Next,
        Key::plain("0"),
        modifier_value(ACTIVE, 10, 1),
    )])?;
    let reuse = [Entry::new(
        RowStep::Next,
        Key::Missing,
        modifier_value(ACTIVE, 11, 1),
    )];
    assert_eq!(
        apply_modifier_update(&mut tables, &reuse)?,
        [
            ModifierChangeSummary::new(ModifierChangeKind::Removed, 0, 10),
            ModifierChangeSummary::new(ModifierChangeKind::Applied, 0, 11)
        ]
    );
    let removal_of_another = [Entry::new(
        RowStep::Next,
        Key::Missing,
        modifier_value(REMOVED, 12, 0),
    )];
    assert_eq!(
        apply_modifier_update(&mut tables, &removal_of_another)?,
        [ModifierChangeSummary::new(
            ModifierChangeKind::Removed,
            0,
            11
        )],
        "a removal of an unseen modifier still ends the one in the row"
    );
    let removal_again = [Entry::new(
        RowStep::Next,
        Key::Missing,
        modifier_value(REMOVED, 13, 0),
    )];
    assert_eq!(
        apply_modifier_update(&mut tables, &removal_again)?,
        [],
        "a removal with nothing active reports no change"
    );
    Ok(())
}

#[test]
fn a_cleared_modifier_row_removes_its_modifier() -> TestResult {
    let mut tables = modifiers_with(&[Entry::new(
        RowStep::Next,
        Key::plain("0"),
        modifier_value(ACTIVE, 10, 1),
    )])?;
    let cleared = [Entry::new(RowStep::Next, Key::Missing, Value::Missing)];
    assert_eq!(
        apply_modifier_update(&mut tables, &cleared)?,
        [ModifierChangeSummary::new(
            ModifierChangeKind::Removed,
            0,
            10
        )]
    );
    Ok(())
}

#[test]
fn modifier_changes_only_cover_the_active_modifiers_table() -> TestResult {
    let mut tables = modifiers_with(&[Entry::new(
        RowStep::Next,
        Key::plain("0"),
        modifier_value(ACTIVE, 10, 1),
    )])?;
    tables.apply(
        StringTableMessage::Create,
        &create_body(
            "other",
            &[Entry::new(
                RowStep::Next,
                Key::plain("0"),
                modifier_value(ACTIVE, 99, 1),
            )],
            Layout::default(),
        ),
    )?;
    assert_eq!(tables.modifier_changes(tables.changes())?.len(), 0);
    Ok(())
}

#[test]
fn baseline_row_sources_distinguish_equal_payloads_and_keep_clear_identities() -> TestResult {
    let mut tables = StringTables::new(crate::support::PROTO_SET);
    let entry = |key: &str| Entry::new(RowStep::Next, Key::plain(key), Value::Bytes(vec![9]));
    tables.apply(
        StringTableMessage::Create,
        &create_body("other", &[entry("7")], Layout::default()),
    )?;
    tables.apply(
        StringTableMessage::Create,
        &create_body(
            "instancebaseline",
            &[entry("7"), entry("4"), entry("not_class")],
            Layout::default(),
        ),
    )?;
    assert_eq!(
        tables.instance_baseline_rows().collect::<Vec<_>>(),
        [
            InstanceBaselineRow {
                class_id: ClassId(7),
                table_id: TableId(1),
                row_index: RowIndex(0),
                value: [9].as_slice(),
            },
            InstanceBaselineRow {
                class_id: ClassId(4),
                table_id: TableId(1),
                row_index: RowIndex(1),
                value: [9].as_slice(),
            },
        ]
    );
    tables.apply(
        StringTableMessage::Update,
        &update_body(
            1,
            &[
                Entry::new(RowStep::Next, Key::Missing, Value::Missing),
                Entry::new(RowStep::Next, Key::Missing, Value::Bytes(vec![9])),
                Entry::new(RowStep::Next, Key::Missing, Value::Missing),
            ],
            Layout::default(),
        ),
    )?;
    assert_eq!(
        tables
            .instance_baseline_row_changes(tables.changes())
            .collect::<Vec<_>>(),
        [
            InstanceBaselineRowChange {
                class_id: ClassId(7),
                table_id: TableId(1),
                row_index: RowIndex(0),
                value: None,
            },
            InstanceBaselineRowChange {
                class_id: ClassId(4),
                table_id: TableId(1),
                row_index: RowIndex(1),
                value: Some([9].as_slice()),
            },
        ]
    );
    Ok(())
}
