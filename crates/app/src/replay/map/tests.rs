mod marker_scaling;

use std::collections::BTreeSet;
use std::num::NonZeroU32;
use std::rc::Rc;
use std::time::Duration;

use gpui::{Bounds, Pixels, TestAppContext, point, px, size};

use soular_analysis::{
    BridgeBuffKind, EntityIndex, EntityInstance, EntitySerial, Lane, Team, WorldEventKind,
    WorldPosition, ZiplineNode,
};
use soular_corpus::Corpus;
use soular_demo::ids::EntityHandle;
use soular_test_support::TestResult;

use super::frame::DisplayFrame;
use super::geometry::TrackStroke;
use super::*;
use crate::replay::model::health::HealthLevel;
use crate::replay::model::{MatchTime, PreparedReplay, ReplayPosition};
use crate::replay::objective_markers::bridge_buff_icon;

pub(in crate::replay) struct EndedBridgeBuff {
    pub(in crate::replay) tick: GameTick,
    pub(in crate::replay) kind: BridgeBuffKind,
    pub(in crate::replay) was_shown: bool,
}

pub(in crate::replay) fn verify_markers(name: &str, prepared: &PreparedReplay) -> TestResult {
    let map = prepared
        .map
        .as_ref()
        .ok_or_else(|| format!("{name}: map artwork or projection missing"))?;
    let bounds = map
        .replay
        .bounds()
        .ok_or("missing replicated minimap bounds")?;
    assert_eq!(
        [
            bounds.min_units().map(f64::from),
            bounds.max_units().map(f64::from),
        ],
        map.artwork.bounds_units,
        "{name}: replay bounds differ from the matched map artwork bounds"
    );
    let mut objectives = BTreeSet::new();
    let (mut has_troopers, mut has_portraits) = (false, false);
    let mut visible_patrons = [false; 2];
    for tick in sample_ticks(prepared.time) {
        let snapshot = map.snapshot(tick).ok_or("missing map snapshot")?;
        verify_mid_boss(map, &snapshot, name)?;
        verify_world_markers(map, &snapshot, name)?;
        assert!(
            !snapshot.routes.tracks.is_empty(),
            "{name}: zipline paths at {tick}"
        );
        for stroke in snapshot.routes.tracks.keys() {
            if let TrackStroke::Lane(lane) = stroke {
                assert!(
                    map.artwork.lane_colors.contains_key(lane),
                    "{name}: zipline has no matching map color at {tick}"
                );
            }
        }
        for hero in &snapshot.players {
            assert!(
                map.artwork
                    .hero_portraits
                    .get(&hero.hero)
                    .and_then(|key| map_image(key))
                    .is_some(),
                "{name}: missing portrait for {}",
                hero.hero
            );
            assert!(
                (0.0..=1.0).contains(&hero.position.horizontal)
                    && (0.0..=1.0).contains(&hero.position.vertical),
                "{name}: player is outside the minimap"
            );
        }
        for &(_, kind, _) in &snapshot.structures {
            objectives.insert(kind);
        }
        for &(_, team) in &snapshot.patrons {
            visible_patrons[team.index()] = true;
        }
        has_troopers |= !snapshot.troopers.is_empty();
        has_portraits |= !snapshot.players.is_empty();
    }
    for kind in [
        ObjectiveKind::DestroyableBuilding,
        ObjectiveKind::Walker,
        ObjectiveKind::Guardian,
        ObjectiveKind::BaseGuardian,
    ] {
        assert!(
            objectives.contains(&kind),
            "{name}: missing {kind:?} marker"
        );
    }
    assert!(
        !objectives.contains(&ObjectiveKind::BaseSentry),
        "{name}: base sentries are hidden"
    );
    assert_eq!(visible_patrons, [true; 2], "{name}: Patron markers");
    assert!(has_troopers && has_portraits, "{name}: live marker layers");
    if let Some(world) = &map.world {
        for event in world
            .events()
            .iter()
            .filter(|event| event.kind == WorldEventKind::RejuvenatorDescending)
        {
            let snapshot = map
                .snapshot(event.tick)
                .ok_or("missing map on Rejuvenator drop")?;
            verify_world_markers(map, &snapshot, name)?;
        }
    }
    verify_shop_closures(map, name)
}

