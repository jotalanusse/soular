#[cfg(test)]
mod tests;

use std::collections::BTreeMap;

use crate::cooldowns::SIGNATURE_SLOT_COUNT;
use crate::step_history::StepHistory;
use crate::{AbilityCooldown, GameTick, Health, Lane, LobbyPlayerSlot};

/// The state of a visible hero pawn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PawnState {
    /// The pawn health: the pawn's `m_iHealth` over the controller's `m_iHealthMax`.
    pub health: Health,
    /// Whether the pawn's `m_lifeState` is alive.
    pub is_alive: bool,
}

/// Pawn and spectator readings for the same lobby slot. Their publications can arrive at different ticks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HeroFrame {
    /// `None` while the pawn is dormant. A visible pawn can die or return before its
    /// controller publishes the change.
    pub pawn: Option<PawnState>,
    /// The life state the controller publishes for the spectator portrait (`m_bAlive`).
    pub life: HeroLife,
    /// The spectator health: the controller's `m_PlayerDataGlobal.m_iHealth` over its
    /// `m_iHealthMax`, published also while the pawn is dormant.
    pub spectator_health: Health,
    pub kill_streak: i32,
}

/// The controller's published life state. A respawn deadline uses [`MatchClock::game_time_at`](crate::MatchClock::game_time_at).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum HeroLife {
    Alive,
    Dead { respawn_time: Option<f32> },
}

impl HeroLife {
    pub(super) fn dead(deadline: f32) -> Self {
        Self::Dead {
            respawn_time: (deadline.is_finite() && deadline > 0.0).then_some(deadline),
        }
    }

    /// Unrounded seconds left until the respawn at the pause-adjusted server game time,
    /// never below zero.
    pub fn respawn_seconds(self, game_time: f32) -> Option<f32> {
        let Self::Dead {
            respawn_time: Some(deadline),
        } = self
        else {
            return None;
        };
        let remaining = deadline - game_time;
        remaining.is_finite().then(|| remaining.max(0.0))
    }
}

/// Hero state by lobby slot, with optional signature cooldown histories.
#[derive(Debug, Default)]
pub struct HeroStates {
    players: BTreeMap<LobbyPlayerSlot, HeroHistory>,
}

impl HeroStates {
    /// Published changes in tick order for one lobby slot.
    pub fn changes(&self, slot: LobbyPlayerSlot) -> &[(GameTick, Option<HeroFrame>)] {
        self.players
            .get(&slot)
            .map_or_default(|history| history.changes.changes())
    }

    /// The state in effect at `tick`, or `None` when the slot has no current observation.
    pub fn at(&self, slot: LobbyPlayerSlot, tick: GameTick) -> Option<HeroFrame> {
        *self.players.get(&slot)?.changes.at(tick)?
    }

    /// The first known lane, or `None` when no lane was observed.
    pub fn original_lane(&self, slot: LobbyPlayerSlot) -> Option<Lane> {
        self.players.get(&slot)?.lane
    }

    /// One reading per signature slot. A slot is `None` when its cooldown was unavailable or cooldowns were omitted from the plan.
    pub fn cooldowns(
        &self,
        slot: LobbyPlayerSlot,
        tick: GameTick,
    ) -> [Option<AbilityCooldown>; SIGNATURE_SLOT_COUNT] {
        self.players
            .get(&slot)
            .and_then(|history| history.cooldowns.at(tick).copied())
            .unwrap_or_default()
    }

    pub(super) fn record_packet(
        &mut self,
        tick: GameTick,
        observations: impl Iterator<Item = HeroObservation>,
    ) {
        for observation in observations {
            let history = self.players.entry(observation.slot).or_default();
            history.lane = history.lane.or(observation.lane);
            history.was_seen_in_packet = true;
            history.changes.record(tick, Some(observation.frame));
        }
        for history in self.players.values_mut() {
            if !std::mem::take(&mut history.was_seen_in_packet)
                && history.changes.latest().is_some_and(Option::is_some)
            {
                history.changes.record(tick, None);
            }
        }
    }

    pub(super) fn record_cooldowns(
        &mut self,
        slot: LobbyPlayerSlot,
        tick: GameTick,
        cooldowns: [Option<AbilityCooldown>; SIGNATURE_SLOT_COUNT],
    ) {
        self.players
            .entry(slot)
            .or_default()
            .cooldowns
            .record(tick, cooldowns);
    }
}

pub(super) struct HeroObservation {
    pub(super) slot: LobbyPlayerSlot,
    pub(super) lane: Option<Lane>,
    pub(super) frame: HeroFrame,
}

#[derive(Debug, Default)]
struct HeroHistory {
    was_seen_in_packet: bool,
    lane: Option<Lane>,
    changes: StepHistory<Option<HeroFrame>>,
    cooldowns: StepHistory<[Option<AbilityCooldown>; SIGNATURE_SLOT_COUNT]>,
}
