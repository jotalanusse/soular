use soular_analysis::{
    BridgeBuffKind::{Casting, Gun, Movement, Survival},
    GameTick, Lane, LobbyPlayerSlot, MatchEventKind, MatchId, MatchTeam, Metric, ObjectiveKind,
    ReplayPlan, RiftPhase, WorldEventKind, WorldPosition,
};
use soular_corpus::Corpus;
use soular_test_support::TestResult;

const BRIDGE_SITES: [WorldPosition; 2] = [
    WorldPosition {
        x_units: -3936.0,
        y_units: 136.0,
        z_units: 912.0,
    },
    WorldPosition {
        x_units: 3936.0,
        y_units: -128.0,
        z_units: 912.0,
    },
];

#[test]
fn objective_history_matches_recorded_rift_phases_bridge_pickups_and_rewards() -> TestResult {
    let Some(recording) = Corpus::open_workspace()?.regression_demo()? else {
        return Ok(());
    };
    let analysis = ReplayPlan::new(std::iter::empty::<Metric>())
        .with_world_objectives(BRIDGE_SITES)
        .with_transcript()
        .open(&recording.path)?;
    let world = analysis.world_objectives().ok_or("no world objectives")?;
    let at = |tick| {
        world
            .frame_at(GameTick(tick))
            .ok_or("tick outside world history")
    };
    let kinds = |tick| -> TestResult<Vec<_>> {
        Ok(at(tick)?
            .bridge_buffs
            .iter()
            .map(|buff| (buff.position, buff.kind))
            .collect())
    };
    let [west, east] = BRIDGE_SITES;
    assert_eq!(kinds(19_201)?, []);
    for (tick, expected) in [
        (19_202, &[(west, Survival), (east, Casting)][..]),
        (19_283, &[(west, Survival), (east, Casting)][..]),
        (19_284, &[(east, Casting)][..]),
        (23_094, &[(east, Casting)][..]),
        (23_095, &[][..]),
        (38_402, &[(west, Movement), (east, Gun)][..]),
        (39_856, &[(east, Gun)][..]),
        (44_169, &[][..]),
    ] {
        assert_eq!(kinds(tick)?, expected, "bridge state at tick {tick}");
    }
    assert_eq!(kinds(19_202)?, [(west, Survival), (east, Casting)]);

    for (emerging, open, close, x_units) in [
        (49_033, 49_034, 50_399, -7648.0),
        (127_767, 128_766, 129_745, 7648.0),
    ] {
        for (tick, phase) in [
            (close, None),
            (close - 1, Some(RiftPhase::Contestable)),
            (open, Some(RiftPhase::Contestable)),
            (open - 1, Some(RiftPhase::Emerging)),
            (emerging, Some(RiftPhase::Emerging)),
            (emerging - 1, None),
        ] {
            let rift = at(tick)?.rift;
            assert_eq!(rift.map(|rift| rift.phase), phase, "Rift at tick {tick}");
            if let Some(rift) = rift {
                assert_eq!(
                    rift.position,
                    WorldPosition {
                        x_units,
                        y_units: 0.0,
                        z_units: 420.0
                    }
                );
            }
        }
        assert!(
            world
                .events()
                .iter()
                .any(|event| event.tick == GameTick(open)
                    && event.kind == WorldEventKind::RiftOpened)
        );
    }

    assert_eq!(at(109_255)?.rejuvenators, []);
    assert_eq!(at(109_256)?.rejuvenators.len(), 3);
    assert_eq!(
        world
            .events()
            .iter()
            .filter(|event| event.tick == GameTick(109_256)
                && event.kind == WorldEventKind::RejuvenatorDescending)
            .count(),
        1
    );
    assert_eq!(at(110_408)?.rejuvenators.len(), 2);
    assert_eq!(at(110_421)?.rejuvenators.len(), 1);
    assert_eq!(at(110_426)?.rejuvenators, []);
    verify_camp_clears_and_reopens(world)?;
    verify_transcript(&analysis)
}

