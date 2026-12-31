use soular_analysis::{AbilityCooldown, GameTick, LobbyPlayerSlot, MatchId, Metric, ReplayPlan};
use soular_corpus::Corpus;
use soular_demo::Demo;
use soular_demo::entities::{ClassFilter, EntityOptions};
use soular_demo::messages::MessageSource as _;
use soular_test_support::TestResult;
use soular_test_support::valve_names::PLAYER_CONTROLLER_CLASS_NAME;

#[test]
fn pawn_health_matches_death_and_return_ticks_across_builds() -> TestResult {
    let corpus = Corpus::open_workspace()?;
    for (match_id, death, respawn, health) in [
        (109_177_814, 9_219, 9_735, 1070),
        (135_713_754, 40_777, 42_013, 1783),
        (139_906_674, 181_802, 187_562, 3319),
    ] {
        let Some(demo) = corpus.selected_demo(MatchId(match_id))? else {
            continue;
        };
        let replay = ReplayPlan::new(std::iter::empty::<Metric>())
            .with_hero_states()
            .open(&demo.path)?;
        let states = replay.hero_states().ok_or("missing hero history")?;
        let sample = |tick| {
            states
                .at(LobbyPlayerSlot(1), GameTick(tick))
                .and_then(|frame| frame.pawn)
                .ok_or("missing hero pawn")
        };
        assert!(sample(death - 1)?.is_alive, "match {match_id}");
        for tick in [death, respawn - 1] {
            let frame = sample(tick)?;
            assert!(!frame.is_alive, "match {match_id}, tick {tick}");
            assert_eq!(frame.health.current, 0);
        }
        let returned = sample(respawn)?;
        assert!(returned.is_alive);
        assert_eq!(returned.health.current, health);
    }
    Ok(())
}

#[test]
fn recorded_health_and_pauses_use_the_replay_tick() -> TestResult {
    let Some(demo) = Corpus::open_workspace()?.regression_demo()? else {
        return Ok(());
    };
    let replay = ReplayPlan::new(std::iter::empty::<Metric>())
        .with_hero_states()
        .with_match_clock()
        .open(&demo.path)?;
    let clock = replay.match_clock().ok_or("missing match clock")?;
    let states = replay.hero_states().ok_or("missing hero history")?;
    let sample = |tick| {
        states
            .at(LobbyPlayerSlot(1), GameTick(tick))
            .and_then(|frame| frame.pawn)
            .ok_or("missing slot 1 state")
    };
    assert_eq!(sample(2226)?.health.current, 867);
    assert_eq!(sample(2227)?.health.current, 868);
    for tick in [61_851, 63_561, 65_271] {
        assert_eq!(
            clock.game_time_at(GameTick(tick)).to_bits(),
            1018.875_f32.to_bits()
        );
    }
    assert_eq!(
        (clock.game_time_at(GameTick(65_386)) - clock.game_time_at(GameTick(65_322))).to_bits(),
        1.0_f32.to_bits()
    );
    Ok(())
}

#[test]
fn signature_cooldowns_begin_and_expire_on_recorded_match_ticks() -> TestResult {
    let corpus = Corpus::open_workspace()?;
    let plan = ReplayPlan::new([Metric::Roster])
        .with_ability_cooldowns()
        .with_match_clock();
    for (match_id, start, expiry, deadline) in [
        (109_177_814, 2_150, 3_046, 110.5),
        (135_713_754, 4_719, 5_039, 131.1875),
        (139_906_674, 15_374, 15_758, 295.8125),
    ] {
        let Some(demo) = corpus.selected_demo(MatchId(match_id))? else {
            continue;
        };
        let replay = plan.open(&demo.path)?;
        let states = replay.hero_states().ok_or("missing hero history")?;
        let clock = replay.match_clock().ok_or("missing match clock")?;
        for player in replay.roster().ok_or("no roster")? {
            let slot = player.player.lobby_player_slot;
            let timers = states.cooldowns(slot, GameTick(90_000));
            assert!(timers.iter().all(Option::is_some), "{match_id}, {slot:?}");
        }
        let timer = |tick| states.cooldowns(LobbyPlayerSlot(1), GameTick(tick))[0];
        let expected = AbilityCooldown::EndsAt(deadline);
        assert_eq!(timer(start - 1), Some(AbilityCooldown::Ready), "{match_id}");
        assert_eq!(timer(start), Some(expected), "{match_id}");
        assert_eq!(timer(expiry - 1), Some(expected), "{match_id}");
        assert_eq!(
            expected
                .remaining_seconds(clock.game_time_at(GameTick(expiry - 1)))
                .to_bits(),
            0.015_625_f32.to_bits(),
            "{match_id}"
        );
        assert_eq!(
            expected
                .remaining_seconds(clock.game_time_at(GameTick(expiry)))
                .to_bits(),
            0.0_f32.to_bits(),
            "{match_id}"
        );
    }
    Ok(())
}

#[test]
fn kill_streak_changes_on_the_tick_published_by_the_controller() -> TestResult {
    let corpus = Corpus::open_workspace()?;
    for (id, slot, samples) in [
        (109_177_814, 2, [(94_654, 2), (94_655, 3)].as_slice()),
        (135_713_754, 5, &[(172_462, 2), (172_463, 3)]),
        (
            139_906_674,
            1,
            &[(86_279, 2), (86_280, 3), (181_801, 7), (181_802, 0)],
        ),
    ] {
        let Some(demo) = corpus.selected_demo(MatchId(id))? else {
            continue;
        };
        let replay = ReplayPlan::new(std::iter::empty::<Metric>())
            .with_hero_states()
            .open(&demo.path)?;
        let states = replay.hero_states().ok_or("missing hero states")?;
        let mut reader = Demo::open(&demo.path)?.into_entity_reader(EntityOptions {
            classes: ClassFilter::only([PLAYER_CONTROLLER_CLASS_NAME]),
            ..Default::default()
        });
        for &(tick, expected) in samples {
            let tick = GameTick(tick);
            reader.read_to_end_of(tick)?;
            let entities = reader.entities().ok_or("missing entities")?;
            let schema = entities.schema();
            let class = schema
                .class_by_name(PLAYER_CONTROLLER_CLASS_NAME)
                .ok_or("missing controllers")?;
            let slot_key = schema.field_key(PLAYER_CONTROLLER_CLASS_NAME, "m_unLobbyPlayerSlot")?;
            let streak_key = schema.field_key(
                PLAYER_CONTROLLER_CLASS_NAME,
                "m_PlayerDataGlobal.m_iKillStreak",
            )?;
            let published = entities
                .entities_by_class(class.class_id)
                .find(|entity| {
                    entity.value(&slot_key).and_then(|v| v.as_unsigned()) == Some(u64::from(slot))
                })
                .and_then(|entity| entity.value(&streak_key))
                .and_then(|value| value.as_signed())
                .ok_or("missing published kill streak")?;
            assert_eq!(
                published, expected,
                "match {id}, slot {slot}, tick {tick:?}"
            );
            let hero = states
                .at(LobbyPlayerSlot(slot), tick)
                .ok_or("missing hero")?;
            assert_eq!(
                i64::from(hero.kill_streak),
                published,
                "match {id}, slot {slot}, tick {tick:?}"
            );
        }
    }
    Ok(())
}
