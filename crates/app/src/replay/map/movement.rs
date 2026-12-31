use std::collections::BTreeMap;

use soular_analysis::{
    EntityIndex, EntityInstance, GameTick, LobbyPlayerSlot, MapPlayer, MatchClock, MatchTeam,
    ReplayMap,
};

use super::super::selection::Selection;
use super::{MapPoint, MapTransform};

const TRAIL_SECONDS: f32 = 5.0;

pub(super) struct Movement(BTreeMap<LobbyPlayerSlot, Track>);

impl Movement {
    pub(super) fn new(replay: &ReplayMap, clock: &MatchClock, transform: MapTransform) -> Self {
        let start = replay.match_bounds().first_tick;
        let mut movement = Self(BTreeMap::new());
        let mut owners = BTreeMap::new();
        for player in replay.players_at(start).unwrap_or_default() {
            movement.update(
                &mut owners,
                (start, player.entity.entity_index, Some(&player)),
                clock,
                transform,
            );
        }
        for update in replay.player_changes() {
            movement.update(&mut owners, update, clock, transform);
        }
        movement
    }

    fn update(
        &mut self,
        owners: &mut BTreeMap<EntityIndex, LobbyPlayerSlot>,
        (tick, index, player): (GameTick, EntityIndex, Option<&MapPlayer>),
        clock: &MatchClock,
        transform: MapTransform,
    ) {
        let game_time = clock.game_time_at(tick);
        let slot = player.map(|player| player.player.lobby_player_slot);
        if let Some(previous) = owners.remove(&index)
            && slot != Some(previous)
            && let Some(track) = self.0.get_mut(&previous)
            && track
                .pose
                .is_some_and(|(entity, _)| entity.entity_index == index)
        {
            track.record(tick, game_time, None, None);
        }
        if let Some((player, slot)) = player.zip(slot) {
            let team = player.player.team;
            owners.insert(index, slot);
            self.0
                .entry(slot)
                .or_insert_with(|| Track::new(team))
                .record(
                    tick,
                    game_time,
                    Some(transform.project(player.position)),
                    Some(player.pose_key()),
                );
        }
    }

    pub(super) fn trails(
        &self,
        tick: GameTick,
        time: f32,
        selection: &Selection,
    ) -> impl Iterator<Item = Trail<'_>> {
        self.0
            .iter()
            .filter(move |(slot, _)| selection.includes(**slot))
            .filter_map(move |(_, track)| Trail::new(track, tick, time))
    }

    pub(super) fn dwell(
        &self,
        victory_time: f32,
    ) -> impl Iterator<Item = (LobbyPlayerSlot, MapPoint, f32, f32)> {
        self.0.iter().flat_map(move |(&slot, track)| {
            track
                .samples
                .iter()
                .enumerate()
                .filter_map(move |(index, sample)| {
                    let end = track
                        .samples
                        .get(index + 1)
                        .map_or(victory_time, |next| next.time);
                    (end > sample.time).then_some((slot, sample.point?, sample.time, end))
                })
        })
    }
}

pub(super) struct Trail<'a> {
    pub(super) team: MatchTeam,
    pub(super) samples: &'a [MovementSample],
    pub(super) start: f32,
}