fn verify_transcript(analysis: &soular_analysis::ReplayAnalysis) -> TestResult {
    let events = analysis.transcript().ok_or("no transcript")?;
    assert!(events.is_sorted_by_key(|event| event.tick));
    assert!(events.iter().all(|event| {
        (analysis.bounds().first_tick..=analysis.bounds().victory_tick).contains(&event.tick)
    }));
    let at = |tick| {
        events
            .iter()
            .filter(move |event| event.tick == GameTick(tick))
            .map(|event| event.kind)
    };
    for (tick, buff, slot) in [
        (19_284, Survival, 12),
        (23_095, Casting, 1),
        (39_856, Movement, 9),
        (44_169, Gun, 9),
    ] {
        assert!(
            at(tick).any(|event| matches!(event,
                MatchEventKind::BridgeBuffPickedUp { player, buff: found }
                    if found == buff && player.lobby_player_slot == LobbyPlayerSlot(slot)
            )),
            "bridge pickup at {tick}: {:?}",
            at(tick).collect::<Vec<_>>()
        );
    }
    assert!(at(21_594).any(|event| matches!(
        event,
        MatchEventKind::SoulBagPickedUp {
            player: Some(_),
            souls: Some(119)
        }
    )));
    for tick in [109_768, 109_781, 109_786] {
        assert!(at(tick).any(|event| matches!(
            event,
            MatchEventKind::RejuvenatorClaimed { player: Some(_) }
        )));
    }
    for tick in [50_399, 129_745] {
        assert!(at(tick).any(|event| matches!(
            event,
            MatchEventKind::RiftWon {
                team: MatchTeam::Amber
            }
        )));
    }
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(event.kind, MatchEventKind::HeroKilled { .. }))
            .count(),
        136
    );
    assert!(events.iter().any(|event| matches!(event.kind,
        MatchEventKind::HeroKilled { victim, killer: Some(killer) } if victim.team != killer.team
    )));
    Ok(())
}

fn verify_camp_clears_and_reopens(world: &soular_analysis::WorldObjectives) -> TestResult {
    let camp = WorldPosition {
        x_units: -1296.9467,
        y_units: 928.0,
        z_units: 384.010_86,
    };
    for (tick, is_live) in [
        (13_665, true),
        (13_664, false),
        (8_224, false),
        (8_223, true),
        (7_683, true),
        (7_682, false),
    ] {
        assert_eq!(
            world
                .frame_at(GameTick(tick))
                .ok_or("tick outside world history")?
                .live_camps
                .contains(&camp),
            is_live,
            "camp at tick {tick}"
        );
    }
    Ok(())
}

#[test]
fn rifts_that_expire_without_a_winner_disappear_at_the_recorded_reset() -> TestResult {
    let corpus = Corpus::open_workspace()?;
    let plan = ReplayPlan::new(std::iter::empty::<Metric>())
        .with_world_objectives([])
        .with_transcript();
    for (match_id, open, reset) in [
        (109_177_814, 98_754, 102_595),
        (110_544_981, 49_245, 53_086),
        (123_897_931, 129_454, 133_295),
        (127_999_033, 71_557, 75_398),
        (131_917_317, 72_415, 76_256),
        (132_004_597, 194_254, 198_095),
    ] {
        let Some(recording) = corpus.selected_demo(MatchId(match_id))? else {
            continue;
        };
        let analysis = plan.open(&recording.path)?;
        let world = analysis.world_objectives().ok_or("no world objectives")?;
        for (tick, expected) in [
            (reset + 1, None),
            (reset, None),
            (reset - 1, Some(RiftPhase::Contestable)),
            (open, Some(RiftPhase::Contestable)),
        ] {
            let frame = world
                .frame_at(GameTick(tick))
                .ok_or("tick outside world history")?;
            assert_eq!(
                frame.rift.map(|rift| rift.phase),
                expected,
                "{match_id}: {tick}"
            );
        }
        let events = analysis.transcript().ok_or("no transcript")?;
        assert!(
            events.iter().all(|event| {
                event.tick != GameTick(reset)
                    || !matches!(event.kind, MatchEventKind::RiftWon { .. })
            }),
            "{match_id}: an expired Rift has no winner"
        );
        assert_eq!(
            world
                .events()
                .iter()
                .filter(|event| event.kind == WorldEventKind::RiftOpened
                    && (GameTick(open)..=GameTick(reset)).contains(&event.tick))
                .map(|event| event.tick)
                .collect::<Vec<_>>(),
            [GameTick(open)],
            "{match_id}: Rift openings"
        );
    }
    Ok(())
}