pub(in crate::replay) fn map_heroes(
    prepared: &PreparedReplay,
) -> TestResult<Option<BTreeMap<LobbyPlayerSlot, BTreeSet<HeroId>>>> {
    let Some(map) = &prepared.map else {
        return Ok(None);
    };
    let mut heroes = BTreeMap::<_, BTreeSet<_>>::new();
    for tick in sample_ticks(prepared.time) {
        for hero in map.snapshot(tick).ok_or("missing map snapshot")?.players {
            heroes.entry(hero.slot).or_default().insert(hero.hero);
        }
    }
    Ok(Some(heroes))
}

pub(in crate::replay) fn ended_bridge_buffs(
    prepared: &PreparedReplay,
) -> TestResult<Option<Vec<EndedBridgeBuff>>> {
    let Some(map) = &prepared.map else {
        return Ok(None);
    };
    let world = map.world.as_ref().ok_or("missing world objectives")?;
    let sites: Vec<_> = map
        .artwork
        .bridge_buff_positions_units
        .iter()
        .copied()
        .map(authored_position)
        .collect();
    let mut ended = Vec::new();
    for event in world.events() {
        let WorldEventKind::BridgeBuffEnded(kind) = event.kind else {
            continue;
        };
        let before = GameTick(event.tick.0 - 1);
        let buffs = |tick| {
            world
                .frame_at(tick)
                .map_or_default(|frame| frame.bridge_buffs)
        };
        let remaining = buffs(event.tick);
        let markers = map.snapshot(before).ok_or("missing map snapshot")?.markers;
        let was_shown = buffs(before).iter().any(|buff| {
            buff.kind == kind
                && sites.contains(&buff.position)
                && !remaining.iter().any(|other| other.entity == buff.entity)
                && markers.iter().any(|marker| {
                    marker.icon == bridge_buff_icon(kind)
                        && marker.position == map.transform.project(buff.position)
                })
        });
        ended.push(EndedBridgeBuff {
            tick: event.tick,
            kind,
            was_shown,
        });
    }
    Ok(Some(ended))
}

fn sample_ticks(time: MatchTime) -> [GameTick; 4] {
    let eight_minutes = time
        .elapsed_position(time.start.into(), Duration::from_secs(480))
        .tick;
    [
        time.start,
        eight_minutes,
        time.tick_at_fraction(0.5),
        time.victory,
    ]
}

#[test]
fn recorded_map_motion_and_painted_bubbles_follow_the_replay_cursor() -> TestResult {
    let Some(recording) = Corpus::open_workspace()?.regression_demo()? else {
        return Ok(());
    };
    let prepared = crate::replay::tests::shared_replay(&recording)?.replay;
    let map = prepared.map.as_ref().ok_or("missing replay map")?;
    marker_scaling::check_bubble(&prepared, map)?;
    check_a_dead_hero_leaves_the_map(&prepared, map)?;
    let mut frames = MapFrames::default();
    let tick = GameTick(31_122);
    let next = GameTick(tick.0 + 1);
    let position = ReplayPosition { tick, subtick: 0.5 };
    let viewport = Bounds::new(point(px(0.0), px(0.0)), size(px(790.0), px(790.0)));
    let display = frames
        .display(
            map,
            position,
            Some(next),
            PlacementMode::Playback { start: tick },
        )
        .ok_or("missing sampled map")?;
    let recorded = map.replay.frame_at(tick).ok_or("missing recorded map")?;
    let following = map.replay.frame_at(next).ok_or("missing following map")?;
    assert_eq!(display.snapshot.tick, tick);
    let mut moved_hero = false;
    for &hero in &display.snapshot.players {
        let current = recorded
            .players
            .iter()
            .find(|player| player.entity == hero.entity)
            .ok_or("missing recorded hero")?;
        let start = map.transform.project(current.position).in_bounds(viewport);
        let target = following
            .players
            .iter()
            .find(|player| player.entity == hero.entity)
            .map_or(start, |player| {
                map.transform.project(player.position).in_bounds(viewport)
            });
        let displayed = display.hero_position(hero, viewport, px(32.0));
        assert_eq!(displayed, start + (target - start) * 0.5);
        moved_hero |= displayed != start;
        let different_lifetime = HeroMarker {
            entity: EntityInstance {
                serial_number: EntitySerial(hero.entity.serial_number.0 + 1),
                ..hero.entity
            },
            ..hero
        };
        assert_eq!(
            display.hero_position(different_lifetime, viewport, px(32.0)),
            start
        );
    }
    assert!(moved_hero, "fixture should include motion");

    let repeated = frames
        .display(
            map,
            position,
            Some(next),
            PlacementMode::Playback { start: tick },
        )
        .ok_or("missing paused map")?;
    assert!(Rc::ptr_eq(&display.snapshot, &repeated.snapshot));
    let mut layout = PlayerLayout::default();
    let first = layout
        .resolve(&display, viewport.size, 1.0, &prepared)
        .ok_or("missing player poses")?;
    let paused = layout
        .resolve(&repeated, viewport.size, 1.0, &prepared)
        .ok_or("missing paused poses")?;
    assert!(Rc::ptr_eq(&first, &paused));

    let sought = frames
        .display(map, next.into(), None, PlacementMode::Fixed)
        .ok_or("missing selected map")?;
    assert_eq!(sought.snapshot.tick, next);
    for &trooper in &sought.snapshot.troopers {
        let exact = following
            .troopers
            .iter()
            .find(|next| next.entity == trooper.entity)
            .ok_or("missing recorded trooper")?;
        assert_eq!(
            sought.trooper_position(trooper, viewport, px(4.5)),
            map.transform.project(exact.position).in_bounds(viewport),
        );
    }
    check_spring_with_unchanged_snapshot(map, tick, viewport, &prepared)?;
    check_render_cadences(map, &prepared)?;
    check_zoom_bubble_overlap(map, tick, &prepared)
}