impl<'a> Trail<'a> {
    fn new(track: &'a Track, tick: GameTick, time: f32) -> Option<Self> {
        let start = time - TRAIL_SECONDS;
        let end = track.samples.partition_point(|sample| sample.tick <= tick);
        let first = track.samples[..end]
            .partition_point(|sample| sample.time < start)
            .saturating_sub(1);
        let samples = &track.samples[first..end];
        (samples.len() >= 2).then_some(Self {
            team: track.team,
            samples,
            start,
        })
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct MovementSample {
    tick: GameTick,
    pub(super) time: f32,
    pub(super) point: Option<MapPoint>,
    pub(super) is_segment_start: bool,
}

struct Track {
    team: MatchTeam,
    pose: Option<(EntityInstance, u8)>,
    samples: Vec<MovementSample>,
}

impl Track {
    fn new(team: MatchTeam) -> Self {
        Self {
            team,
            pose: None,
            samples: Vec::new(),
        }
    }

    fn record(
        &mut self,
        tick: GameTick,
        time: f32,
        point: Option<MapPoint>,
        pose: Option<(EntityInstance, u8)>,
    ) {
        let is_segment_start = self.pose != pose;
        if !is_segment_start
            && self
                .samples
                .last()
                .is_some_and(|previous| previous.point == point)
        {
            return;
        }
        self.pose = pose;
        self.samples.push(MovementSample {
            tick,
            time,
            point,
            is_segment_start,
        });
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::{Bounds, point, px, size};
    use soular_analysis::EntitySerial;
    use soular_test_support::TestResult;

    use super::super::paint::{TrailPaths, trail_paths};
    use super::*;
    use crate::replay::drawn_paths::drawn;

    #[test]
    fn trail_paints_one_round_stroke_per_continuous_run_and_clips_at_five_seconds() -> TestResult {
        let mut track = Track::new(MatchTeam::Amber);
        let index = EntityIndex::new(7).ok_or("invalid fixture entity")?;
        for (tick, time, state) in [
            (0, 0.0, Some((10.0, 1, 0))),
            (1, 2.0, Some((30.0, 1, 0))),
            (2, 2.5, Some((40.0, 1, 0))),
            (3, 3.0, Some((70.0, 1, 1))),
            (4, 3.5, Some((80.0, 1, 1))),
            (5, 4.0, None),
            (6, 4.5, Some((100.0, 2, 0))),
            (7, 5.0, Some((110.0, 2, 0))),
            (8, 5.5, Some((140.0, 3, 0))),
            (9, 6.0, Some((150.0, 3, 0))),
        ] {
            track.record(
                GameTick(tick),
                time,
                state.map(|(horizontal, _, _)| MapPoint {
                    horizontal,
                    vertical: 0.0,
                }),
                state.map(|(_, serial, frame)| {
                    (
                        EntityInstance {
                            entity_index: index,
                            serial_number: EntitySerial(serial),
                        },
                        frame,
                    )
                }),
            );
        }
        let bounds = Bounds::new(point(px(0.), px(0.)), size(px(1.), px(1.)));
        let trail = Trail::new(&track, GameTick(9), 6.0).ok_or("missing moving trail")?;
        let runs = [(20.0, 40.0), (70.0, 80.0), (100.0, 110.0), (140.0, 150.0)];
        let stroke = px(1.5);
        for zoom in [1., 2., 3.] {
            let terrain = Bounds::new(bounds.origin, bounds.size.map(|side| side * zoom));
            let paths: Vec<_> = trail_paths(&trail, terrain).map(drawn).collect();
            assert_eq!(paths.len(), runs.len());
            for (path, (left, right)) in paths.iter().zip(runs) {
                let (left, right) = (px(left * zoom), px(right * zoom));
                assert_eq!(path.bounds.size.height, stroke);
                assert!((path.bounds.left() - (left - stroke / 2.)).abs() < px(0.001));
                assert!((path.bounds.right() - (right + stroke / 2.)).abs() < px(0.001));
            }
        }
        let expired = Trail::new(&track, GameTick(9), 11.0);
        assert!(expired.is_none_or(|trail| trail_paths(&trail, bounds).next().is_none()));
        Ok(())
    }

    #[test]
    fn trail_paths_are_built_again_only_when_a_trail_or_the_map_bounds_change() -> TestResult {
        let mut track = Track::new(MatchTeam::Amber);
        for (tick, time, horizontal) in [(0, 0.0, 10.0), (1, 1.0, 30.0), (2, 2.0, 40.0)] {
            track.record(
                GameTick(tick),
                time,
                Some(MapPoint {
                    horizontal,
                    vertical: 0.0,
                }),
                None,
            );
        }
        let movement = Movement(BTreeMap::from([(LobbyPlayerSlot(1), track)]));
        let bounds = |side| Bounds::new(point(px(0.), px(0.)), size(px(side), px(side)));
        let mut cache = TrailPaths::default();
        let right = |cache: &mut TrailPaths, tick, side| {
            let paths = cache.paths(&movement, GameTick(tick), 2.0, bounds(side));
            paths
                .first()
                .map(|(_, path)| drawn(path.clone()).bounds.right())
        };
        let first = right(&mut cache, 1, 1.).ok_or("missing trail path")?;
        assert_eq!(right(&mut cache, 1, 1.), Some(first));
        assert_eq!(cache.builds, 1);
        assert!(right(&mut cache, 2, 1.).ok_or("missing trail path")? > first);
        assert_eq!(cache.builds, 2);
        assert!(right(&mut cache, 2, 2.).ok_or("missing trail path")? > first * 2.);
        assert_eq!(cache.builds, 3);

        let mut selection = Selection::default();
        selection.toggle(LobbyPlayerSlot(2));
        cache.select(&selection);
        assert_eq!(right(&mut cache, 2, 2.), None);
        cache.select(&selection);
        assert_eq!(right(&mut cache, 2, 2.), None);
        assert_eq!(cache.builds, 4);
        selection.toggle(LobbyPlayerSlot(1));
        cache.select(&selection);
        assert_eq!(right(&mut cache, 1, 1.), Some(first));
        assert_eq!(cache.builds, 5);
        Ok(())
    }
}
