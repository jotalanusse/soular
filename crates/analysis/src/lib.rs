//! Match observations and histories from a Deadlock replay.
//!
//! Choose the data to collect with [`ReplayPlan`]. The scan reads a normal match from the first live tick through the end of the victory tick. Query the resulting [`ReplayAnalysis`] as often as needed without reopening the file.
//!
//! # Count assists through the first minute
//!
//! A controller can publish several credits at once. Sum [`Observation::amount`] through the chosen time. [`MatchClock::seconds_at`] accounts for pauses.
//!
//! ```no_run
//! use soular_analysis::{PlayerMetric, ReplayPlan};
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let replay = ReplayPlan::new([PlayerMetric::Assists])
//!     .with_match_clock()
//!     .open("match.dem")?;
//! let clock = replay.match_clock().ok_or("missing clock")?;
//! let assists = replay.player_series(PlayerMetric::Assists).ok_or("missing assists")?;
//! let total: u64 = assists.iter()
//!     .filter(|row| clock.seconds_at(row.tick) <= 60.0)
//!     .map(|row| u64::from(row.amount))
//!     .sum();
//! println!("{total} assists");
//! # Ok(())
//! # }
//! ```
//!
//! # Choose a reading
//!
//! - Count occurrences with [`PlayerMetric`] or [`ObjectiveMetric`]. A requested series with no observations has a total of zero. An unrequested series is `None`.
//! - Read state at a [`GameTick`] with [`PlayerCounters::at`], [`HeroStates::at`] or [`Inventories::slots_at`]. Keep unknown readings separate from zero.
//! - Inspect attributed events with [`ReplayPlan::with_transcript`] or sample positions with [`ReplayPlan::with_spatial`].
//! - Use [`ReplayPlan::read`] for sequential demo bytes and [`ReplayPlan::analyze_demo`] for progress reporting or cancellation.

mod clock;
mod cooldowns;
mod economy;
mod error;
mod hero_states;
mod identity;
mod inventory;
mod match_team;
mod observation;
mod player_counters;
mod replay;
mod source;
mod spatial;
mod step_history;
mod transcript;
mod world;

use std::fmt;

pub use soular_demo::ids::{
    EntityIndex, EntitySerial, GameTick, GameVersion, HeroId, Lane, LobbyPlayerSlot, MatchId, Team,
};

pub use clock::{MatchClock, MatchPause};
pub use cooldowns::{AbilityCooldown, SIGNATURE_SLOT_COUNT};
pub use economy::{PlayerNetWorth, TeamNetWorth};
pub use error::AnalysisError;
pub use hero_states::{HeroFrame, HeroLife, HeroStates, PawnState};
pub use identity::{PlayerIdentity, PlayerName};
pub use inventory::{ITEM_SLOT_COUNT, Inventories, InventorySlot};
pub use match_team::MatchTeam;
pub use observation::Observation;
pub use player_counters::{PlayerCounters, PlayerTotals};
pub use replay::{
    MatchBounds, Metric, ObjectiveMetric, PlayerMetric, ReplayAnalysis, ReplayParts, ReplayPlan,
    ScanProgress, ScanStatistics,
};
pub use source::MatchStart;
pub use spatial::{
    Health, MapBounds, MapFrame, MapIndexMemory, MapObjective, MapPlayer, MapTrooper,
    ObjectiveKind, PlayerTravel, ReplayMap, SpatialDetail, WorldPosition, ZiplineNode,
};
pub use transcript::{MatchEvent, MatchEventKind};
pub use world::{
    BridgeBuffKind, MapBridgeBuff, MapLaneShop, MapRift, RiftPhase, StructureLoss, WorldEvent,
    WorldEventKind, WorldObjectiveFrame, WorldObjectives,
};

/// A lobby slot and its team in this match. The slot does not identify an account across matches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Player {
    pub lobby_player_slot: LobbyPlayerSlot,
    pub team: MatchTeam,
}

/// A roster entry from [`Metric::Roster`]. Debug formatting omits the display name.
#[derive(Clone, PartialEq, Eq)]
pub struct RosterPlayer {
    pub player: Player,
    pub hero_id: Option<HeroId>,
    /// The last non-empty controller name recorded through victory, without control characters
    /// or outer whitespace.
    pub display_name: Option<String>,
}

impl fmt::Debug for RosterPlayer {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("RosterPlayer")
            .field("player", &self.player)
            .field("hero_id", &self.hero_id)
            .finish_non_exhaustive()
    }
}

/// One lifetime of an entity. Reusing an index assigns a new serial number.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EntityInstance {
    pub entity_index: EntityIndex,
    pub serial_number: EntitySerial,
}