fn check_zoom_bubble_overlap(
    map: &MatchMap,
    tick: GameTick,
    prepared: &PreparedReplay,
) -> TestResult {
    let size = size(px(790.0), px(790.0));
    let mut snapshot = map.snapshot(tick).ok_or("missing zoom snapshot")?;
    snapshot.players.truncate(2);
    let [left, right] = snapshot.players.as_mut_slice() else {
        return Err("missing test players".into());
    };
    left.position = MapPoint {
        horizontal: 0.45,
        vertical: 0.5,
    };
    right.position = MapPoint {
        horizontal: 0.48,
        vertical: 0.5,
    };
    let snapshot = Rc::new(snapshot);
    for placement in [
        PlacementMode::Fixed,
        PlacementMode::Playback { start: tick },
    ] {
        let frame = DisplayFrame {
            snapshot: Rc::clone(&snapshot),
            following: None,
            position: tick.into(),
            placement,
        };
        let mut layout = PlayerLayout::default();
        let resolve = |layout: &mut PlayerLayout, zoom| {
            layout
                .resolve(&frame, size, zoom, prepared)
                .ok_or("missing zoom pose")
        };

        let zoomed_out = resolve(&mut layout, 1.0)?;
        let left = zoomed_out.bubbles[0];
        let right = zoomed_out.bubbles[1];
        let gap = (right.center - left.center).magnitude();
        assert!(gap > (zoomed_out.anchors[1] - zoomed_out.anchors[0]).magnitude());
        assert!(gap < 16. * f64::from(left.scale + right.scale));

        let partially_zoomed = resolve(&mut layout, 1.25)?;
        let partial = partially_zoomed.bubbles[0];
        assert!(partial.scale > left.scale && partial.scale < 1.);
        assert!(
            (partial.center - partially_zoomed.anchors[0]).magnitude()
                < (left.center - zoomed_out.anchors[0]).magnitude()
        );

        let zoomed_in = resolve(&mut layout, 3.0)?;
        for (bubble, anchor) in zoomed_in.bubbles.iter().zip(&zoomed_in.anchors) {
            assert_eq!(bubble.center, *anchor);
            assert_eq!(bubble.scale.to_bits(), 1_f32.to_bits());
        }
        assert!(Rc::ptr_eq(&zoomed_in, &resolve(&mut layout, 3.0)?));
        assert_eq!(resolve(&mut layout, 1.0)?.bubbles, zoomed_out.bubbles);
    }
    Ok(())
}

