use std::collections::BTreeMap;

use crate::step_history::StepHistory;
use crate::{GameTick, LobbyPlayerSlot};

/// The published player-controller counters effective at a replay tick.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlayerTotals {
    pub hero_damage: Option<u32>,
    pub hero_healing: Option<u32>,
    pub objective_damage: Option<u32>,
    pub last_hits: Option<u32>,
}

/// Controller histories from [`ReplayPlan::with_player_counters`](crate::ReplayPlan::with_player_counters). A final update can arrive after victory. Use [`Self::at`] for what was known at victory and [`Self::changes`] for later publications.
///
/// ```no_run
/// use soular_analysis::{Metric, ReplayPlan};
///
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// let replay = ReplayPlan::new([Metric::Roster]).with_player_counters().open("match.dem")?;
/// let counters = replay.player_counters().ok_or("missing counters")?;
/// for row in replay.roster().ok_or("missing roster")? {
///     let slot = row.player.lobby_player_slot;
///     let damage = counters.at(slot, replay.bounds().victory_tick)
///         .and_then(|totals| totals.hero_damage);
///     if let Some(value) = damage {
///         println!("slot {slot} dealt {value} hero damage through victory");
///     }
/// }
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Default)]
pub struct PlayerCounters {
    players: BTreeMap<LobbyPlayerSlot, StepHistory<PlayerTotals>>,
}

impl PlayerCounters {
    /// Published changes in tick order, including final updates after victory.
    pub fn changes(&self, slot: LobbyPlayerSlot) -> &[(GameTick, PlayerTotals)] {
        self.players.get(&slot).map_or_default(StepHistory::changes)
    }

    /// The last totals published at or before `tick`, or `None` before the first publication for this slot.
    pub fn at(&self, slot: LobbyPlayerSlot, tick: GameTick) -> Option<PlayerTotals> {
        self.players.get(&slot)?.at(tick).copied()
    }

    pub(crate) fn record(&mut self, slot: LobbyPlayerSlot, tick: GameTick, totals: PlayerTotals) {
        self.players.entry(slot).or_default().record(tick, totals);
    }
}
