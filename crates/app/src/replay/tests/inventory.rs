use std::collections::BTreeSet;

use soular_analysis::{
    GameTick, Inventories, InventorySlot, LobbyPlayerSlot, MatchTeam, Metric, Player, ReplayPlan,
    Team,
};
use soular_corpus::{Corpus, CorpusDemo, DemoSelection, try_in_parallel};
use soular_demo::Demo;
use soular_demo::entities::{ClassFilter, Entities, EntityOptions};
use soular_demo::ids::StringToken;
use soular_demo::messages::MessageSource as _;
use soular_demo::protos::{CCitadelUserMsgFlexSlotUnlocked, ProtoSet, decode};
use soular_game_data::{Definition, DefinitionName, Gameplay, ItemTier};
use soular_test_support::TestResult;
use soular_test_support::valve_names::PLAYER_CONTROLLER_CLASS_NAME as CONTROLLER;

#[test]
fn every_build_resolves_shop_artwork_hud_tiers_and_inventory_notifications() -> TestResult {
    for build in Gameplay::game_versions() {
        let gameplay = Gameplay::from_game_version(build).ok_or("missing gameplay")?;
        let protos = ProtoSet::from_game_version(build).ok_or("missing protocol")?;
        for name in [
            "CCitadelUserMsg_FlexSlotUnlocked",
            "CCitadelUserMessage_ItemPurchaseNotification",
        ] {
            assert!(
                protos.message_ids_by_type_name(name).next().is_some(),
                "{build}: {name}"
            );
        }
        let images = crate::artwork::shop_item_images(build);
        assert!(!images.is_empty(), "{build} has no shop images");
        for image in images {
            let name = image.definition.as_str();
            let tier = gameplay
                .definition(DefinitionName::new(name))
                .and_then(Definition::item_tier)
                .and_then(ItemTier::level);
            assert!(tier.is_some(), "{build}: {name} has no sortable item tier");
            assert!(
                crate::artwork::artwork_path(image.path).is_some(),
                "{build}: {name} has no embedded icon"
            );
        }
    }
    Ok(())
}

#[test]
fn every_recording_keeps_published_inventory_order_and_unlock_ticks() -> TestResult {
    let demos = Corpus::open_workspace()?.present_demos(DemoSelection::All)?;
    try_in_parallel(&demos, |demo| -> TestResult {
        check_recording(demo).map_err(|error| format!("{}: {error}", demo.file_name()).into())
    })?;
    Ok(())
}

fn check_recording(demo: &CorpusDemo) -> TestResult {
    let replay = ReplayPlan::new([Metric::Roster])
        .with_inventories()
        .open(&demo.path)?;
    let inventory = replay.inventories().ok_or("no inventory history")?;
    let images = crate::artwork::shop_item_images(replay.game_version());
    for owner in replay.roster().ok_or("missing roster")? {
        for (tick, items) in inventory.item_changes(owner.player.lobby_player_slot) {
            for id in items {
                let index = images
                    .binary_search_by_key(id, |image| image.id)
                    .map_err(|_| format!("item {id} at {tick} lacks shop artwork"))?;
                assert!(crate::artwork::artwork_path(images[index].path).is_some());
                assert!(
                    images[index]
                        .name_english
                        .as_deref()
                        .is_some_and(|name| !name.trim().is_empty()),
                    "{} at {tick} lacks an English item name",
                    images[index].definition
                );
            }
        }
    }
    let bounds = replay.bounds();
    let mut messages = Demo::open(&demo.path)?.into_message_reader();
    let ids = |name| {
        messages
            .proto_set()
            .message_ids_by_type_name(name)
            .collect::<BTreeSet<_>>()
    };
    let unlock = ids("CCitadelUserMsg_FlexSlotUnlocked");
    let purchase = ids("CCitadelUserMessage_ItemPurchaseNotification");
    assert!(!unlock.is_empty() && !purchase.is_empty());
    let mut samples = vec![
        bounds.first_tick,
        bounds.victory_tick,
        GameTick(bounds.first_tick.0.midpoint(bounds.victory_tick.0)),
    ];
    let mut first_purchase = true;
    let mut masks = [0_u16; 2];
    while let Some(header) = messages.next_header()? {
        let Some(tick) = header.tick.game_tick() else {
            continue;
        };
        if tick > bounds.victory_tick {
            break;
        }
        if unlock.contains(&header.message_id) {
            let event = decode::<CCitadelUserMsgFlexSlotUnlocked>(messages.read_body()?)?;
            let team = Team::from_signed(event.team_number.ok_or("no team in unlock")?);
            let side = team
                .and_then(MatchTeam::from_team)
                .ok_or("invalid unlock team")?;
            let mask = &mut masks[side.index()];
            *mask |= u16::try_from(event.flexslot_unlocked.ok_or("missing awarded slot")?)?;
            assert_eq!(
                inventory.capacity_at(side, tick),
                Some(9 + mask.count_ones() as usize),
                "{} {tick} {side:?}",
                demo.file_name()
            );
            samples.extend([GameTick(tick.0.saturating_sub(1)), tick]);
        } else if first_purchase
            && tick >= bounds.first_tick
            && purchase.contains(&header.message_id)
        {
            samples.extend([GameTick(tick.0.saturating_sub(1)), tick]);
            first_purchase = false;
        }
    }
    drop(messages);
    samples.sort_unstable();
    samples.dedup();
    let mut reader = Demo::open(&demo.path)?.into_entity_reader(EntityOptions {
        classes: ClassFilter::only([CONTROLLER, "CCitadelTeam"]),
        ..Default::default()
    });
    for group in samples.chunk_by(|a, b| b.0 - a.0 == 1).rev() {
        for &tick in group {
            if tick == group[0] {
                reader.seek(tick)?;
            } else {
                reader.read_to_end_of(tick)?;
            }
            check_slots(
                inventory,
                reader.entities().ok_or("no entities")?,
                tick,
                demo,
            )?;
        }
    }
    Ok(())
}

