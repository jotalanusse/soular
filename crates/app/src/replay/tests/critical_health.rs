use std::num::NonZeroU32;

use soular_analysis::{GameTick, Health, HeroFrame, HeroLife, LobbyPlayerSlot, MatchId};
use soular_corpus::{Corpus, CorpusDemo};
use soular_demo::Demo;
use soular_demo::entities::{ClassFilter, EntityOptions, EntityReader};
use soular_demo::messages::MessageSource as _;
use soular_game_data::{Gameplay, LowHealthRule};
use soular_test_support::TestResult;
use soular_test_support::valve_names::PLAYER_CONTROLLER_CLASS_NAME;

use super::{shared_replay, summary};
use crate::replay::model::PreparedReplay;
use crate::replay::model::health::HealthLevel;

pub(super) fn check(demo: &CorpusDemo, prepared: &PreparedReplay) -> TestResult {
    let game = Gameplay::from_game_version(prepared.game_version).ok_or("missing gameplay")?;
    let states = prepared.hero_states();
    let mut reader = Demo::open(&demo.path)?.into_entity_reader(EntityOptions {
        classes: ClassFilter::only([PLAYER_CONTROLLER_CLASS_NAME]),
        ..Default::default()
    });
    let mut found = [false; 2];
    for player in &prepared.roster {
        let slot = player.player.lobby_player_slot;
        let hero = player.hero.ok_or("missing roster hero")?.id();
        let rule = game.low_health_rule(hero).ok_or("missing hero rule")?;
        for pair in states.changes(slot).windows(2) {
            let [(.., Some(before)), (tick, Some(after))] = pair else {
                continue;
            };
            let (Some(old), Some(new)) = (living_band(*before, rule), living_band(*after, rule))
            else {
                continue;
            };
            if old == new || found[usize::from(new)] {
                continue;
            }
            let previous = GameTick(
                tick.0
                    .checked_sub(1)
                    .ok_or("invalid transition at origin")?,
            );
            reader.seek(previous)?;
            assert_eq!(
                published_health(&reader, slot)?,
                before.spectator_health,
                "{} {slot:?} {previous:?}",
                demo.file_name()
            );
            reader.read_to_end_of(*tick)?;
            assert_eq!(
                published_health(&reader, slot)?,
                after.spectator_health,
                "{} {slot:?} {tick:?}",
                demo.file_name()
            );
            found[usize::from(new)] = true;
            if found == [true; 2] {
                break;
            }
        }
        if found == [true; 2] {
            break;
        }
    }
    assert_eq!(
        found,
        [true; 2],
        "{} lacked an entry or recovery",
        demo.file_name()
    );
    Ok(())
}

#[test]
fn critical_entry_and_recovery_match_raw_controller_ticks_in_each_recorded_build() -> TestResult {
    summary::assert_passed("critical health", |report| &report.critical_health)
}

#[test]
fn critical_health_switches_on_the_recorded_health_and_maximum_health_ticks() -> TestResult {
    let corpus = Corpus::open_workspace()?;
    let cases = [
        (
            109_177_814,
            2,
            [(101_603, 295, 2390, false), (101_604, 240, 2390, true)].as_slice(),
        ),
        (
            135_713_754,
            5,
            &[
                (186_008, 662, 3832, false),
                (186_009, 369, 3832, true),
                (186_014, 369, 3832, true),
                (186_015, 369, 3684, false),
            ],
        ),
        (
            139_906_674,
            1,
            &[(181_583, 340, 3319, false), (181_584, 325, 3319, true)],
        ),
    ];
    for (id, slot, samples) in cases {
        let Some(demo) = corpus.selected_demo(MatchId(id))? else {
            continue;
        };
        let prepared = shared_replay(&demo)?.replay;
        let game = Gameplay::from_game_version(prepared.game_version).ok_or("missing gameplay")?;
        let slot = LobbyPlayerSlot(slot);
        let hero = prepared
            .named_player(slot)
            .and_then(|entry| entry.hero)
            .ok_or("missing witness hero")?;
        let rule = game.low_health_rule(hero.id()).ok_or("missing hero rule")?;
        for &(tick, current, maximum, critical) in samples {
            let frame = prepared
                .hero_states()
                .at(slot, GameTick(tick))
                .ok_or("missing witness frame")?;
            assert_eq!(
                frame.spectator_health,
                Health {
                    current,
                    maximum: NonZeroU32::new(maximum)
                },
                "match {id} tick {tick}"
            );
            assert_eq!(
                living_band(frame, rule),
                Some(critical),
                "match {id} tick {tick}"
            );
        }
    }
    Ok(())
}

fn living_band(frame: HeroFrame, rule: LowHealthRule) -> Option<bool> {
    (frame.life == HeroLife::Alive
        && frame.spectator_health.current > 0
        && frame.spectator_health.maximum.is_some())
    .then(|| HealthLevel::new(frame.spectator_health, Some(rule)) == HealthLevel::Critical)
}

fn published_health(
    reader: &EntityReader<impl std::io::Read>,
    slot: LobbyPlayerSlot,
) -> TestResult<Health> {
    let entities = reader.entities().ok_or("missing entities")?;
    let schema = entities.schema();
    let class = schema
        .class_by_name(PLAYER_CONTROLLER_CLASS_NAME)
        .ok_or("missing controllers")?;
    let slot_key = schema.field_key(PLAYER_CONTROLLER_CLASS_NAME, "m_unLobbyPlayerSlot")?;
    let controller = entities
        .entities_by_class(class.class_id)
        .find(|entity| {
            entity.value(&slot_key).and_then(|v| v.as_unsigned()) == Some(u64::from(slot.0))
        })
        .ok_or("missing player")?;
    let read = |key| -> TestResult<u32> {
        let key = schema.field_key(PLAYER_CONTROLLER_CLASS_NAME, key)?;
        Ok(u32::try_from(
            controller
                .value(&key)
                .and_then(|v| v.as_signed())
                .ok_or("missing controller health")?,
        )?)
    };
    Ok(Health {
        current: read("m_PlayerDataGlobal.m_iHealth")?,
        maximum: NonZeroU32::new(read("m_PlayerDataGlobal.m_iHealthMax")?),
    })
}
