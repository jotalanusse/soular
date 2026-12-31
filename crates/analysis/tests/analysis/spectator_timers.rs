use std::io::BufReader;
use std::time::Duration;

use soular_analysis::{
    GameTick, HeroLife, LobbyPlayerSlot, MatchId, Metric, PlayerMetric, ReplayAnalysis, ReplayPlan,
};
use soular_corpus::{Corpus, CorpusDemo};
use soular_demo::Demo;
use soular_demo::entities::{ClassFilter, EntityOptions, EntityReader, FieldValue};
use soular_demo::frames::FrameReader;
use soular_demo::messages::MessageSource as _;
use soular_test_support::TestResult;
use soular_test_support::valve_names::PLAYER_CONTROLLER_CLASS_NAME;

const RULES: &str = "CCitadelGameRulesProxy";

pub(super) fn compare_recorded_death(
    replay: &ReplayAnalysis,
    recording: &CorpusDemo,
) -> TestResult {
    let mut reader = Demo::open(&recording.path)?.into_entity_reader(timer_entities());
    let one_second = super::ticks_in(replay, 1)?;
    for death in replay
        .player_series(PlayerMetric::Deaths)
        .ok_or("no player series")?
    {
        let sample = GameTick(
            death
                .tick
                .0
                .saturating_add(one_second)
                .min(replay.bounds().victory_tick.0),
        );
        reader.seek(sample)?;
        if check_published_timer(replay, &reader, sample, death.subject.lobby_player_slot)?
            .is_some_and(|seconds| seconds > 0)
        {
            return Ok(());
        }
    }
    Err(format!(
        "{} contained no scheduled respawn after a recorded death",
        recording.file_name()
    )
    .into())
}

#[test]
fn spectator_respawn_countdown_uses_only_the_received_replay_prefix() -> TestResult {
    let corpus = Corpus::open_workspace()?;
    let fixtures = [
        (
            109_177_814,
            [
                (8_635, 6, None),
                (8_640, 6, Some(8)),
                (9_151, 6, Some(0)),
                (9_156, 6, None),
                (81_345, 10, Some(36)),
                (82_064, 10, Some(36)),
                (82_781, 10, Some(36)),
                (141_345, 3, Some(80)),
                (144_302, 3, Some(34)),
                (144_303, 3, Some(14)),
            ]
            .as_slice(),
        ),
        (
            125_478_452,
            &[(9_219, 5, None), (9_223, 5, Some(8)), (9_734, 5, Some(0))],
        ),
        (
            139_906_674,
            &[
                (181_802, 1, None),
                (181_806, 1, Some(90)),
                (187_562, 1, Some(0)),
                (187_566, 1, None),
            ],
        ),
    ];
    for (match_id, ticks) in fixtures {
        let Some(demo) = corpus.selected_demo(MatchId(match_id))? else {
            continue;
        };
        let replay = ReplayPlan::new(std::iter::empty::<Metric>())
            .with_hero_states()
            .with_match_clock()
            .open(&demo.path)?;
        let mut reader = EntityReader::with_options(
            FrameReader::new(BufReader::new(soular_replay_file::reader(&demo.path)?))?,
            timer_entities(),
        )?;
        for &(tick, slot, expected) in ticks {
            reader.read_to_end_of(GameTick(tick))?;
            let seconds =
                check_published_timer(&replay, &reader, GameTick(tick), LobbyPlayerSlot(slot))?;
            assert_eq!(
                seconds, expected,
                "match {match_id}, slot {slot}, tick {tick}"
            );
        }
    }
    Ok(())
}

fn timer_entities() -> EntityOptions {
    EntityOptions {
        classes: ClassFilter::only([PLAYER_CONTROLLER_CLASS_NAME, RULES]),
        ..Default::default()
    }
}

