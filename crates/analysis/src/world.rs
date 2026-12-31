mod structures;

use std::collections::BTreeMap;

use soular_demo::entities::{Entities, EntityChangeKind, EntityView, ServerSettings};
use soular_demo::ids::{ClassId, StringToken};
use soular_schemas::shared::family;
use soular_schemas::{Family, VectorWS, ViewSet, with_view_set};

use crate::source::{BOSS_CLASS, RULES_CLASS, STRUCTURE_CLASSES};
use crate::spatial::{History, Recorder, position};
use crate::step_history::StepHistory;
use crate::{
    AnalysisError, EntityIndex, EntityInstance, GameTick, GameVersion, Lane, MatchBounds,
    MatchTeam, Team, WorldPosition,
};

use structures::StructureProjection;

pub use structures::StructureLoss;

const LANE_SHOP_CLASS: &str = family::CTriggerItemShop::NAME;
const BRIDGE_PICKUP_CLASS: &str = family::CCitadel_Pickup_Modifier::NAME;
const REJUVENATOR_CLASS: &str = family::CCitadelItemPickupRejuv::NAME;
const UNSCORED_RIFT_TEAM: i32 = -1;
const INVALID_LANE: u32 = soular_types::type_set_constant!(CMsgLaneColor::k_ELaneColor_Invalid);
const EMERGING_RIFT_GIVE_UP: f32 = f32::MAX;
const CAMP_WITHOUT_NEXT_SPAWN: f32 = -1.0;

