use std::rc::Rc;

use gpui_kit::{Bounds, Pixels, Point};

use soular_analysis::GameTick;

use super::super::model::ReplayPosition;
use super::{HeroMarker, MapPoint, MapSnapshot, MatchMap, PlacementMode, TrooperMarker};

#[derive(Default)]
pub(in crate::replay) struct MapFrames {
    current: Option<Rc<MapSnapshot>>,
    following: Option<Rc<MapSnapshot>>,
}

impl MapFrames {
    #[cfg(test)]
    pub(in crate::replay) fn tick(&self) -> Option<GameTick> {
        self.current.as_ref().map(|snapshot| snapshot.tick)
    }

    pub(in crate::replay) fn display(
        &mut self,
        map: &MatchMap,
        position: ReplayPosition,
        following_tick: Option<GameTick>,
        placement: PlacementMode,
    ) -> Option<DisplayFrame> {
        if self
            .current
            .as_ref()
            .is_none_or(|snapshot| snapshot.tick != position.tick)
        {
            self.current = self
                .following
                .take()
                .filter(|snapshot| snapshot.tick == position.tick)
                .or_else(|| map.snapshot(position.tick).map(Rc::new));
        }
        let following = following_tick.and_then(|tick| {
            if self
                .following
                .as_ref()
                .is_none_or(|snapshot| snapshot.tick != tick)
            {
                self.following = map.snapshot(tick).map(Rc::new);
            }
            self.following.clone()
        });
        Some(DisplayFrame {
            snapshot: Rc::clone(self.current.as_ref()?),
            following,
            position,
            placement,
        })
    }
}

#[derive(Clone)]
pub(in crate::replay) struct DisplayFrame {
    pub(in crate::replay) snapshot: Rc<MapSnapshot>,
    pub(super) following: Option<Rc<MapSnapshot>>,
    pub(super) position: ReplayPosition,
    pub(super) placement: PlacementMode,
}

impl DisplayFrame {
    pub(super) fn hero_position(
        &self,
        hero: HeroMarker,
        viewport: Bounds<Pixels>,
        diameter: Pixels,
    ) -> Point<Pixels> {
        let target = self.following.as_ref().and_then(|following| {
            let index = following
                .players
                .binary_search_by_key(&hero.slot, |next| next.slot)
                .ok()?;
            let next = following.players[index];
            (next.pose_key() == hero.pose_key() && next.team == hero.team && next.hero == hero.hero)
                .then_some(next.position)
        });
        self.position_between(hero.position, target, viewport, diameter)
    }

    pub(super) fn trooper_position(
        &self,
        trooper: TrooperMarker,
        viewport: Bounds<Pixels>,
        diameter: Pixels,
    ) -> Point<Pixels> {
        let target = self.following.as_ref().and_then(|following| {
            let index = following
                .troopers
                .binary_search_by_key(&trooper.entity.entity_index, |next| {
                    next.entity.entity_index
                })
                .ok()?;
            let next = following.troopers[index];
            (next.entity == trooper.entity && next.team == trooper.team).then_some(next.position)
        });
        self.position_between(trooper.position, target, viewport, diameter)
    }

    #[expect(
        clippy::cast_possible_truncation,
        reason = "the unit interval is projected into GPUI coordinates"
    )]
    fn position_between(
        &self,
        from: MapPoint,
        toward: Option<MapPoint>,
        viewport: Bounds<Pixels>,
        diameter: Pixels,
    ) -> Point<Pixels> {
        let from = from.in_bounds(viewport);
        let Some(toward) = toward else {
            return from;
        };
        let travel = toward.in_bounds(viewport) - from;
        if travel.magnitude() > f64::from(diameter) {
            return from;
        }
        from + travel * self.position.subtick as f32
    }
}
