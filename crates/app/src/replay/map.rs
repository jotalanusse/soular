mod camera;
mod frame;
mod geometry;
mod layers;
mod markers;
mod movement;
mod paint;
#[cfg(test)]
pub(in crate::replay) mod painted_bounds;
mod panel;
mod placement;
mod players;
mod presence;
mod sprite;
mod style;
#[cfg(test)]
pub(super) mod tests;

use std::collections::BTreeMap;
use std::sync::Arc;

use soular_analysis::{
    EntityInstance, GameTick, HeroId, LobbyPlayerSlot, MapPlayer, MatchTeam, ObjectiveKind,
    ReplayMap, WorldObjectives,
};
use soular_game_data::ReplayMapArtwork;

use crate::artwork::map_image;

use self::geometry::{MapPoint, MapRoutes, MapTransform};
use self::markers::{Marker, ObjectiveMarkers};
use self::movement::Movement;
use self::panel::MapPaint;
use self::presence::Presence;
use self::style::MapStyle;

pub(super) use self::camera::MapCamera;
pub(super) use self::frame::MapFrames;
pub(super) use self::markers::authored_position;
pub(super) use self::paint::TrailPaths;
#[cfg(test)]
pub(super) use self::panel::zoom_text;
pub(super) use self::panel::{MapPresentation, unavailable};
pub(super) use self::placement::PlacementMode;
pub(super) use self::players::PlayerLayout;
pub(super) use self::presence::PresenceView;
pub(super) use self::sprite::MarkerImages;
pub(crate) use layers::{MapLayer, MapLayers};

pub(super) struct MatchMap {
    pub(super) index_memory: soular_analysis::MapIndexMemory,
    replay: Arc<ReplayMap>,
    world: Option<WorldObjectives>,
    markers: ObjectiveMarkers,
    artwork: &'static ReplayMapArtwork,
    surface: &'static str,
    transform: MapTransform,
    movement: Movement,
    presence: Presence,
    portraits: BTreeMap<HeroId, &'static str>,
    patron_pits: Option<[(MapPoint, f32); 2]>,
}

impl MatchMap {
    pub(super) fn new(
        replay: Arc<ReplayMap>,
        world: Option<WorldObjectives>,
        artwork: &'static ReplayMapArtwork,
        clock: &soular_analysis::MatchClock,
    ) -> Option<Self> {
        let bounds = replay.bounds().map_or(artwork.bounds_units, |bounds| {
            [
                bounds.min_units().map(f64::from),
                bounds.max_units().map(f64::from),
            ]
        });
        let transform = MapTransform::new(bounds)?;
        let movement = Movement::new(&replay, clock, transform);
        let presence = Presence::new(
            &movement,
            clock.game_time_at(replay.match_bounds().victory_tick),
            transform,
        );
        Some(Self {
            movement,
            presence,
            index_memory: replay.index_memory(),
            replay,
            world,
            markers: ObjectiveMarkers::new(artwork, transform),
            artwork,
            surface: map_image(&artwork.surface)?,
            transform,
            portraits: artwork
                .hero_portraits
                .iter()
                .filter_map(|(&hero, key)| Some((hero, map_image(key)?)))
                .collect(),
            patron_pits: artwork.patron_pits.as_ref().map(|pits| {
                [&pits.amber, &pits.sapphire].map(|pit| {
                    (
                        transform.project(authored_position(pit.position_units)),
                        transform.distance_fraction(pit.radius_units),
                    )
                })
            }),
        })
    }

    pub(super) fn snapshot(&self, tick: GameTick) -> Option<MapSnapshot> {
        let frame = self.replay.frame_at(tick)?;
        let mut structures = Vec::new();
        let mut patrons = Vec::new();
        let mut has_live_mid_boss = false;
        for objective in frame.objectives {
            let position = self.transform.project(objective.position);
            let team = MatchTeam::from_team(objective.team);
            match objective.kind {
                ObjectiveKind::BaseSentry => {}
                ObjectiveKind::DestroyableBuilding => {
                    let world = objective.position;
                    if self
                        .artwork
                        .shrine_site_index([f64::from(world.x_units), f64::from(world.y_units)])
                        .is_some()
                    {
                        structures.push((position, objective.kind, team));
                    }
                }
                ObjectiveKind::Patron => {
                    if let Some(team) = team {
                        patrons.push((position, team));
                    }
                }
                ObjectiveKind::MidBoss => has_live_mid_boss = true,
                ObjectiveKind::Guardian | ObjectiveKind::Walker | ObjectiveKind::BaseGuardian => {
                    structures.push((position, objective.kind, team));
                }
            }
        }
        let players = self.player_markers(frame.players);
        let troopers = frame
            .troopers
            .into_iter()
            .map(|trooper| TrooperMarker {
                entity: trooper.entity,
                position: self.transform.project(trooper.position),
                team: trooper.team,
            })
            .collect();
        Some(MapSnapshot {
            tick,
            routes: MapRoutes::new(&frame.ziplines, self.transform),
            players,
            structures,
            patrons,
            has_live_mid_boss,
            markers: self
                .markers
                .snapshot(self.world.as_ref(), tick, self.transform),
            troopers,
        })
    }

    fn players_at(&self, tick: GameTick) -> Option<Vec<HeroMarker>> {
        self.replay
            .players_at(tick)
            .map(|players| self.player_markers(players))
    }

    fn player_markers(&self, players: Vec<MapPlayer>) -> Vec<HeroMarker> {
        let mut markers: Vec<_> = players
            .into_iter()
            .filter(|player| player.is_alive)
            .map(|player| HeroMarker {
                entity: player.entity,
                interpolation_frame: player.interpolation_frame,
                position: self.transform.project(player.position),
                slot: player.player.lobby_player_slot,
                hero: player.hero,
                team: player.player.team,
            })
            .collect();
        markers.sort_unstable_by_key(|hero| hero.slot);
        markers
    }
}

pub(super) struct MapSnapshot {
    pub(super) tick: GameTick,
    routes: MapRoutes,
    players: Vec<HeroMarker>,
    structures: Vec<(MapPoint, ObjectiveKind, Option<MatchTeam>)>,
    patrons: Vec<(MapPoint, MatchTeam)>,
    has_live_mid_boss: bool,
    markers: Vec<Marker>,
    troopers: Vec<TrooperMarker>,
}

#[derive(Clone, Copy)]
struct HeroMarker {
    entity: EntityInstance,
    interpolation_frame: u8,
    position: MapPoint,
    slot: LobbyPlayerSlot,
    hero: HeroId,
    team: MatchTeam,
}

impl HeroMarker {
    fn pose_key(self) -> (EntityInstance, u8) {
        (self.entity, self.interpolation_frame)
    }
}

#[derive(Clone, Copy)]
struct TrooperMarker {
    entity: EntityInstance,
    position: MapPoint,
    team: MatchTeam,
}
