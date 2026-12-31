use std::collections::BTreeMap;
use std::num::NonZeroU32;
use std::sync::Arc;

use soular_demo::entities::{Entities, EntityView, Schema, ServerSettings};
use soular_demo::ids::EntityHandle;
use soular_schemas::shared::family;
use soular_schemas::{Family, ViewSet, with_view_set};

use crate::source::{
    BOSS_CLASS, CONTROLLER_CLASS, LIFE_ALIVE, PAWN_CLASS, RULES_CLASS, STRUCTURE_CLASSES,
};
use crate::{
    AnalysisError, EntityIndex, EntityInstance, GameTick, GameVersion, HeroId, Lane, MatchBounds,
    MatchTeam, Team,
};

use super::history::Recorder;
use super::{
    Health, MapBounds, MapObjective, MapPlayer, MapTrooper, ObjectiveKind, ReplayMap,
    SpatialDetail, WorldPosition, ZiplineNode,
};

macro_rules! position {
    ($view:expr, $settings:expr) => {{
        let origin = $view.CBodyComponent().m_skeletonInstance().m_vecOrigin();
        let settings = $settings;
        WorldPosition {
            x_units: settings.world_coordinate(origin.m_cellX(), origin.m_vecX()),
            y_units: settings.world_coordinate(origin.m_cellY(), origin.m_vecY()),
            z_units: settings.world_coordinate(origin.m_cellZ(), origin.m_vecZ()),
        }
    }};
}

pub(crate) use position;

const TROOPER_CLASS: &str = family::CNPC_Trooper::NAME;
const ZIPLINE_CLASS: &str = family::CCitadelZipLineNode::NAME;

const OBJECTIVE_CLASSES: [&str; 7] = {
    let [guardian, walker, base_guardian, building, patron] = STRUCTURE_CLASSES;
    let sentry = family::CNPC_BaseDefenseSentry::NAME;
    [
        guardian,
        walker,
        base_guardian,
        sentry,
        building,
        patron,
        BOSS_CLASS,
    ]
};

macro_rules! objective {
    ($view:ty, $kind:ident $(, $life:ident)?) => {
        |entity, settings| {
            let view = <$view>::from_entity(entity)?;
            $(if u32::from(view.$life()) != LIFE_ALIVE { return None; })?
            Some(MapObjective {
                entity: instance(entity),
                kind: ObjectiveKind::$kind,
                team: Team(u32::from(view.m_iTeamNum())),
                position: position!(view, settings),
                health: health(view.m_iHealth(), view.m_iMaxHealth())?,
            })
        }
    };
}

pub(crate) struct SpatialCollector {
    detail: SpatialDetail,
    projection: Projection,
    subjects: Vec<Option<Subject>>,
    bounds: Option<MapBounds>,
    tick: Option<GameTick>,
    players: Recorder<MapPlayer>,
    dead_players: Recorder<MapPlayer>,
    objectives: Recorder<MapObjective>,
    troopers: Recorder<MapTrooper>,
    ziplines: Recorder<ZiplineNode>,
    controllers: BTreeMap<EntityIndex, EntityHandle>,
    pending_pawns: Vec<EntityIndex>,
}

impl SpatialCollector {
    pub(crate) fn new(
        game_version: GameVersion,
        detail: SpatialDetail,
    ) -> Result<Self, AnalysisError> {
        Ok(Self {
            detail,
            projection: Projection::new(game_version)?,
            subjects: Vec::new(),
            bounds: None,
            tick: None,
            players: Recorder::new(),
            dead_players: Recorder::new(),
            objectives: Recorder::new(),
            troopers: Recorder::new(),
            ziplines: Recorder::new(),
            controllers: BTreeMap::new(),
            pending_pawns: Vec::new(),
        })
    }

