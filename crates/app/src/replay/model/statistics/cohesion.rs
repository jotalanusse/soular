#[cfg(test)]
mod tests;

use std::sync::{Arc, OnceLock};

use soular_analysis::{
    EntityIndex, GameTick, HeroFrame, HeroStates, LobbyPlayerSlot, MapPlayer, MatchTeam, ReplayMap,
    WorldPosition,
};
use soular_game_data::METERS_PER_WORLD_UNIT;

use super::COHESION_SCALE;
use crate::replay::model::step_history::StepHistory;
use crate::replay::model::{NamedPlayer, positions};
use crate::replay::selection::team_slots;

const HALF_SCORE_RADIUS_METERS: f64 = 50.0;
const MAX_SCORE: u32 = 100;

pub(super) struct Cohesion {
    map: Arc<ReplayMap>,
    heroes: Arc<HeroStates>,
    slots: [Vec<LobbyPlayerSlot>; 2],
    histories: [OnceLock<StepHistory<u64>>; 2],
}

impl Cohesion {
    pub(super) fn new(
        map: Arc<ReplayMap>,
        heroes: Arc<HeroStates>,
        roster: &[NamedPlayer],
    ) -> Self {
        Self {
            map,
            heroes,
            slots: MatchTeam::ALL.map(|team| team_slots(roster, team).collect()),
            histories: Default::default(),
        }
    }

    pub(super) fn team(&self, team: MatchTeam) -> &StepHistory<u64> {
        self.histories[team.index()].get_or_init(|| self.selected(&self.slots[team.index()]))
    }

    pub(super) fn selected(&self, slots: &[LobbyPlayerSlot]) -> StepHistory<u64> {
        let mut result = StepHistory::new();
        if slots.len() < 2 {
            return result;
        }
        let bounds = self.map.match_bounds();
        let mut tick = bounds.first_tick;
        let mut members = slots
            .iter()
            .map(|&slot| Member::new(slot, &self.heroes, tick))
            .collect::<Vec<_>>();
        for pawn in self.map.players_at(tick).unwrap_or_default() {
            update(&mut members, pawn.entity.entity_index, Some(&pawn));
        }
        let mut changes = self.map.player_changes().peekable();
        loop {
            while let Some((_, entity, pawn)) = changes.next_if(|(at, ..)| *at == tick) {
                update(&mut members, entity, pawn);
            }
            for member in &mut members {
                member.advance(tick);
            }
            result.record(tick, score(members.iter().map(Member::observation)));
            let next = members
                .iter()
                .filter_map(|member| member.changes.first().map(|entry| entry.0))
                .chain(changes.peek().map(|entry| entry.0))
                .min();
            let Some(next) = next.filter(|&at| at <= bounds.victory_tick) else {
                break;
            };
            tick = next;
        }
        result.samples.shrink_to_fit();
        result
    }
}

struct Member<'a> {
    slot: LobbyPlayerSlot,
    pawn: Option<MapPlayer>,
    frame: Option<HeroFrame>,
    changes: &'a [(GameTick, Option<HeroFrame>)],
}

impl<'a> Member<'a> {
    fn new(slot: LobbyPlayerSlot, heroes: &'a HeroStates, tick: GameTick) -> Self {
        let changes = heroes.changes(slot);
        let first = changes.partition_point(|(at, _)| *at <= tick);
        Self {
            slot,
            pawn: None,
            frame: heroes.at(slot, tick),
            changes: &changes[first..],
        }
    }

    fn advance(&mut self, tick: GameTick) {
        while let Some((&(at, frame), rest)) = self.changes.split_first()
            && at == tick
        {
            self.frame = frame;
            self.changes = rest;
        }
    }

    fn observation(&self) -> (Option<bool>, Option<WorldPosition>) {
        (
            positions::is_alive(self.frame, self.pawn.as_ref()),
            self.pawn.map(|pawn| pawn.position),
        )
    }
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the normalized score is finite and bounded between zero and 100 points"
)]
pub(super) fn score(
    observations: impl Iterator<Item = (Option<bool>, Option<WorldPosition>)> + Clone,
) -> Option<u64> {
    let radius = mean_radius_meters(observations)?;
    let ratio = radius / HALF_SCORE_RADIUS_METERS;
    let falloff = ratio * ratio.sqrt();
    Some((f64::from(MAX_SCORE * COHESION_SCALE) / (1.0 + falloff)).round() as u64)
}

fn update(members: &mut [Member<'_>], entity: EntityIndex, pawn: Option<&MapPlayer>) {
    for member in members {
        if pawn.is_some_and(|player| player.player.lobby_player_slot == member.slot) {
            member.pawn = pawn.copied();
        } else if member
            .pawn
            .is_some_and(|player| player.entity.entity_index == entity)
        {
            member.pawn = None;
        }
    }
}

fn mean_radius_meters(
    observations: impl Iterator<Item = (Option<bool>, Option<WorldPosition>)> + Clone,
) -> Option<f64> {
    let living = observations.filter_map(|(alive, position)| match alive {
        Some(false) => None,
        Some(true) => Some(position.map(|p| [p.x_units, p.y_units, p.z_units].map(f64::from))),
        None => Some(None),
    });
    let mut living_players = 0_u32;
    let mut sum = [0.0; 3];
    for point in living.clone() {
        for (total, value) in sum.iter_mut().zip(point?) {
            *total += value;
        }
        living_players += 1;
    }
    if living_players < 2 {
        return None;
    }
    let living_players = f64::from(living_players);
    let center = sum.map(|total| total / living_players);
    let mut distance = 0.0;
    for point in living {
        let [x, y, z] = point?;
        let dx = x - center[0];
        let dy = y - center[1];
        let dz = z - center[2];
        distance += (dx * dx + dy * dy + dz * dz).sqrt();
    }
    distance
        .is_finite()
        .then_some(distance * METERS_PER_WORLD_UNIT / living_players)
}