fn check_slots(
    history: &Inventories,
    entities: &Entities,
    tick: GameTick,
    demo: &CorpusDemo,
) -> TestResult {
    let schema = entities.schema();
    let roster = schema.class_by_name(CONTROLLER).ok_or("no controllers")?;
    let teams = schema.class_by_name("CCitadelTeam").ok_or("no teams")?;
    let team_number = schema.field_key("CCitadelTeam", "m_iTeamNum")?;
    let unlocked = schema.field_key("CCitadelTeam", "m_nFlexSlotsUnlocked")?;
    let mut masks = [None; 2];
    for entity in entities.entities_by_class(teams.class_id) {
        let Some(side) = entity
            .value(&team_number)
            .and_then(|v| v.as_unsigned())
            .and_then(|v| u32::try_from(v).ok())
            .and_then(|v| MatchTeam::from_team(Team(v)))
        else {
            continue;
        };
        let mask = entity
            .value(&unlocked)
            .and_then(|v| v.as_unsigned())
            .ok_or("missing team mask")?;
        masks[side.index()] = Some(mask);
        assert_eq!(
            history.capacity_at(side, tick),
            Some(9 + mask.count_ones() as usize),
            "{} {tick}",
            demo.file_name()
        );
    }
    let items = "m_PlayerDataGlobal.m_vecUpgrades";
    let total = schema.field_key(CONTROLLER, items)?;
    let team = schema.field_key(CONTROLLER, "m_iTeamNum")?;
    let slot = schema.field_key(CONTROLLER, "m_unLobbyPlayerSlot")?;
    for entity in entities
        .entities_by_class(roster.class_id)
        .filter(soular_demo::entities::EntityView::is_visible)
    {
        let unsigned = |key: &soular_demo::entities::FieldKey| {
            entity
                .value(key)
                .and_then(|v| v.as_unsigned())
                .ok_or("missing controller field")
        };
        let Some(team) = MatchTeam::from_team(Team(u32::try_from(unsigned(&team)?)?)) else {
            continue;
        };
        let player = Player {
            team,
            lobby_player_slot: LobbyPlayerSlot(u32::try_from(unsigned(&slot)?)?),
        };
        let actual = history.slots_at(player, tick);
        let item_count = usize::try_from(unsigned(&total)?)?;
        assert!(
            item_count <= actual.len(),
            "{} {tick}: {item_count} owned items",
            demo.file_name()
        );
        let mask = masks[team.index()].ok_or("missing team mask")?;
        for (index, actual) in actual.into_iter().enumerate() {
            let expected = if index < item_count {
                let key = schema.field_key(CONTROLLER, &format!("{items}.{index}"))?;
                InventorySlot::Item(StringToken(u32::try_from(unsigned(&key)?)?))
            } else if index < 9 || mask & (1 << (index - 8)) != 0 {
                InventorySlot::Empty
            } else {
                InventorySlot::Locked
            };
            assert_eq!(
                actual,
                expected,
                "{} {player:?} {tick} slot {index}",
                demo.file_name()
            );
        }
    }
    Ok(())
}