fn check_spring_with_unchanged_snapshot(
    map: &MatchMap,
    tick: GameTick,
    viewport: Bounds<Pixels>,
    prepared: &PreparedReplay,
) -> TestResult {
    let next = GameTick(tick.0 + 1);
    let snapshot = || -> TestResult<_> {
        let mut snapshot = map.snapshot(next).ok_or("missing sampled map")?;
        snapshot.players.truncate(1);
        Ok(snapshot)
    };
    let recorded = snapshot()?;
    let mut displaced = map.snapshot(tick).ok_or("missing pair")?;
    displaced.players.truncate(2);
    let [a, b] = displaced.players.as_mut_slice() else {
        return Err("missing two heroes".into());
    };
    let position = recorded.players[0].position;
    a.position = position;
    b.position = position;
    let mut stationary = snapshot()?;
    stationary.tick = GameTick(next.0 + 1);
    let mut frames = MapFrames::default();
    let placement = PlacementMode::Playback { start: tick };
    let mut frame = frames
        .display(map, tick.into(), None, placement)
        .ok_or("missing display frame")?;
    frame.snapshot = Rc::new(displaced);
    let mut layout = PlayerLayout::default();
    let resolve = |layout: &mut PlayerLayout, frame: &DisplayFrame| {
        layout
            .resolve(frame, viewport.size, 1.0, prepared)
            .ok_or("missing player pose")
    };
    resolve(&mut layout, &frame)?;
    frame.snapshot = Rc::new(recorded);
    frame.position = next.into();
    resolve(&mut layout, &frame)?;
    frame.following = Some(Rc::new(stationary));
    frame.position.subtick = 0.25;
    let behind = resolve(&mut layout, &frame)?;
    frame.position.subtick = 0.5;
    let closer = resolve(&mut layout, &frame)?;
    assert_eq!(behind.anchors, closer.anchors);
    let anchor = closer.anchors[0];
    assert!(
        (closer.bubbles[0].center - anchor).magnitude()
            < (behind.bubbles[0].center - anchor).magnitude()
    );
    assert!(Rc::ptr_eq(&closer, &resolve(&mut layout, &frame)?));
    Ok(())
}

fn check_render_cadences(map: &MatchMap, prepared: &PreparedReplay) -> TestResult {
    let start = GameTick(50_700);
    let placement = PlacementMode::Playback { start };
    let side = size(px(790.0), px(790.0));
    let sample = |frames: &mut MapFrames, layout: &mut PlayerLayout, elapsed, placement| {
        let position = prepared.time.elapsed_position(start.into(), elapsed);
        let following = (position.subtick > 0.0).then(|| GameTick(position.tick.0 + 1));
        let display = frames
            .display(map, position, following, placement)
            .ok_or("missing cadence snapshot")?;
        assert_eq!(display.snapshot.tick, position.tick);
        layout
            .resolve(&display, side, 1.0, prepared)
            .ok_or("missing cadence pose")
    };
    let checkpoint = Duration::from_millis(100);
    let mut reference_frames = MapFrames::default();
    let mut reference_layout = PlayerLayout::default();
    let reference = (1..=20)
        .map(|index| {
            sample(
                &mut reference_frames,
                &mut reference_layout,
                checkpoint * index,
                placement,
            )
        })
        .collect::<Result<Vec<_>, _>>()?;
    for rate in [30, 60, 120, 300] {
        let mut frames = MapFrames::default();
        let mut layout = PlayerLayout::default();
        let samples_per_checkpoint = rate / 10;
        for index in 0..=samples_per_checkpoint * 20 {
            let elapsed = Duration::from_nanos(index * 1_000_000_000 / rate);
            let pose = sample(&mut frames, &mut layout, elapsed, placement)?;
            if index == samples_per_checkpoint {
                sample(
                    &mut frames,
                    &mut layout,
                    Duration::from_secs(10),
                    PlacementMode::Fixed,
                )?;
                let restored = sample(&mut frames, &mut layout, elapsed, placement)?;
                assert_eq!(restored.bubbles, pose.bubbles);
            }
            if index > 0 && index % samples_per_checkpoint == 0 {
                let index = usize::try_from(index / samples_per_checkpoint - 1)?;
                assert_eq!(
                    pose.bubbles, reference[index].bubbles,
                    "{rate} Hz at {elapsed:?}"
                );
            }
        }
    }
    let late = sample(
        &mut MapFrames::default(),
        &mut PlayerLayout::default(),
        checkpoint * 20,
        placement,
    )?;
    assert_eq!(late.bubbles, reference[19].bubbles);
    Ok(())
}

#[test]
fn projection_squares_around_the_center_and_flips_the_vertical_axis() -> TestResult {
    let transform = MapTransform::new([[10.0, 20.0], [30.0, 30.0]]).ok_or("missing transform")?;
    let location = |x_units, y_units| WorldPosition {
        x_units,
        y_units,
        z_units: 5.0,
    };
    assert_eq!(
        transform.project(location(10.0, 35.0)),
        MapPoint {
            horizontal: 0.0,
            vertical: 0.0
        }
    );
    assert_eq!(
        transform.project(location(30.0, 15.0)),
        MapPoint {
            horizontal: 1.0,
            vertical: 1.0
        }
    );
    assert_eq!(
        transform.project(location(20.0, 25.0)),
        MapPoint {
            horizontal: 0.5,
            vertical: 0.5
        }
    );
    assert!(MapTransform::new([[10.0, 10.0], [10.0, 20.0]]).is_none());
    assert!(MapTransform::new([[0.0, 0.0], [f64::INFINITY, 20.0]]).is_none());
    Ok(())
}