    pub(crate) fn classes(detail: SpatialDetail) -> impl Iterator<Item = &'static str> {
        [RULES_CLASS, CONTROLLER_CLASS, PAWN_CLASS, ZIPLINE_CLASS]
            .into_iter()
            .chain(OBJECTIVE_CLASSES)
            .chain((detail == SpatialDetail::WithTroopers).then_some(TROOPER_CLASS))
    }

    pub(crate) fn collect(
        &mut self,
        tick: GameTick,
        entities: &Entities,
    ) -> Result<(), AnalysisError> {
        if self.subjects.is_empty() {
            self.subjects = self.projection.subjects(entities.schema(), self.detail)?;
        }
        if let Some(previous) = self.tick.replace(tick)
            && previous != tick
        {
            self.flush(previous);
        }
        let settings = entities.schema().settings();
        for change in entities.changes() {
            let Some(subject) = self
                .subjects
                .get(change.class_id().as_usize())
                .copied()
                .flatten()
            else {
                continue;
            };
            let index = change.entity_index();
            let visible = entities.get(index).filter(EntityView::is_visible);
            match subject {
                Subject::Rules => {
                    if let Some(bounds) = visible.and_then(self.projection.bounds) {
                        self.bounds = Some(bounds);
                    }
                }
                Subject::Controller => {
                    let next = visible.and_then(self.projection.pawn);
                    let prior = if let Some(handle) = next {
                        self.controllers.insert(index, handle)
                    } else {
                        self.controllers.remove(&index)
                    };
                    self.pending_pawns
                        .extend(prior.and_then(EntityHandle::entity_index));
                    self.pending_pawns
                        .extend(next.and_then(EntityHandle::entity_index));
                }
                Subject::Player => self.pending_pawns.push(index),
                Subject::Objective(read) => self.objectives.record(
                    index,
                    visible
                        .and_then(|entity| read(entity, settings))
                        .filter(|value| valid(value.position)),
                ),
                Subject::Trooper => self.troopers.record(
                    index,
                    visible
                        .and_then(|entity| (self.projection.trooper)(entity, settings))
                        .filter(|value| valid(value.position)),
                ),
                Subject::Zipline => self.ziplines.record(
                    index,
                    visible
                        .and_then(|entity| (self.projection.zipline)(entity, settings))
                        .filter(|value| valid(value.position) && value.distance_units.is_finite()),
                ),
            }
        }
        self.pending_pawns.sort_unstable();
        self.pending_pawns.dedup();
        self.pending_pawns.retain(|&index| {
            let player = entities
                .get(index)
                .filter(EntityView::is_visible)
                .and_then(|entity| (self.projection.player)(entity, entities))
                .filter(|value| valid(value.position));
            let has_died = player.is_some_and(|value| !value.is_alive)
                && self
                    .players
                    .current(index)
                    .is_some_and(|value| value.is_alive);
            self.players
                .record(index, player.filter(|value| value.is_alive || has_died));
            self.dead_players
                .record_if_changed(index, player.filter(|value| !value.is_alive && !has_died));
            has_died
        });
        Ok(())
    }

    pub(crate) fn finish(mut self, match_bounds: MatchBounds) -> ReplayMap {
        if let Some(tick) = self.tick {
            self.flush(tick);
        }
        ReplayMap {
            bounds: self.bounds,
            match_bounds,
            players: self.players.finish(),
            dead_players: self.dead_players.finish(),
            objectives: self.objectives.finish(),
            troopers: (self.detail == SpatialDetail::WithTroopers).then(|| self.troopers.finish()),
            ziplines: self.ziplines.finish(),
        }
    }

    fn flush(&mut self, tick: GameTick) {
        self.players.flush(tick);
        self.dead_players.flush(tick);
        self.objectives.flush(tick);
        self.troopers.flush(tick);
        self.ziplines.flush(tick);
    }
}

