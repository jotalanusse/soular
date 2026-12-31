use soular_demo::entities::EntityView;
use soular_schemas::{ViewSet, with_view_set};

use crate::source::STRUCTURE_CLASSES;
use crate::world::lane_from_index;

use crate::{
    AnalysisError, EntityInstance, GameTick, GameVersion, Lane, MatchTeam, ObjectiveKind, Team,
    WorldPosition,
};

const FIRST_PATRON_PHASE: u32 = soular_types::type_set_constant!(ETier3Phase_t::ETier3Phase_Phase1);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StructureLoss {
    pub tick: GameTick,
    pub entity: EntityInstance,
    pub owner: MatchTeam,
    pub kind: ObjectiveKind,
    pub lane: Option<Lane>,
    pub position: Option<WorldPosition>,
}

#[derive(Clone, Copy)]
pub(super) struct StructureProjection(fn(EntityView<'_>) -> Option<Structure>);

impl StructureProjection {
    pub(super) fn new(game_version: GameVersion) -> Result<Self, AnalysisError> {
        let view_set = ViewSet::from_game_version(game_version)
            .ok_or(AnalysisError::MissingViewSet { game_version })?;
        Ok(with_view_set!(view_set, views => Self(|entity| {
            let [guardian, walker, base_guardian, building, patron] = STRUCTURE_CLASSES;
            let (kind, team, lane) = if entity.class_name() == guardian {
                let view = views::CNPC_TrooperBoss::from_entity(entity)?;
                (ObjectiveKind::Guardian, view.m_iTeamNum(), Some(view.m_iLane()))
            } else if entity.class_name() == walker {
                let view = views::CNPC_Boss_Tier2::from_entity(entity)?;
                (ObjectiveKind::Walker, view.m_iTeamNum(), Some(view.m_iLane()))
            } else if entity.class_name() == base_guardian {
                let view = views::CNPC_BarrackBoss::from_entity(entity)?;
                (ObjectiveKind::BaseGuardian, view.m_iTeamNum(), Some(view.m_iLane()))
            } else if entity.class_name() == building {
                let view = views::CCitadel_Destroyable_Building::from_entity(entity)?;
                (ObjectiveKind::DestroyableBuilding, view.m_iTeamNum(), None)
            } else if entity.class_name() == patron {
                let view = views::CNPC_Boss_Tier3::from_entity(entity)?;
                if view.m_ePhase().0 != FIRST_PATRON_PHASE {
                    return None;
                }
                (ObjectiveKind::Patron, view.m_iTeamNum(), None)
            } else {
                return None;
            };
            Some(Structure {
                owner: MatchTeam::from_team(Team(u32::from(team)))?,
                kind,
                lane: lane.and_then(lane_from_index),
            })
        })))
    }

    pub(super) fn observe(
        self,
        tick: GameTick,
        entity: EntityView<'_>,
        position: Option<WorldPosition>,
    ) -> Option<StructureLoss> {
        let structure = (self.0)(entity)?;
        Some(StructureLoss {
            tick,
            entity: EntityInstance {
                entity_index: entity.entity_index(),
                serial_number: entity.serial_number(),
            },
            owner: structure.owner,
            kind: structure.kind,
            lane: structure.lane,
            position,
        })
    }
}

struct Structure {
    owner: MatchTeam,
    kind: ObjectiveKind,
    lane: Option<Lane>,
}
