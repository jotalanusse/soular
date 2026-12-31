mod history;
mod source;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, HashSet};
use std::num::NonZeroU32;
use std::sync::Arc;

use soular_demo::ids::EntityHandle;

use crate::{
    EntityIndex, EntityInstance, GameTick, HeroId, Lane, MatchBounds, MatchTeam, Player, Team,
};

pub(crate) use history::{History, Recorder};
pub(crate) use source::{SpatialCollector, position};

/// The histories retained by [`ReplayPlan::with_spatial`](crate::ReplayPlan::with_spatial).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpatialDetail {
    /// Players, objectives and zipline nodes.
    Core,
    /// All core histories plus trooper positions.
    WithTroopers,
}

/// A three-dimensional position in the game's world units.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WorldPosition {
    pub x_units: f32,
    pub y_units: f32,
    pub z_units: f32,
}

impl WorldPosition {
    pub fn distance_squared(self, other: Self) -> f64 {
        let dx = f64::from(self.x_units) - f64::from(other.x_units);
        let dy = f64::from(self.y_units) - f64::from(other.y_units);
        let dz = f64::from(self.z_units) - f64::from(other.z_units);
        dx * dx + dy * dy + dz * dz
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MapBounds {
    min_units: [f32; 2],
    max_units: [f32; 2],
}

impl MapBounds {
    pub fn new(min_units: [f32; 2], max_units: [f32; 2]) -> Option<Self> {
        min_units
            .into_iter()
            .zip(max_units)
            .all(|(min, max)| {
                min.is_finite() && max.is_finite() && (max - min).is_finite() && max > min
            })
            .then_some(Self {
                min_units,
                max_units,
            })
    }

    pub fn min_units(self) -> [f32; 2] {
        self.min_units
    }

    pub fn max_units(self) -> [f32; 2] {
        self.max_units
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Health {
    pub current: u32,
    pub maximum: Option<NonZeroU32>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MapPlayer {
    pub entity: EntityInstance,
    pub player: Player,
    pub hero: HeroId,
    pub position: WorldPosition,
    pub health: Health,
    pub interpolation_frame: u8,
    /// Whether the pawn's `m_lifeState` is alive. Dead pawns have zero displayed health.
    pub is_alive: bool,
}

impl MapPlayer {
    pub fn pose_key(&self) -> (EntityInstance, u8) {
        (self.entity, self.interpolation_frame)
    }
}

/// A player's cumulative distance along the recorded path, in world units.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlayerTravel {
    pub tick: GameTick,
    pub player: Player,
    pub distance_units: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ObjectiveKind {
    Guardian,
    Walker,
    BaseGuardian,
    BaseSentry,
    DestroyableBuilding,
    Patron,
    MidBoss,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MapObjective {
    pub entity: EntityInstance,
    pub kind: ObjectiveKind,
    pub team: Team,
    pub position: WorldPosition,
    pub health: Health,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MapTrooper {
    pub entity: EntityInstance,
    pub team: MatchTeam,
    pub position: WorldPosition,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ZiplineNode {
    pub entity: EntityInstance,
    pub team: Team,
    pub position: WorldPosition,
    pub lane: Lane,
    pub distance_units: f32,
    pub connections: Arc<[EntityHandle]>,
}

/// Estimated heap bytes retained by each history, counting shared zipline links once.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MapIndexMemory {
    pub players: usize,
    pub objectives: usize,
    pub troopers: usize,
    pub ziplines: usize,
}

impl MapIndexMemory {
    pub fn total_bytes(self) -> usize {
        self.players + self.objectives + self.troopers + self.ziplines
    }
}

/// A spatial index for queries between live start and victory, inclusive.
///
/// ```no_run
/// use soular_analysis::{Metric, ReplayPlan, SpatialDetail};
///
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// let replay = ReplayPlan::new(std::iter::empty::<Metric>())
///     .with_spatial(SpatialDetail::Core)
///     .open("match.dem")?;
/// let map = replay.spatial().ok_or("missing map")?;
/// let bounds = map.match_bounds();
/// for tick in [bounds.first_tick, bounds.victory_tick] {
///     let frame = map.frame_at(tick).ok_or("tick outside match")?;
///     println!("{} objectives at {tick}", frame.objectives.len());
/// }
/// # Ok(())
/// # }
/// ```
#[derive(Debug)]
pub struct ReplayMap {
    bounds: Option<MapBounds>,
    match_bounds: MatchBounds,
    players: History<MapPlayer>,
    dead_players: History<MapPlayer>,
    objectives: History<MapObjective>,
    troopers: Option<History<MapTrooper>>,
    ziplines: History<ZiplineNode>,
}

impl ReplayMap {
    /// The inclusive range accepted by [`Self::frame_at`].
    pub fn match_bounds(&self) -> MatchBounds {
        self.match_bounds
    }

    /// Position updates and removals after the live-start frame, in publication order.
    pub fn player_changes(
        &self,
    ) -> impl Iterator<Item = (GameTick, EntityIndex, Option<&MapPlayer>)> {
        self.players
            .changes_after(self.match_bounds.first_tick)
            .take_while(|(tick, _, _)| *tick <= self.match_bounds.victory_tick)
    }

    /// Cumulative 3D path length at each movement tick, excluding interpolation and lifetime breaks.
    pub fn player_travel(&self) -> impl Iterator<Item = PlayerTravel> {
        let mut previous = BTreeMap::new();
        for player in self.players.frame_at(self.match_bounds.first_tick) {
            previous.insert(player.entity.entity_index, player);
        }
        let mut totals = BTreeMap::new();
        self.player_changes()
            .filter_map(move |(tick, index, current)| {
                let Some(&current) = current else {
                    previous.remove(&index);
                    return None;
                };
                let last = previous.insert(index, current)?;
                if !last.is_alive
                    || last.player != current.player
                    || last.hero != current.hero
                    || last.pose_key() != current.pose_key()
                    || last.position == current.position
                {
                    return None;
                }
                let total = totals
                    .entry(current.player.lobby_player_slot)
                    .or_insert(0.0);
                *total += current.position.distance_squared(last.position).sqrt();
                Some(PlayerTravel {
                    tick,
                    player: current.player,
                    distance_units: *total,
                })
            })
    }

    pub fn bounds(&self) -> Option<MapBounds> {
        self.bounds
    }

    /// Whether the plan retained trooper positions. Without them, every frame's trooper list is empty.
    pub fn has_troopers(&self) -> bool {
        self.troopers.is_some()
    }

    /// A snapshot at the end of `tick`, or `None` outside the match bounds.
    pub fn frame_at(&self, tick: GameTick) -> Option<MapFrame> {
        Some(MapFrame {
            tick,
            players: self.players_at(tick)?,
            objectives: self.objectives.frame_at(tick),
            troopers: self
                .troopers
                .as_ref()
                .map_or_else(Vec::new, |history| history.frame_at(tick)),
            ziplines: self.ziplines.frame_at(tick),
        })
    }

    /// Displayed players, including dead pawns only on the tick of death.
    pub fn players_at(&self, tick: GameTick) -> Option<Vec<MapPlayer>> {
        (self.match_bounds.first_tick..=self.match_bounds.victory_tick)
            .contains(&tick)
            .then(|| self.players.frame_at(tick))
    }

    /// Visible, identified pawns at the given tick, including their positions while dead.
    /// A dead pawn can move to its spawn point before returning to play.
    pub fn observed_players_at(&self, tick: GameTick) -> Option<Vec<MapPlayer>> {
        let mut players = self.players_at(tick)?;
        players.extend(self.dead_players.frame_at(tick));
        players.sort_unstable_by_key(|player| player.entity.entity_index);
        Some(players)
    }

    /// The estimated heap size of the retained histories, in bytes.
    pub fn index_size_bytes(&self) -> usize {
        self.index_memory().total_bytes()
    }

    /// The estimated heap size of each retained history, in bytes.
    pub fn index_memory(&self) -> MapIndexMemory {
        let mut connections = HashSet::new();
        let ziplines = self.ziplines.size_bytes()
            + self.ziplines.additional_size_bytes(|node| {
                if connections.insert(node.connections.as_ptr()) {
                    node.connections.len() * size_of::<EntityHandle>() + 2 * size_of::<usize>()
                } else {
                    0
                }
            });
        MapIndexMemory {
            players: self.players.size_bytes() + self.dead_players.size_bytes(),
            objectives: self.objectives.size_bytes(),
            troopers: self.troopers.as_ref().map_or(0, History::size_bytes),
            ziplines,
        }
    }
}

#[derive(Debug)]
pub struct MapFrame {
    pub tick: GameTick,
    pub players: Vec<MapPlayer>,
    pub objectives: Vec<MapObjective>,
    pub troopers: Vec<MapTrooper>,
    pub ziplines: Vec<ZiplineNode>,
}