type ObjectiveReader = fn(EntityView<'_>, &ServerSettings) -> Option<MapObjective>;

#[derive(Clone, Copy)]
enum Subject {
    Rules,
    Controller,
    Player,
    Objective(ObjectiveReader),
    Trooper,
    Zipline,
}

struct Projection {
    bounds: fn(EntityView<'_>) -> Option<MapBounds>,
    pawn: fn(EntityView<'_>) -> Option<EntityHandle>,
    player: fn(EntityView<'_>, &Entities) -> Option<MapPlayer>,
    trooper: fn(EntityView<'_>, &ServerSettings) -> Option<MapTrooper>,
    zipline: fn(EntityView<'_>, &ServerSettings) -> Option<ZiplineNode>,
    objectives: [ObjectiveReader; 7],
}

impl Projection {
    fn new(game_version: GameVersion) -> Result<Self, AnalysisError> {
        let view_set = ViewSet::from_game_version(game_version)
            .ok_or(AnalysisError::MissingViewSet { game_version })?;
        Ok(with_view_set!(view_set, views => Self {
            bounds: |entity| {
                let view = views::CCitadelGameRulesProxy::from_entity(entity)?.m_pGameRules()?;
                let mins = view.m_vMinimapMins();
                let maxs = view.m_vMinimapMaxs();
                MapBounds::new([mins.x, mins.y], [maxs.x, maxs.y])
            },
            pawn: |entity| {
                let controller = views::CCitadelPlayerController::from_entity(entity)?;
                let handle = controller.m_hHeroPawn().handle;
                handle.entity_index().map(|_| handle)
            },
            player: |entity, entities| {
                let pawn = views::CCitadelPlayerPawn::from_entity(entity)?;
                let is_alive = u32::from(pawn.m_lifeState()) == LIFE_ALIVE;
                let controller_entity = entities.entity_by_handle(pawn.m_hDefaultController().handle)?;
                let controller = views::CCitadelPlayerController::from_entity(controller_entity)?;
                if !controller_entity.is_visible() || !controller.m_hHeroPawn().handle.refers_to(entity.entity_index(), entity.serial_number()) {
                    return None;
                }
                let player = crate::source::player(controller.m_unLobbyPlayerSlot().0, controller.m_iTeamNum())?;
                let hero = HeroId(pawn.m_CCitadelHeroComponent().m_spawnedHero().m_nHeroID().0);
                Some(MapPlayer {
                    entity: instance(entity),
                    player,
                    hero,
                    position: position!(pawn, entities.schema().settings()),
                    health: if is_alive {
                        health(pawn.m_iHealth(), controller.m_PlayerDataGlobal().m_iHealthMax())?
                    } else {
                        Health { current: 0, maximum: None }
                    },
                    interpolation_frame: pawn.m_ubInterpolationFrame(),
                    is_alive,
                })
            },
            trooper: |entity, settings| {
                let view = views::CNPC_Trooper::from_entity(entity)?;
                let team = MatchTeam::from_team(Team(u32::from(view.m_iTeamNum())))?;
                if u32::from(view.m_lifeState()) != LIFE_ALIVE || view.m_iHealth() <= 0 {
                    return None;
                }
                Some(MapTrooper { entity: instance(entity), team, position: position!(view, settings) })
            },
            zipline: |entity, settings| {
                let view = views::CCitadelZipLineNode::from_entity(entity)?;
                Some(ZiplineNode {
                    entity: instance(entity),
                    team: Team(u32::from(view.m_iTeamNum())),
                    position: position!(view, settings),
                    lane: Lane(view.m_iPrimaryLane()),
                    distance_units: view.m_flCumulativeDistance(),
                    connections: view.m_vecConnections().iter().map(|handle| handle.handle).collect::<Arc<[_]>>(),
                })
            },
            objectives: [
                objective!(views::CNPC_TrooperBoss, Guardian, m_lifeState),
                objective!(views::CNPC_Boss_Tier2, Walker, m_lifeState),
                objective!(views::CNPC_BarrackBoss, BaseGuardian, m_lifeState),
                objective!(views::CNPC_BaseDefenseSentry, BaseSentry),
                objective!(views::CCitadel_Destroyable_Building, DestroyableBuilding),
                objective!(views::CNPC_Boss_Tier3, Patron, m_lifeState),
                objective!(views::CNPC_MidBoss, MidBoss, m_lifeState),
            ],
        }))
    }

    fn subjects(
        &self,
        schema: &Schema,
        detail: SpatialDetail,
    ) -> Result<Vec<Option<Subject>>, AnalysisError> {
        let mut subjects = vec![None; schema.classes().len()];
        let mut bind = |name, subject| -> Result<(), AnalysisError> {
            let class = schema
                .class_by_name(name)
                .ok_or(AnalysisError::MissingClass { name })?;
            subjects[class.class_id.as_usize()] = Some(subject);
            Ok(())
        };
        bind(RULES_CLASS, Subject::Rules)?;
        bind(CONTROLLER_CLASS, Subject::Controller)?;
        bind(PAWN_CLASS, Subject::Player)?;
        bind(ZIPLINE_CLASS, Subject::Zipline)?;
        for (name, read) in OBJECTIVE_CLASSES.into_iter().zip(self.objectives) {
            bind(name, Subject::Objective(read))?;
        }
        if detail == SpatialDetail::WithTroopers {
            bind(TROOPER_CLASS, Subject::Trooper)?;
        }
        Ok(subjects)
    }
}

fn instance(entity: EntityView<'_>) -> EntityInstance {
    EntityInstance {
        entity_index: entity.entity_index(),
        serial_number: entity.serial_number(),
    }
}

fn health(current: i32, maximum: i32) -> Option<Health> {
    let current = NonZeroU32::new(u32::try_from(current).ok()?)?.get();
    let maximum = u32::try_from(maximum).ok().and_then(NonZeroU32::new);
    Some(Health { current, maximum })
}

fn valid(position: WorldPosition) -> bool {
    position.x_units.is_finite() && position.y_units.is_finite() && position.z_units.is_finite()
}