fn check_published_timer(
    replay: &ReplayAnalysis,
    reader: &EntityReader<impl std::io::Read>,
    tick: GameTick,
    slot: LobbyPlayerSlot,
) -> TestResult<Option<u64>> {
    let entities = reader.entities().ok_or("missing entities")?;
    let schema = entities.schema();
    let class = schema
        .class_by_name(PLAYER_CONTROLLER_CLASS_NAME)
        .ok_or("missing controllers")?;
    let slot_key = schema.field_key(PLAYER_CONTROLLER_CLASS_NAME, "m_unLobbyPlayerSlot")?;
    let controller = entities
        .entities_by_class(class.class_id)
        .find(|c| c.value(&slot_key).and_then(|v| v.as_unsigned()) == Some(u64::from(slot.0)))
        .ok_or("missing slot")?;
    let alive = controller
        .value(&schema.field_key(PLAYER_CONTROLLER_CLASS_NAME, "m_PlayerDataGlobal.m_bAlive")?);
    let Some(FieldValue::Bool(alive)) = alive else {
        return Err("missing alive flag".into());
    };
    let deadline = controller
        .value(&schema.field_key(
            PLAYER_CONTROLLER_CLASS_NAME,
            "m_PlayerDataGlobal.m_flRespawnTime",
        )?)
        .and_then(|v| v.as_float())
        .ok_or("missing respawn deadline")?;
    let rules_class = schema.class_by_name(RULES).ok_or("missing rules")?;
    let rules = entities
        .entities_by_class(rules_class.class_id)
        .next()
        .ok_or("missing rules entity")?;
    let paused = rules.value(&schema.field_key(RULES, "m_pGameRules.m_bGamePaused")?);
    let Some(FieldValue::Bool(paused)) = paused else {
        return Err("missing pause flag".into());
    };
    let rule_tick = |name| -> TestResult<u32> {
        Ok(u32::try_from(
            rules
                .value(&schema.field_key(RULES, name)?)
                .and_then(|v| v.as_signed())
                .ok_or("missing clock tick")?,
        )?)
    };
    let mut server_tick = reader
        .message_reader()
        .server_start_tick()
        .ok_or("missing start")?
        .0
        + tick.0;
    if paused {
        server_tick = server_tick.min(rule_tick("m_pGameRules.m_nPauseStartTick")?);
    }
    let running_ticks = server_tick - rule_tick("m_pGameRules.m_nTotalPausedTicks")?;
    let now = f64::from(running_ticks)
        * f64::from(reader.tick_interval_seconds().ok_or("missing interval")?);
    let seconds = (!alive && deadline > 0.0).then(|| (f64::from(deadline) - now).ceil());
    let seconds = seconds
        .map(|s| Duration::try_from_secs_f64(s.max(0.0)))
        .transpose()?
        .map(|d| d.as_secs());
    let life = replay
        .hero_states()
        .and_then(|states| states.at(slot, tick))
        .ok_or("missing hero frame")?
        .life;
    let clock = replay.match_clock().ok_or("missing match clock")?;
    let expected_life = if alive {
        HeroLife::Alive
    } else {
        HeroLife::Dead {
            respawn_time: (deadline > 0.0).then_some(deadline),
        }
    };
    assert_eq!(
        life,
        expected_life,
        "match {:?}, slot {slot:?}, tick {tick:?}",
        replay.match_id()
    );
    assert_eq!(
        f64::from(clock.game_time_at(tick)).to_bits(),
        now.to_bits(),
        "game time at {tick:?}"
    );
    assert_eq!(
        life.respawn_seconds(clock.game_time_at(tick))
            .map(|seconds| Duration::from_secs_f32(seconds.ceil()).as_secs()),
        seconds,
        "match {:?}, slot {slot:?}, tick {tick:?}",
        replay.match_id()
    );
    Ok(seconds)
}

#[test]
fn recorded_ability_upgrades_witchmail_and_refresher_revise_running_cooldowns() -> TestResult {
    let corpus = Corpus::open_workspace()?;
    let plan = ReplayPlan::new(std::iter::empty::<Metric>())
        .with_ability_cooldowns()
        .with_match_clock();
    let fixtures = [
        (
            135_713_754,
            [
                (11_000, 3, 0, 5.109_375_f32, 3.193_359_4_f32),
                (156_003, 1, 1, 7.606_445_3, 3.606_445_3),
            ]
            .as_slice(),
        ),
        (139_906_674, &[(122_786, 10, 3, 121.515_625, 0.0)]),
    ];
    for (match_id, samples) in fixtures {
        let Some(demo) = corpus.selected_demo(MatchId(match_id))? else {
            continue;
        };
        let replay = plan.open(&demo.path)?;
        let states = replay.hero_states().ok_or("missing hero states")?;
        let clock = replay.match_clock().ok_or("missing clock")?;
        for &(tick, player, ability, before, after) in samples {
            let now = clock.game_time_at(GameTick(tick));
            for (at, expected) in [(tick - 1, before), (tick, after)] {
                let timer = states.cooldowns(LobbyPlayerSlot(player), GameTick(at))[ability]
                    .ok_or("missing timer")?;
                assert_eq!(
                    timer.remaining_seconds(now).to_bits(),
                    expected.to_bits(),
                    "match {match_id}, tick {at}"
                );
            }
        }
    }
    Ok(())
}
