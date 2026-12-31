use soular_analysis::{GameTick, LobbyPlayerSlot, MatchId, Metric, PlayerTotals, ReplayPlan};
use soular_corpus::Corpus;
use soular_demo::Demo;
use soular_demo::entities::{ClassFilter, EntityOptions, EntityView};
use soular_match_summary::{MatchSummary, PeriodicStats};
use soular_test_support::TestResult;
use soular_test_support::valve_names::PLAYER_CONTROLLER_CLASS_NAME;

const COUNTERS: [&str; 4] = [
    "m_PlayerDataGlobal.m_iHeroDamage",
    "m_PlayerDataGlobal.m_iHeroHealing",
    "m_PlayerDataGlobal.m_iObjectiveDamage",
    "m_PlayerDataGlobal.m_iLastHits",
];

#[test]
fn player_counter_history_matches_direct_entity_seeks_across_builds() -> TestResult {
    let corpus = Corpus::open_workspace()?;
    let plan = ReplayPlan::new(std::iter::empty::<Metric>()).with_player_counters();
    for match_id in [109_177_814, 135_713_754, 139_906_674] {
        let Some(demo) = corpus.selected_demo(MatchId(match_id))? else {
            continue;
        };
        let analysis = plan.open(&demo.path)?;
        let history = analysis
            .player_counters()
            .ok_or("missing player counters")?;
        assert_eq!(analysis.scan_statistics().entity_class_count, 2);
        let options = EntityOptions {
            classes: ClassFilter::only([PLAYER_CONTROLLER_CLASS_NAME]),
            ..Default::default()
        };
        let mut raw = Demo::open(&demo.path)?.into_entity_reader(options);
        let bounds = analysis.bounds();
        let duration = bounds.victory_tick.0 - bounds.first_tick.0;
        for offset in [
            duration + 16,
            duration + 1,
            duration,
            duration - 1,
            duration / 2,
            duration / 4,
        ] {
            let tick = GameTick(bounds.first_tick.0 + offset);
            raw.seek(tick)?;
            let entities = raw.entities().ok_or("missing raw entities")?;
            let schema = entities.schema();
            let class = schema
                .class_by_name(PLAYER_CONTROLLER_CLASS_NAME)
                .ok_or("no controller class")?;
            let slot_key = schema.field_key(PLAYER_CONTROLLER_CLASS_NAME, "m_unLobbyPlayerSlot")?;
            let team_key = schema.field_key(PLAYER_CONTROLLER_CLASS_NAME, "m_iTeamNum")?;
            let mut checked = 0;
            for entity in entities
                .entities_by_class(class.class_id)
                .filter(EntityView::is_visible)
            {
                if !matches!(
                    entity
                        .value(&team_key)
                        .and_then(|value| value.as_unsigned()),
                    Some(2 | 3)
                ) {
                    continue;
                }
                let Some(slot) = entity
                    .value(&slot_key)
                    .and_then(|slot| slot.as_unsigned())
                    .and_then(|slot| u32::try_from(slot).ok())
                    .filter(|slot| (1..u32::from(u8::MAX)).contains(slot))
                else {
                    continue;
                };
                let read = |name| -> TestResult<_> {
                    let key = schema.field_key(PLAYER_CONTROLLER_CLASS_NAME, name)?;
                    Ok(entity
                        .value(&key)
                        .and_then(|value| value.as_signed())
                        .and_then(|value| u32::try_from(value).ok()))
                };
                let expected = PlayerTotals {
                    hero_damage: read(COUNTERS[0])?,
                    hero_healing: read(COUNTERS[1])?,
                    objective_damage: read(COUNTERS[2])?,
                    last_hits: read(COUNTERS[3])?,
                };
                assert_eq!(
                    history.at(LobbyPlayerSlot(slot), tick),
                    Some(expected),
                    "{match_id} tick {tick}, slot {slot}"
                );
                checked += 1;
            }
            assert_eq!(checked, 12, "{match_id} tick {tick}");
        }
    }
    Ok(())
}

#[test]
fn healing_can_skip_an_intermediate_summary_value_between_publications() -> TestResult {
    let corpus = Corpus::open_workspace()?;
    let Some(demo) = corpus.selected_demo(MatchId(143_616_399))? else {
        return Ok(());
    };
    let analysis = ReplayPlan::new(std::iter::empty::<Metric>())
        .with_player_counters()
        .open(&demo.path)?;
    let counters = analysis
        .player_counters()
        .ok_or("missing player counters")?;
    let slot = LobbyPlayerSlot(2);
    for (tick, expected) in [(78_148, 7_809), (78_343, 8_522), (78_344, 8_543)] {
        assert_eq!(
            counters
                .at(slot, GameTick(tick))
                .and_then(|totals| totals.hero_healing),
            Some(expected),
            "tick {tick}"
        );
    }
    let summary = MatchSummary::read(&demo.path)?;
    let sample = periodic_sample(&summary, slot, 1_200)?;
    assert_eq!(sample.player_healing, 8_540);
    Ok(())
}

#[test]
fn disconnected_net_worth_tracks_six_geese_on_the_exact_tick() -> TestResult {
    let Some(demo) = Corpus::open_workspace()?.selected_demo(MatchId(160_535_042))? else {
        return Ok(());
    };
    let replay = ReplayPlan::new([Metric::PlayerNetWorth]).open(&demo.path)?;
    let history = replay.player_net_worth().ok_or("missing net worth")?;
    let slot = LobbyPlayerSlot(12);
    for (tick, expected) in [
        (99_541, 22_939),
        (99_542, 22_940),
        (99_555, 22_941),
        (99_578, 22_947),
        (99_579, 22_948),
        (99_870, 22_982),
    ] {
        let value = history
            .iter()
            .rfind(|row| row.player.lobby_player_slot == slot && row.tick <= GameTick(tick))
            .and_then(|row| row.net_worth);
        assert_eq!(value, Some(expected), "tick {tick}");
    }
    Ok(())
}

#[test]
fn connected_player_net_worth_can_lead_the_periodic_summary() -> TestResult {
    let corpus = Corpus::open_workspace()?;
    let Some(demo) = corpus.selected_demo(MatchId(147_028_618))? else {
        return Ok(());
    };
    let analysis = ReplayPlan::new([Metric::PlayerNetWorth]).open(&demo.path)?;
    let history = analysis.player_net_worth().ok_or("missing net worth")?;
    let slot = LobbyPlayerSlot(4);
    for (tick, expected) in [
        (48_417, 8_736),
        (48_418, 8_737),
        (48_450, 8_737),
        (48_466, 8_738),
    ] {
        let value = history
            .iter()
            .rfind(|row| row.player.lobby_player_slot == slot && row.tick <= GameTick(tick))
            .and_then(|row| row.net_worth);
        assert_eq!(value, Some(expected), "tick {tick}");
    }
    let summary = MatchSummary::read(&demo.path)?;
    let sample = periodic_sample(&summary, slot, 720)?;
    assert_eq!(sample.net_worth, 8_713);
    Ok(())
}

fn periodic_sample(
    summary: &MatchSummary,
    slot: LobbyPlayerSlot,
    seconds: u32,
) -> TestResult<&PeriodicStats> {
    let player = summary.player_by_slot(slot).ok_or("missing player")?;
    player
        .stats
        .iter()
        .find(|sample| sample.time_stamp_s == seconds)
        .ok_or_else(|| format!("missing sample for slot {slot} at {seconds} seconds").into())
}