#[test]
fn health_colors_switch_at_exact_integer_thresholds() {
    let cx = TestAppContext::single();
    cx.update(crate::test_support::init);
    cx.read(|app| {
        let style = MapStyle::new(app);
        let rule = Some(soular_game_data::LowHealthRule {
            min_health: 1000.,
            max_health: 2750.,
            fraction_at_min: 0.2,
            fraction_at_max: 0.1,
        });
        let health = |current| soular_analysis::Health {
            current,
            maximum: NonZeroU32::new(100),
        };
        assert_eq!(
            style.health.tint(HealthLevel::new(health(50), rule)),
            style.health.healthy
        );
        assert_eq!(
            style.health.tint(HealthLevel::new(health(49), rule)),
            style.health.low
        );
        assert_eq!(
            style.health.tint(HealthLevel::new(health(20), rule)),
            style.health.critical
        );
        assert_eq!(
            style.health.tint(HealthLevel::new(health(19), rule)),
            style.health.critical
        );
        assert_eq!(
            style.health.tint(HealthLevel::new(
                soular_analysis::Health {
                    current: 19,
                    maximum: None
                },
                rule
            )),
            style.unclaimed
        );
    });
}

#[test]
fn ownership_fronts_keep_the_gap_and_only_unclaimed_stretches_are_dashed() -> TestResult {
    let transform = MapTransform::new([[0.0, 0.0], [8.0, 8.0]]).ok_or("missing transform")?;
    let owners = [2, 2, 0, 4, 3, 3, 2, 2];
    let mut nodes = Vec::new();
    for (index, team) in owners.into_iter().enumerate() {
        let slot = u16::try_from(index + 1)?;
        let entity_index =
            EntityIndex::from_signed(i32::from(slot)).ok_or("invalid entity index")?;
        let distance_units = f32::from(slot - 1);
        let previous = (index > 0).then_some(EntityHandle(u32::from(slot - 1)));
        let next = (index < owners.len() - 1).then_some(EntityHandle(u32::from(slot + 1)));
        nodes.push(ZiplineNode {
            entity: EntityInstance {
                entity_index,
                serial_number: EntitySerial(0),
            },
            team: Team(team),
            position: WorldPosition {
                x_units: distance_units,
                y_units: 0.0,
                z_units: 0.0,
            },
            lane: Lane(4),
            distance_units,
            connections: previous.into_iter().chain(next).collect(),
        });
    }
    let routes = MapRoutes::new(&nodes, transform);
    let horizontal = |stroke| {
        routes.tracks.get(&stroke).map(|spans| {
            spans
                .iter()
                .map(|span| {
                    span.iter()
                        .map(|point| point.horizontal)
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<_>>()
        })
    };
    assert_eq!(
        horizontal(TrackStroke::Lane(Lane(4))),
        Some(vec![vec![0.0, 0.125], vec![0.5, 0.625], vec![0.75, 0.875]])
    );
    assert_eq!(
        horizontal(TrackStroke::Unclaimed),
        Some(vec![vec![0.25, 0.375]])
    );
    assert_eq!(
        routes
            .fronts
            .iter()
            .map(|front| (front.position.horizontal, front.team))
            .collect::<Vec<_>>(),
        [
            (0.125, MatchTeam::Amber),
            (0.5, MatchTeam::Sapphire),
            (0.625, MatchTeam::Sapphire),
            (0.75, MatchTeam::Amber),
            (0.875, MatchTeam::Amber)
        ]
    );
    let viewport = Bounds::new(point(px(10.0), px(20.0)), size(px(80.0), px(80.0)));
    let front = routes.fronts.first().ok_or("missing Amber control front")?;
    let cx = TestAppContext::single();
    cx.update(crate::test_support::init);
    let style = cx.read(MapStyle::new);
    assert_eq!(style.front_bar_width, px(3.));
    let mut camera = MapCamera::default();
    for zoom in [1., 2., 3.] {
        camera.zoom = zoom;
        let terrain = camera.terrain(viewport);
        let center = front.position.in_bounds(terrain);
        let [start, end] = front.bar(terrain, style.front_bar_length);
        assert_eq!(start, center + point(px(0.), px(4.5)));
        assert_eq!(end, center - point(px(0.), px(4.5)));
    }

    for node in &mut nodes {
        std::mem::swap(&mut node.position.x_units, &mut node.position.y_units);
    }
    let routes = MapRoutes::new(&nodes, transform);
    let front = routes
        .fronts
        .first()
        .ok_or("missing vertical control front")?;
    let [start, end] = front.bar(viewport, style.front_bar_length);
    assert_eq!(start, point(px(14.5), px(90.0)));
    assert_eq!(end, point(px(5.5), px(90.0)));
    Ok(())
}

fn verify_shop_closures(map: &MatchMap, name: &str) -> TestResult {
    let world = map.world.as_ref().ok_or("missing world objectives")?;
    for close in world
        .events()
        .iter()
        .filter(|event| matches!(event.kind, WorldEventKind::LaneShopClosed { .. }))
    {
        for tick in [close.tick, GameTick(close.tick.0 - 1)] {
            let snapshot = map
                .snapshot(tick)
                .ok_or("missing map at lane shop closure")?;
            verify_world_markers(map, &snapshot, name)?;
        }
    }
    Ok(())
}

fn verify_world_markers(map: &MatchMap, snapshot: &MapSnapshot, name: &str) -> TestResult {
    use soular_game_data::ObjectiveIcon;

    let description = format!("{name}: world markers at tick {}", snapshot.tick);
    let frame = map
        .world
        .as_ref()
        .and_then(|world| world.frame_at(snapshot.tick))
        .ok_or_else(|| description.clone())?;
    let camp_count = snapshot
        .markers
        .iter()
        .filter(|marker| {
            matches!(
                marker.icon,
                ObjectiveIcon::WeakCamp
                    | ObjectiveIcon::MediumCamp
                    | ObjectiveIcon::StrongCamp
                    | ObjectiveIcon::SinnersSacrifice,
            )
        })
        .count();
    assert_eq!(
        camp_count,
        frame.live_camps.len(),
        "{description}: all live camps have exact authored origins"
    );
    let actual_shops: Vec<_> = snapshot
        .markers
        .iter()
        .filter(|marker| marker.icon == ObjectiveIcon::Shop)
        .map(|marker| marker.position)
        .collect();
    let expected_shops: Vec<_> = map
        .artwork
        .shop_positions_units
        .iter()
        .copied()
        .map(authored_position)
        .chain(frame.lane_shops.iter().map(|shop| shop.position))
        .map(|position| map.transform.project(position))
        .collect();
    assert_eq!(
        actual_shops.len(),
        expected_shops.len(),
        "{description}: shop count"
    );
    for position in expected_shops {
        assert!(
            actual_shops.contains(&position),
            "{description}: missing shop at {position:?}"
        );
    }
    assert_eq!(
        snapshot
            .markers
            .iter()
            .filter(|marker| marker.icon == ObjectiveIcon::Rift)
            .count(),
        usize::from(frame.rift.is_some()),
        "{description}: Rift"
    );
    assert!(
        snapshot
            .markers
            .iter()
            .all(|marker| marker.icon != ObjectiveIcon::Rejuvenator),
        "{description}: crystal pickups stay off the map"
    );
    Ok(())
}

fn verify_mid_boss(map: &MatchMap, snapshot: &MapSnapshot, name: &str) -> TestResult {
    let tick = snapshot.tick;
    let frame = map.replay.frame_at(tick).ok_or("missing world frame")?;
    let has_live_mid_boss = frame
        .objectives
        .iter()
        .any(|objective| objective.kind == ObjectiveKind::MidBoss);
    assert_eq!(
        snapshot.has_live_mid_boss, has_live_mid_boss,
        "{name}: Mid Boss visibility at {tick}"
    );
    Ok(())
}

fn check_a_dead_hero_leaves_the_map(prepared: &PreparedReplay, map: &MatchMap) -> TestResult {
    let (tick, dead) = (prepared.time.start.0..=prepared.time.victory.0)
        .map(GameTick)
        .find_map(|tick| {
            let players = map.replay.players_at(tick)?;
            let dead = players.into_iter().find(|player| !player.is_alive)?;
            Some((tick, dead.player.lobby_player_slot))
        })
        .ok_or("no hero dies on the map")?;
    let snapshot = map.snapshot(tick).ok_or("missing map snapshot")?;
    assert!(
        snapshot.players.iter().all(|hero| hero.slot != dead),
        "the hero that died at tick {} is still on the map",
        tick.0
    );
    Ok(())
}