#[test]
fn structures_use_the_target_team_lane_and_first_patron_phase_at_the_loss_message() -> TestResult {
    let corpus = Corpus::open_workspace()?;
    let plan = ReplayPlan::new(std::iter::empty::<Metric>()).with_world_objectives(BRIDGE_SITES);
    for match_id in [135_713_754, 110_397_592] {
        let Some(recording) = corpus.selected_demo(MatchId(match_id))? else {
            continue;
        };
        let analysis = plan.open(&recording.path)?;
        let world = analysis.world_objectives().ok_or("no world objectives")?;
        let losses = world.structure_losses();
        assert!(losses.windows(2).all(|pair| pair[0].tick <= pair[1].tick));
        assert!(
            losses
                .iter()
                .all(|loss| loss.tick < analysis.bounds().victory_tick)
        );
        if match_id == 135_713_754 {
            for (tick, kind, owner, lane) in [
                (
                    22_349,
                    ObjectiveKind::Guardian,
                    MatchTeam::Sapphire,
                    Some(1),
                ),
                (53_069, ObjectiveKind::Walker, MatchTeam::Sapphire, Some(1)),
                (
                    117_362,
                    ObjectiveKind::BaseGuardian,
                    MatchTeam::Amber,
                    Some(1),
                ),
                (
                    163_251,
                    ObjectiveKind::DestroyableBuilding,
                    MatchTeam::Amber,
                    None,
                ),
                (205_760, ObjectiveKind::Patron, MatchTeam::Amber, None),
                (231_434, ObjectiveKind::Patron, MatchTeam::Sapphire, None),
            ] {
                let loss = losses
                    .iter()
                    .find(|loss| loss.tick == GameTick(tick))
                    .ok_or("loss missing at independently observed tick")?;
                assert_eq!(
                    (loss.kind, loss.owner, loss.lane.map(|lane| lane.0)),
                    (kind, owner, lane),
                    "tick {tick}"
                );
            }
        }
    }
    Ok(())
}

#[test]
fn lane_shops_close_when_the_client_loses_the_trigger() -> TestResult {
    let corpus = Corpus::open_workspace()?;
    let plan = ReplayPlan::new(std::iter::empty::<Metric>()).with_world_objectives([]);
    for (match_id, guardian_tick, close_tick, owner, lane, position) in [
        (
            110_397_592,
            31_773,
            31_773,
            MatchTeam::Amber,
            4,
            [1024., -1248., 440.],
        ),
        (
            120_464_894,
            43_107,
            43_108,
            MatchTeam::Amber,
            4,
            [1024., -1248., 440.],
        ),
        (
            135_713_754,
            22_349,
            22_349,
            MatchTeam::Sapphire,
            6,
            [-6432., 1760., 312.],
        ),
        (
            139_906_674,
            26_285,
            26_285,
            MatchTeam::Sapphire,
            4,
            [-910., 1248., 440.],
        ),
    ] {
        let Some(recording) = corpus.selected_demo(MatchId(match_id))? else {
            continue;
        };
        let replay = plan.open(&recording.path)?;
        let world = replay
            .world_objectives()
            .ok_or("missing world objectives")?;
        let shops_at = |tick| {
            world
                .frame_at(tick)
                .ok_or("missing shop frame")
                .map(|frame| frame.lane_shops)
        };
        let initial = shops_at(replay.bounds().first_tick)?;
        assert_eq!(initial.len(), 6, "{match_id}: lane shops at match start");
        let closures = world
            .events()
            .iter()
            .filter_map(|event| {
                let WorldEventKind::LaneShopClosed { owner, lane } = event.kind else {
                    return None;
                };
                Some((event, owner, lane))
            })
            .collect::<Vec<_>>();
        assert_eq!(closures.len(), 6, "{match_id}");
        verify_lane_shop_removals(world, &closures, match_id)?;
        assert!(
            world
                .structure_losses()
                .iter()
                .any(|loss| loss.kind == ObjectiveKind::Guardian
                    && loss.owner == owner
                    && loss.tick == GameTick(guardian_tick))
        );
        assert!(
            closures
                .iter()
                .any(|(event, team, shop_lane)| (event.tick, *team, *shop_lane)
                    == (GameTick(close_tick), owner, Lane(lane)))
        );
        let prior = shops_at(GameTick(close_tick - 1))?;
        let shop = prior
            .iter()
            .find(|shop| (shop.owner, shop.lane) == (owner, Lane(lane)))
            .ok_or("missing shop before closure")?;
        assert_eq!(
            [
                shop.position.x_units,
                shop.position.y_units,
                shop.position.z_units
            ],
            position
        );
        assert_eq!(shops_at(replay.bounds().victory_tick)?, []);
        assert_eq!(
            shops_at(replay.bounds().first_tick)?,
            initial,
            "{match_id}: rewind"
        );
    }
    Ok(())
}