macro_rules! bridge_buff {
    ($kind:ident, $pickup:literal) => {
        (
            BridgeBuffKind::$kind,
            StringToken::from_name($pickup),
            StringToken::from_name(concat!($pickup, "/", $pickup)),
        )
    };
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum BridgeBuffKind {
    Casting,
    Gun,
    Movement,
    Survival,
}

impl BridgeBuffKind {
    const NAMES: [(Self, StringToken, StringToken); 4] = [
        bridge_buff!(Casting, "casting_powerup_pickup"),
        bridge_buff!(Gun, "gun_powerup_pickup"),
        bridge_buff!(Movement, "movement_powerup_pickup"),
        bridge_buff!(Survival, "survival_powerup_pickup"),
    ];

    fn from_subclass(subclass: StringToken) -> Option<Self> {
        Self::NAMES
            .iter()
            .find(|(_, pickup, _)| *pickup == subclass)
            .map(|(kind, ..)| *kind)
    }

    pub(crate) fn from_modifier(subclass: StringToken) -> Option<Self> {
        Self::NAMES
            .iter()
            .find(|(.., modifier)| *modifier == subclass)
            .map(|(kind, ..)| *kind)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MapBridgeBuff {
    pub entity: EntityInstance,
    pub kind: BridgeBuffKind,
    pub position: WorldPosition,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MapLaneShop {
    pub owner: MatchTeam,
    pub lane: Lane,
    pub position: WorldPosition,
}

/// The state of a Rift that is up and that no team has taken. The map holds no Rift before
/// the first one, nor once one is taken or expires.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RiftPhase {
    /// Not yet open, with no give-up time; the game's word for it, as in
    /// `citadel_chatwheel_label_koth_rift_emerging`.
    Emerging,
    /// Open: a team takes it by scoring before its give-up time, when it expires.
    Contestable,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MapRift {
    pub phase: RiftPhase,
    pub position: WorldPosition,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum WorldEventKind {
    MidBossArrived,
    RejuvenatorDescending,
    BridgeBuffAppeared(BridgeBuffKind),
    RiftOpened,
    BridgeBuffEnded(BridgeBuffKind),
    RiftWon(MatchTeam),
    LaneShopClosed { owner: MatchTeam, lane: Lane },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorldEvent {
    pub tick: GameTick,
    pub kind: WorldEventKind,
    pub entity: Option<EntityInstance>,
}

/// World state and objective events from [`ReplayPlan::with_world_objectives`](crate::ReplayPlan::with_world_objectives) or the transcript.
#[derive(Debug)]
pub struct WorldObjectives {
    bounds: MatchBounds,
    lane_shops: BTreeMap<EntityInstance, StepHistory<Option<MapLaneShop>>>,
    camps: BTreeMap<[u32; 3], CampTrack>,
    bridge_buffs: Vec<BridgeTrack>,
    rift: StepHistory<Option<MapRift>>,
    rejuvenators: History<WorldPosition>,
    events: Vec<WorldEvent>,
    structure_losses: Vec<StructureLoss>,
}

impl WorldObjectives {
    /// Objective changes such as a Rift opening or a lane shop closing.
    pub fn events(&self) -> &[WorldEvent] {
        &self.events
    }

    /// Structure destruction records identified from boss kill messages.
    pub fn structure_losses(&self) -> &[StructureLoss] {
        &self.structure_losses
    }

    /// A snapshot of the tracked objectives at `tick`, or `None` outside live play.
    pub fn frame_at(&self, tick: GameTick) -> Option<WorldObjectiveFrame> {
        (self.bounds.first_tick..=self.bounds.victory_tick)
            .contains(&tick)
            .then(|| WorldObjectiveFrame {
                lane_shops: self
                    .lane_shops
                    .values()
                    .filter_map(|shop| shop.at(tick).copied().flatten())
                    .collect(),
                live_camps: self
                    .camps
                    .values()
                    .filter_map(|camp| {
                        camp.live
                            .at(tick)
                            .copied()
                            .unwrap_or(false)
                            .then_some(camp.position)
                    })
                    .collect(),
                bridge_buffs: self
                    .bridge_buffs
                    .iter()
                    .filter_map(|site| site.buff.at(tick).copied().flatten())
                    .collect(),
                rift: self.rift.at(tick).copied().flatten(),
                rejuvenators: self.rejuvenators.frame_at(tick),
            })
    }
}

#[derive(Debug)]
pub struct WorldObjectiveFrame {
    pub lane_shops: Vec<MapLaneShop>,
    pub live_camps: Vec<WorldPosition>,
    pub bridge_buffs: Vec<MapBridgeBuff>,
    pub rift: Option<MapRift>,
    pub rejuvenators: Vec<WorldPosition>,
}

pub(crate) struct WorldCollector {
    projection: WorldProjection,
    structures: StructureProjection,
    class_ids: Option<WorldClasses>,
    active_pickups: BTreeMap<EntityIndex, BridgeBuffKind>,
    lane_shops: BTreeMap<EntityInstance, StepHistory<Option<MapLaneShop>>>,
    camps: BTreeMap<[u32; 3], CampTrack>,
    bridge_buffs: Vec<BridgeTrack>,
    rift: StepHistory<Option<MapRift>>,
    rejuvenators: Recorder<WorldPosition>,
    events: Vec<WorldEvent>,
    structure_losses: Vec<StructureLoss>,
}

impl WorldCollector {
    const CLASSES: [&str; 5] = [
        RULES_CLASS,
        BRIDGE_PICKUP_CLASS,
        REJUVENATOR_CLASS,
        BOSS_CLASS,
        LANE_SHOP_CLASS,
    ];

    pub(crate) fn classes() -> impl Iterator<Item = &'static str> {
        Self::CLASSES.into_iter().chain(STRUCTURE_CLASSES)
    }

    pub(crate) fn new(
        game_version: GameVersion,
        sites: &[WorldPosition],
    ) -> Result<Self, AnalysisError> {
        let bridge_buffs = sites
            .iter()
            .copied()
            .map(|position| BridgeTrack {
                position,
                buff: StepHistory::default(),
            })
            .collect();
        Ok(Self {
            projection: WorldProjection::new(game_version)?,
            structures: StructureProjection::new(game_version)?,
            class_ids: None,
            active_pickups: BTreeMap::new(),
            lane_shops: BTreeMap::new(),
            camps: BTreeMap::new(),
            bridge_buffs,
            rift: StepHistory::default(),
            rejuvenators: Recorder::new(),
            events: Vec::new(),
            structure_losses: Vec::new(),
        })
    }

    pub(crate) fn collect(
        &mut self,
        tick: GameTick,
        entities: &Entities,
    ) -> Result<(), AnalysisError> {
        let settings = entities.schema().settings();
        let classes = if let Some(classes) = self.class_ids {
            classes
        } else {
            let classes = WorldClasses::new(entities.schema())?;
            for entity in entities
                .entities_by_class(classes.lane_shop)
                .filter(EntityView::is_visible)
            {
                let instance = EntityInstance {
                    entity_index: entity.entity_index(),
                    serial_number: entity.serial_number(),
                };
                self.record_lane_shop(
                    tick,
                    instance,
                    (self.projection.lane_shop)(entity, settings),
                );
            }
            self.class_ids = Some(classes);
            classes
        };
        for change in entities.changes() {
            let class = change.class_id();
            let index = change.entity_index();
            if class == classes.lane_shop {
                let instance = EntityInstance {
                    entity_index: index,
                    serial_number: change.serial_number(),
                };
                let shop = match change.kind() {
                    EntityChangeKind::Left => continue,
                    EntityChangeKind::Deleted => None,
                    EntityChangeKind::Created
                    | EntityChangeKind::Entered
                    | EntityChangeKind::Updated => {
                        let Some(entity) = entities
                            .get(index)
                            .filter(|entity| entity.serial_number() == instance.serial_number)
                        else {
                            continue;
                        };
                        (self.projection.lane_shop)(entity, settings)
                    }
                };
                self.record_lane_shop(tick, instance, shop);
                continue;
            }
            if ![classes.rules, classes.pickup, classes.rejuv, classes.boss].contains(&class) {
                continue;
            }
            let entity = entities.get(index).filter(EntityView::is_visible);
            if class == classes.rules {
                if let Some(entity) = entity {
                    (self.projection.rules)(entity, self, tick);
                }
            } else if class == classes.pickup {
                let pickup = entity.and_then(|entity| (self.projection.pickup)(entity, settings));
                self.record_pickup(tick, index, pickup);
            } else if class == classes.rejuv {
                if change.kind() == EntityChangeKind::Created {
                    self.events.push(WorldEvent {
                        tick,
                        kind: WorldEventKind::RejuvenatorDescending,
                        entity: None,
                    });
                }
                self.rejuvenators.record(
                    index,
                    entity.and_then(|entity| (self.projection.rejuvenator)(entity, settings)),
                );
            } else if class == classes.boss && change.kind() == EntityChangeKind::Created {
                self.events.push(WorldEvent {
                    tick,
                    kind: WorldEventKind::MidBossArrived,
                    entity: Some(EntityInstance {
                        entity_index: index,
                        serial_number: change.serial_number(),
                    }),
                });
            }
        }
        self.rejuvenators.flush(tick);
        Ok(())
    }

    fn record_lane_shop(
        &mut self,
        tick: GameTick,
        entity: EntityInstance,
        shop: Option<MapLaneShop>,
    ) {
        if let Some(shop) = shop {
            self.lane_shops
                .entry(entity)
                .or_default()
                .record(tick, Some(shop));
        } else if let Some(track) = self.lane_shops.get_mut(&entity)
            && let Some(previous) = track.latest().copied().flatten()
        {
            track.record(tick, None);
            self.events.push(WorldEvent {
                tick,
                kind: WorldEventKind::LaneShopClosed {
                    owner: previous.owner,
                    lane: previous.lane,
                },
                entity: Some(entity),
            });
        }
    }

    fn record_camp(&mut self, tick: GameTick, position: WorldPosition, deadline: f32) {
        let key = [
            position.x_units.to_bits(),
            position.y_units.to_bits(),
            position.z_units.to_bits(),
        ];
        if deadline.to_bits() != CAMP_WITHOUT_NEXT_SPAWN.to_bits() {
            self.camps
                .entry(key)
                .or_insert_with(|| CampTrack {
                    position,
                    live: StepHistory::default(),
                })
                .live
                .record(tick, false);
        } else if let Some(camp) = self.camps.get_mut(&key) {
            camp.live.record(tick, true);
        }
    }

    fn record_rift(&mut self, tick: GameTick, rift: Option<MapRift>, winner: Option<MatchTeam>) {
        let was_contestable = self
            .rift
            .latest()
            .copied()
            .flatten()
            .is_some_and(|prev| prev.phase == RiftPhase::Contestable);
        if rift.is_some_and(|rift| rift.phase == RiftPhase::Contestable) && !was_contestable {
            self.events.push(WorldEvent {
                tick,
                kind: WorldEventKind::RiftOpened,
                entity: None,
            });
        }
        if was_contestable && let Some(team) = winner {
            self.events.push(WorldEvent {
                tick,
                kind: WorldEventKind::RiftWon(team),
                entity: None,
            });
        }
        self.rift.record(tick, rift);
    }

    fn record_pickup(&mut self, tick: GameTick, index: EntityIndex, pickup: Option<BridgePickup>) {
        if let Some(kind) = pickup.and_then(|pickup| pickup.active) {
            self.active_pickups.insert(index, kind);
        } else if let Some(kind) = self.active_pickups.remove(&index) {
            self.events.push(WorldEvent {
                tick,
                kind: WorldEventKind::BridgeBuffEnded(kind),
                entity: None,
            });
        }
        for site in &mut self.bridge_buffs {
            let previous = site.buff.latest().copied().flatten();
            let current =
                if let Some(pickup) = pickup.filter(|pickup| pickup.position == site.position) {
                    pickup.active.map(|kind| MapBridgeBuff {
                        entity: pickup.entity,
                        kind,
                        position: pickup.position,
                    })
                } else if previous.is_some_and(|buff| buff.entity.entity_index == index) {
                    None
                } else {
                    continue;
                };
            if let Some(buff) = current.filter(|_| current != previous) {
                self.events.push(WorldEvent {
                    tick,
                    kind: WorldEventKind::BridgeBuffAppeared(buff.kind),
                    entity: Some(buff.entity),
                });
            }
            site.buff.record(tick, current);
        }
    }

    pub(crate) fn record_structure_loss(
        &mut self,
        tick: GameTick,
        entity: EntityView<'_>,
        position: Option<WorldPosition>,
    ) {
        self.structure_losses
            .extend(self.structures.observe(tick, entity, position));
    }

    pub(crate) fn finish(mut self, bounds: MatchBounds) -> WorldObjectives {
        self.events
            .sort_unstable_by_key(|event| (event.tick, event.kind));
        self.events.dedup();
        WorldObjectives {
            bounds,
            lane_shops: self.lane_shops,
            camps: self.camps,
            bridge_buffs: self.bridge_buffs,
            rift: self.rift,
            rejuvenators: self.rejuvenators.finish(),
            events: self.events,
            structure_losses: self.structure_losses,
        }
    }
}

#[derive(Debug)]
struct CampTrack {
    position: WorldPosition,
    live: StepHistory<bool>,
}

#[derive(Debug)]
struct BridgeTrack {
    position: WorldPosition,
    buff: StepHistory<Option<MapBridgeBuff>>,
}

#[derive(Clone, Copy)]
struct WorldClasses {
    rules: ClassId,
    pickup: ClassId,
    rejuv: ClassId,
    boss: ClassId,
    lane_shop: ClassId,
}

impl WorldClasses {
    fn new(schema: &soular_demo::entities::Schema) -> Result<Self, AnalysisError> {
        let class_id = |name| {
            schema
                .class_by_name(name)
                .map(|class| class.class_id)
                .ok_or(AnalysisError::MissingClass { name })
        };
        let [rules, pickup, rejuv, boss, lane_shop] = WorldCollector::CLASSES.map(class_id);
        Ok(Self {
            rules: rules?,
            pickup: pickup?,
            rejuv: rejuv?,
            boss: boss?,
            lane_shop: lane_shop?,
        })
    }
}

struct WorldProjection {
    lane_shop: fn(EntityView<'_>, &ServerSettings) -> Option<MapLaneShop>,
    rules: fn(EntityView<'_>, &mut WorldCollector, GameTick),
    pickup: fn(EntityView<'_>, &ServerSettings) -> Option<BridgePickup>,
    rejuvenator: fn(EntityView<'_>, &ServerSettings) -> Option<WorldPosition>,
}

impl WorldProjection {
    fn new(game_version: GameVersion) -> Result<Self, AnalysisError> {
        let view_set = ViewSet::from_game_version(game_version)
            .ok_or(AnalysisError::MissingViewSet { game_version })?;
        Ok(with_view_set!(view_set, views => Self {
            lane_shop: |entity, settings| {
                let shop = views::CTriggerItemShop::from_entity(entity)?;
                let owner = MatchTeam::from_team(Team(u32::from(shop.m_iTeamNum())))?;
                let lane = lane_from_index(shop.m_iLane())?;
                (!shop.m_bDisabled()).then(|| MapLaneShop { owner, lane, position: position!(shop, settings) })
            },
            rules: |entity, collector, tick| {
                let Some(rules) = views::CCitadelGameRulesProxy::from_entity(entity).and_then(|entity| entity.m_pGameRules()) else { return; };
                let scoring_team = rules.m_nKothScoringTeam();
                collector.record_rift(tick, (scoring_team == UNSCORED_RIFT_TEAM).then(|| MapRift {
                    phase: if rules.m_timeKothGiveUp().0.to_bits() == EMERGING_RIFT_GIVE_UP.to_bits() { RiftPhase::Emerging } else { RiftPhase::Contestable },
                    position: vector_position(rules.m_vKothCashInCurrentLocation()),
                }), Team::from_signed(scoring_team).and_then(MatchTeam::from_team));
                for ((origin, deadline), is_mid_boss) in rules.m_vecNeutralCampTimerOrigins().iter()
                    .zip(rules.m_vecNeutralCampNextSpawnTimes().iter())
                    .zip(rules.m_vecNeutralCampTimerIsMidBoss().iter())
                {
                    if !is_mid_boss {
                        collector.record_camp(tick, vector_position(origin), deadline);
                    }
                }
            },
            pickup: |entity, settings| {
                let pickup = views::CCitadel_Pickup_Modifier::from_entity(entity)?;
                let active = pickup.m_bActive()
                    .then(|| BridgeBuffKind::from_subclass(pickup.m_nSubclassID()))
                    .flatten();
                Some(BridgePickup {
                    entity: EntityInstance { entity_index: entity.entity_index(), serial_number: entity.serial_number() },
                    position: position!(pickup, settings),
                    active,
                })
            },
            rejuvenator: |entity, settings| {
                let pickup = views::CCitadelItemPickupRejuv::from_entity(entity)?;
                Some(position!(pickup, settings))
            },
        }))
    }
}

#[derive(Clone, Copy)]
struct BridgePickup {
    entity: EntityInstance,
    position: WorldPosition,
    active: Option<BridgeBuffKind>,
}

pub(crate) fn lane_from_index(index: impl TryInto<i16>) -> Option<Lane> {
    let index = index.try_into().ok()?;
    u32::try_from(index)
        .is_ok_and(|index| index != INVALID_LANE)
        .then_some(Lane(index))
}

fn vector_position(vector: VectorWS) -> WorldPosition {
    WorldPosition {
        x_units: vector.x,
        y_units: vector.y,
        z_units: vector.z,
    }
}