#[test]
fn a_surviving_lane_shop_stays_open_at_victory() -> TestResult {
    let Some(recording) = Corpus::open_workspace()?.selected_demo(MatchId(122_576_650))? else {
        return Ok(());
    };
    let replay = ReplayPlan::new(std::iter::empty::<Metric>())
        .with_world_objectives([])
        .open(&recording.path)?;
    let world = replay
        .world_objectives()
        .ok_or("missing world objectives")?;
    assert_eq!(replay.bounds().victory_tick, GameTick(93_301));
    let shops = world
        .frame_at(replay.bounds().victory_tick)
        .ok_or("missing victory frame")?
        .lane_shops;
    assert_eq!(
        shops
            .iter()
            .map(|shop| (shop.owner, shop.lane))
            .collect::<Vec<_>>(),
        [(MatchTeam::Sapphire, Lane(1))]
    );
    Ok(())
}

fn verify_lane_shop_removals(
    world: &soular_analysis::WorldObjectives,
    closures: &[(&soular_analysis::WorldEvent, MatchTeam, Lane)],
    match_id: u64,
) -> TestResult {
    let shops_at = |tick| {
        world
            .frame_at(tick)
            .ok_or("missing shop frame")
            .map(|frame| frame.lane_shops)
    };
    for &(event, owner, lane) in closures {
        assert!(event.entity.is_some());
        let mut before = shops_at(GameTick(event.tick.0 - 1))?;
        let removed = before
            .iter()
            .position(|shop| (shop.owner, shop.lane) == (owner, lane))
            .ok_or("closing shop was missing")?;
        before.remove(removed);
        assert_eq!(
            shops_at(event.tick)?,
            before,
            "{match_id}: other shops at {}",
            event.tick
        );
    }
    Ok(())
}

#[test]
fn world_objectives_hold_the_same_contents_with_or_without_the_transcript() -> TestResult {
    let Some(recording) = Corpus::open_workspace()?.regression_demo()? else {
        return Ok(());
    };
    let plan = || ReplayPlan::new(std::iter::empty::<Metric>());
    let mut worlds = Vec::new();
    for (name, plan) in [
        ("world objectives", plan().with_world_objectives([])),
        ("transcript", plan().with_transcript()),
        ("both", plan().with_transcript().with_world_objectives([])),
    ] {
        let world = plan
            .open(&recording.path)?
            .into_parts()
            .world_objectives
            .ok_or("no world objectives")?;
        worlds.push((name, world));
    }
    let (_, first) = &worlds[0];
    for (name, world) in &worlds[1..] {
        assert_eq!(world.events(), first.events(), "{name}: events");
        assert_eq!(
            world.structure_losses(),
            first.structure_losses(),
            "{name}: structure losses"
        );
        assert!(
            format!("{world:?}") == format!("{first:?}"),
            "{name}: lane shops or another track differ"
        );
    }
    Ok(())
}
