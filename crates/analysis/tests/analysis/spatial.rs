use std::collections::BTreeMap;
use std::num::NonZeroU32;
use std::sync::OnceLock;

use soular_analysis::{
    EntityInstance, GameTick, Health, HeroId, Lane, LobbyPlayerSlot, MapBounds, MapFrame,
    MapObjective, MapPlayer, MapTrooper, MatchId, MatchTeam, Metric, ObjectiveKind, Player,
    PlayerMetric, ReplayAnalysis, ReplayMap, ReplayPlan, SpatialDetail, Team, WorldPosition,
    ZiplineNode,
};
use soular_corpus::{Corpus, CorpusDemo, DemoSelection, try_in_parallel};
use soular_demo::Demo;
use soular_demo::entities::{
    ClassFilter, Entities, EntityOptions, EntityView, FieldKey, FieldValue, Schema, ServerSettings,
};
use soular_demo::ids::{ClassId, EntityHandle, Tick};
use soular_demo::protos::{CCitadelUserMessageGameOver, decode};
use soular_match_summary::MatchSummary;
use soular_test_support::TestResult;
use soular_test_support::death_position::{
    DeathPositionCheck, LOOKBACK_TICKS, MAX_PREDICTED_DEATHS, PositionSample,
};
use soular_test_support::valve_names::{PLAYER_CONTROLLER_CLASS_NAME, PLAYER_PAWN_CLASS_NAME};

const RULES: &str = "CCitadelGameRulesProxy";
const TROOPER: &str = "CNPC_Trooper";
const ZIPLINE: &str = "CCitadelZipLineNode";
const OBJECTIVES: [(&str, ObjectiveKind); 7] = [
    ("CNPC_TrooperBoss", ObjectiveKind::Guardian),
    ("CNPC_Boss_Tier2", ObjectiveKind::Walker),
    ("CNPC_BarrackBoss", ObjectiveKind::BaseGuardian),
    ("CNPC_BaseDefenseSentry", ObjectiveKind::BaseSentry),
    (
        "CCitadel_Destroyable_Building",
        ObjectiveKind::DestroyableBuilding,
    ),
    ("CNPC_Boss_Tier3", ObjectiveKind::Patron),
    ("CNPC_MidBoss", ObjectiveKind::MidBoss),
];
type DeathTicks = BTreeMap<LobbyPlayerSlot, Vec<GameTick>>;

struct MapReport {
    name: String,
    deaths: Vec<DeathCheck>,
    hero_mismatches: Vec<String>,
}

struct DeathCheck {
    slot: LobbyPlayerSlot,
    tick: GameTick,
    position: DeathPositionCheck,
}

struct BodyFields {
    class: ClassId,
    cells: [FieldKey; 3],
    offsets: [FieldKey; 3],
    team: FieldKey,
}

impl BodyFields {
    fn bind(schema: &Schema, name: &str) -> TestResult<Self> {
        const ORIGIN: &str = "CBodyComponent.m_skeletonInstance.m_vecOrigin";
        let field = |axis: &str| schema.field_key(name, &format!("{ORIGIN}.{axis}"));
        Ok(Self {
            class: schema
                .class_by_name(name)
                .ok_or("missing map class")?
                .class_id,
            cells: [field("m_cellX")?, field("m_cellY")?, field("m_cellZ")?],
            offsets: [field("m_vecX")?, field("m_vecY")?, field("m_vecZ")?],
            team: schema.field_key(name, "m_iTeamNum")?,
        })
    }

    fn position(&self, entity: EntityView<'_>, settings: &ServerSettings) -> Option<WorldPosition> {
        let axis = |index: usize| {
            Some(settings.world_coordinate(
                u16::try_from(entity.value(&self.cells[index])?.as_unsigned()?).ok()?,
                entity.value(&self.offsets[index])?.as_float()?,
            ))
        };
        Some(WorldPosition {
            x_units: axis(0)?,
            y_units: axis(1)?,
            z_units: axis(2)?,
        })
    }
}

struct UnitFields {
    body: BodyFields,
    life: Option<FieldKey>,
    hp: FieldKey,
    maximum: FieldKey,
}

impl UnitFields {
    fn bind(schema: &Schema, name: &str) -> TestResult<Self> {
        Ok(Self {
            body: BodyFields::bind(schema, name)?,
            life: schema.field_key(name, "m_lifeState").ok(),
            hp: schema.field_key(name, "m_iHealth")?,
            maximum: schema.field_key(name, "m_iMaxHealth")?,
        })
    }

    fn current_health(&self, entity: EntityView<'_>) -> Option<u32> {
        if !entity.is_visible()
            || self
                .life
                .as_ref()
                .and_then(|key| number(entity, key))
                .unwrap_or(0)
                != 0
        {
            return None;
        }
        NonZeroU32::new(number(entity, &self.hp)?).map(NonZeroU32::get)
    }
}

struct PlayerFields {
    pawn: UnitFields,
    interpolation_frame: FieldKey,
    controller: FieldKey,
    default_controller: FieldKey,
    hero: FieldKey,
    pawn_handle: FieldKey,
    slot: FieldKey,
    controller_team: FieldKey,
    controller_maximum: FieldKey,
}

impl PlayerFields {
    fn bind(schema: &Schema) -> TestResult<Self> {
        Ok(Self {
            pawn: UnitFields::bind(schema, PLAYER_PAWN_CLASS_NAME)?,
            interpolation_frame: schema
                .field_key(PLAYER_PAWN_CLASS_NAME, "m_ubInterpolationFrame")?,
            controller: schema.field_key(PLAYER_PAWN_CLASS_NAME, "m_hController")?,
            default_controller: schema.field_key(PLAYER_PAWN_CLASS_NAME, "m_hDefaultController")?,
            hero: schema.field_key(
                PLAYER_PAWN_CLASS_NAME,
                "m_CCitadelHeroComponent.m_spawnedHero.m_nHeroID",
            )?,
            pawn_handle: schema.field_key(PLAYER_CONTROLLER_CLASS_NAME, "m_hHeroPawn")?,
            slot: schema.field_key(PLAYER_CONTROLLER_CLASS_NAME, "m_unLobbyPlayerSlot")?,
            controller_team: schema.field_key(PLAYER_CONTROLLER_CLASS_NAME, "m_iTeamNum")?,
            controller_maximum: schema.field_key(
                PLAYER_CONTROLLER_CLASS_NAME,
                "m_PlayerDataGlobal.m_iHealthMax",
            )?,
        })
    }

    fn read(
        &self,
        entities: &Entities,
        entity: EntityView<'_>,
        controller_key: &FieldKey,
    ) -> Option<MapPlayer> {
        let current = self.pawn.current_health(entity);
        if current.is_none() && number(entity, self.pawn.life.as_ref()?)? == 0 {
            return None;
        }
        let controller =
            entities.entity_by_handle(EntityHandle(number(entity, controller_key)?))?;
        let reciprocal = EntityHandle(number(controller, &self.pawn_handle)?);
        if !controller.is_visible()
            || !reciprocal.refers_to(entity.entity_index(), entity.serial_number())
        {
            return None;
        }
        let slot = number(controller, &self.slot)?;
        let team = MatchTeam::from_team(Team(number(controller, &self.controller_team)?))?;
        let slot = LobbyPlayerSlot(slot);
        if !(1..=12).contains(&slot.0) {
            return None;
        }
        Some(MapPlayer {
            entity: instance(entity),
            interpolation_frame: u8::try_from(number(entity, &self.interpolation_frame)?).ok()?,
            player: Player {
                lobby_player_slot: slot,
                team,
            },
            hero: HeroId(number(entity, &self.hero)?),
            position: self
                .pawn
                .body
                .position(entity, entities.schema().settings())?,
            health: current.map_or(
                Health {
                    current: 0,
                    maximum: None,
                },
                |current| Health {
                    current,
                    maximum: number(controller, &self.controller_maximum).and_then(NonZeroU32::new),
                },
            ),
            is_alive: current.is_some(),
        })
    }
}

struct ZiplineFields {
    body: BodyFields,
    lane: FieldKey,
    distance: FieldKey,
    connections: FieldKey,
    first_link: FieldKey,
    second_link: FieldKey,
}

impl ZiplineFields {
    fn bind(schema: &Schema) -> TestResult<Self> {
        let key = |name| schema.field_key(ZIPLINE, name);
        Ok(Self {
            body: BodyFields::bind(schema, ZIPLINE)?,
            lane: key("m_iPrimaryLane")?,
            distance: key("m_flCumulativeDistance")?,
            connections: key("m_vecConnections")?,
            first_link: key("m_vecConnections.0")?,
            second_link: key("m_vecConnections.1")?,
        })
    }

    fn read(&self, entity: EntityView<'_>, settings: &ServerSettings) -> TestResult<ZiplineNode> {
        let link_count = number(entity, &self.connections).ok_or("missing zipline links")?;
        assert!(link_count <= 2, "Midtown zipline topology changed");
        let connections = [&self.first_link, &self.second_link]
            .into_iter()
            .take(usize::try_from(link_count)?)
            .map(|key| {
                number(entity, key)
                    .map(EntityHandle)
                    .ok_or("missing zipline link")
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(ZiplineNode {
            entity: instance(entity),
            team: Team(number(entity, &self.body.team).ok_or("missing zipline team")?),
            position: self
                .body
                .position(entity, settings)
                .ok_or("missing zipline position")?,
            lane: Lane(i16::try_from(
                entity
                    .value(&self.lane)
                    .and_then(|value| value.as_signed())
                    .ok_or("missing lane")?,
            )?),
            distance_units: entity
                .value(&self.distance)
                .and_then(|value| value.as_float())
                .ok_or("missing lane distance")?,
            connections: connections.into(),
        })
    }
}

struct Witness {
    players: PlayerFields,
    troopers: UnitFields,
    ziplines: ZiplineFields,
    objectives: Vec<(ObjectiveKind, UnitFields)>,
    bounds_keys: [FieldKey; 2],
    rules: ClassId,
}

impl Witness {
    fn bind(schema: &Schema) -> TestResult<Self> {
        Ok(Self {
            players: PlayerFields::bind(schema)?,
            troopers: UnitFields::bind(schema, TROOPER)?,
            ziplines: ZiplineFields::bind(schema)?,
            objectives: OBJECTIVES
                .into_iter()
                .map(|(name, kind)| Ok((kind, UnitFields::bind(schema, name)?)))
                .collect::<TestResult<_>>()?,
            bounds_keys: [
                schema.field_key(RULES, "m_pGameRules.m_vMinimapMins")?,
                schema.field_key(RULES, "m_pGameRules.m_vMinimapMaxs")?,
            ],
            rules: schema
                .class_by_name(RULES)
                .ok_or("missing game rules")?
                .class_id,
        })
    }

    fn bounds(&self, entities: &Entities) -> Option<MapBounds> {
        let entity = entities.entities_by_class(self.rules).next()?;
        let pair = |key| {
            let FieldValue::Floats(value) = entity.value(key)? else {
                return None;
            };
            let [x, y, _] = value.as_slice() else {
                return None;
            };
            Some([*x, *y])
        };
        MapBounds::new(pair(&self.bounds_keys[0])?, pair(&self.bounds_keys[1])?)
    }

    fn frame(
        &self,
        tick: GameTick,
        entities: &Entities,
        deaths: &DeathTicks,
    ) -> TestResult<MapFrame> {
        let settings = entities.schema().settings();
        let by_kind = |class| {
            entities
                .entities_by_class(class)
                .filter(EntityView::is_visible)
        };
        let players = by_kind(self.players.pawn.body.class)
            .filter_map(|entity| {
                self.players
                    .read(entities, entity, &self.players.controller)
            })
            .filter(|player| {
                player.is_alive
                    || deaths
                        .get(&player.player.lobby_player_slot)
                        .is_some_and(|ticks| ticks.contains(&tick))
            })
            .collect();
        let troopers = by_kind(self.troopers.body.class)
            .filter_map(|entity| {
                self.troopers.current_health(entity)?;
                let team = MatchTeam::from_team(Team(number(entity, &self.troopers.body.team)?))?;
                Some(MapTrooper {
                    entity: instance(entity),
                    team,
                    position: self.troopers.body.position(entity, settings)?,
                })
            })
            .collect();
        let ziplines = by_kind(self.ziplines.body.class)
            .map(|entity| self.ziplines.read(entity, settings))
            .collect::<TestResult<_>>()?;
        let objectives = self
            .objectives
            .iter()
            .flat_map(|(kind, fields)| {
                by_kind(fields.body.class).filter_map(move |entity| {
                    Some(MapObjective {
                        entity: instance(entity),
                        kind: *kind,
                        team: Team(number(entity, &fields.body.team)?),
                        position: fields.body.position(entity, settings)?,
                        health: Health {
                            current: fields.current_health(entity)?,
                            maximum: number(entity, &fields.maximum).and_then(NonZeroU32::new),
                        },
                    })
                })
            })
            .collect();
        Ok(MapFrame {
            tick,
            players,
            objectives,
            troopers,
            ziplines,
        })
    }
}

fn number(entity: EntityView<'_>, key: &FieldKey) -> Option<u32> {
    u32::try_from(entity.value(key)?.as_unsigned()?).ok()
}

fn instance(entity: EntityView<'_>) -> EntityInstance {
    EntityInstance {
        entity_index: entity.entity_index(),
        serial_number: entity.serial_number(),
    }
}

fn options() -> EntityOptions {
    EntityOptions {
        classes: ClassFilter::only(
            [
                RULES,
                PLAYER_PAWN_CLASS_NAME,
                PLAYER_CONTROLLER_CLASS_NAME,
                TROOPER,
                ZIPLINE,
            ]
            .into_iter()
            .chain(OBJECTIVES.map(|(name, _)| name)),
        ),
        ..EntityOptions::default()
    }
}

fn compare(actual: &MapFrame, mut expected: MapFrame, name: &str) {
    let tick = actual.tick;
    assert_eq!(tick, expected.tick, "{name}");
    expected
        .players
        .sort_by_key(|player| player.entity.entity_index);
    expected
        .objectives
        .sort_by_key(|objective| objective.entity.entity_index);
    expected
        .troopers
        .sort_by_key(|trooper| trooper.entity.entity_index);
    expected
        .ziplines
        .sort_by_key(|node| node.entity.entity_index);
    assert_eq!(
        actual.players, expected.players,
        "{name}: players at {tick}"
    );
    assert_eq!(
        actual.objectives, expected.objectives,
        "{name}: objectives at {tick}"
    );
    assert_eq!(
        actual.troopers, expected.troopers,
        "{name}: troopers at {tick}"
    );
    assert_eq!(
        actual.ziplines.len(),
        expected.ziplines.len(),
        "{name}: ziplines at {tick}"
    );
    for (actual, expected) in actual.ziplines.iter().zip(&expected.ziplines) {
        assert_eq!(actual, expected, "{name}: zipline at {tick}");
    }
}

fn death_ticks(replay: &ReplayAnalysis) -> TestResult<DeathTicks> {
    let mut ticks = DeathTicks::new();
    for row in replay
        .player_series(PlayerMetric::Deaths)
        .ok_or("no player series")?
    {
        ticks
            .entry(row.subject.lobby_player_slot)
            .or_default()
            .push(row.tick);
    }
    Ok(ticks)
}

fn death_checks(
    map: &ReplayMap,
    death_ticks: &DeathTicks,
    summary: &MatchSummary,
    name: &str,
) -> TestResult<Vec<DeathCheck>> {
    let mut slots = BTreeMap::new();
    let mut changes = BTreeMap::<LobbyPlayerSlot, Vec<(GameTick, Option<&MapPlayer>)>>::new();
    for (tick, index, player) in map.player_changes() {
        if let Some(player) = player {
            slots.insert(index, player.player.lobby_player_slot);
        }
        if let Some(slot) = slots.get(&index) {
            changes.entry(*slot).or_default().push((tick, player));
        }
    }
    let mut checks = Vec::new();
    for player in &summary.players {
        let slot = player.player_slot;
        let ticks = death_ticks.get(&slot).map_or(&[][..], Vec::as_slice);
        assert_eq!(
            ticks.len(),
            player.death_details.len(),
            "{name}: slot {slot}: deaths"
        );
        let changes = changes.get(&slot).map_or(&[][..], Vec::as_slice);
        for (&tick, death) in ticks.iter().zip(&player.death_details) {
            let start = GameTick(tick.0.saturating_sub(LOOKBACK_TICKS));
            let reached = changes.partition_point(|(change, _)| *change <= tick);
            let first = changes
                .partition_point(|(change, _)| *change <= start)
                .saturating_sub(1);
            let Some((change, Some(victim))) = changes[..reached].last() else {
                return Err(
                    format!("{name}: slot {slot} missing on the map at death tick {tick}").into(),
                );
            };
            assert_eq!(*change, tick, "{name}: slot {slot} death marker");
            let samples: Vec<_> = changes[first..reached]
                .iter()
                .filter_map(|(at, player)| {
                    let player = (*player).filter(|p| p.entity == victim.entity)?;
                    let pos = player.position;
                    Some(PositionSample {
                        tick: at.0.max(start.0),
                        position: [pos.x_units, pos.y_units, pos.z_units],
                        is_alive: player.is_alive,
                        interpolation_frame: player.interpolation_frame,
                    })
                })
                .collect();
            let valve = death.death_pos;
            checks.push(DeathCheck {
                slot,
                tick,
                position: DeathPositionCheck::compare(
                    tick.0,
                    [valve.x, valve.y, valve.z],
                    &samples,
                )?,
            });
        }
    }
    Ok(checks)
}

fn compare_demo(recording: &CorpusDemo) -> TestResult<MapReport> {
    let name = recording.file_name();
    let replay = ReplayPlan::new([Metric::from(PlayerMetric::Deaths), Metric::Roster])
        .with_spatial(SpatialDetail::WithTroopers)
        .open(&recording.path)?;
    let map = replay.spatial().ok_or("missing spatial index")?;
    let memory = map.index_memory();
    assert!(
        memory.players > 0 && memory.objectives > 0 && memory.troopers > 0 && memory.ziplines > 0,
        "{name}: resident histories"
    );
    let bounds = replay.bounds();
    let mut raw = Demo::open(&recording.path)?.into_entity_reader(options());
    raw.seek(bounds.first_tick)?;
    let initial = raw.entities().ok_or("entities missing at match start")?;
    let witness = Witness::bind(initial.schema())?;
    assert_eq!(
        map.bounds(),
        witness.bounds(initial),
        "{name}: minimap bounds"
    );
    let elapsed = bounds.victory_tick.0 - bounds.first_tick.0;
    let ticks = [
        bounds.first_tick,
        GameTick(bounds.first_tick.0 + elapsed / 4),
        GameTick(bounds.first_tick.0 + elapsed / 2),
        GameTick(bounds.first_tick.0 + elapsed * 3 / 4),
        GameTick(bounds.victory_tick.0 - 1),
    ];
    let lineup: BTreeMap<_, _> = replay
        .roster()
        .ok_or("no roster")?
        .iter()
        .map(|row| (row.player.lobby_player_slot, row.hero_id))
        .collect();
    let death_ticks = death_ticks(&replay)?;
    let mut hero_mismatches = Vec::new();
    for tick in ticks.into_iter().rev() {
        raw.seek(tick)?;
        let frame = map.frame_at(tick).ok_or("missing map frame")?;
        for player in &frame.players {
            let slot = player.player.lobby_player_slot;
            if lineup.get(&slot) != Some(&Some(player.hero)) {
                hero_mismatches.push(format!(
                    "{name}: slot {slot:?} at {tick}: map {:?}, lineup {:?}",
                    player.hero,
                    lineup.get(&slot)
                ));
            }
        }
        let entities = raw.entities().ok_or("missing entities after seek")?;
        let fields = &witness.players;
        let observations: Vec<_> = entities
            .entities_by_class(fields.pawn.body.class)
            .filter(EntityView::is_visible)
            .filter_map(|entity| fields.read(entities, entity, &fields.default_controller))
            .collect();
        assert_eq!(
            map.observed_players_at(tick).as_ref(),
            Some(&observations),
            "{name}: observed pawns at {tick}"
        );
        let expected = witness.frame(tick, entities, &death_ticks)?;
        assert!(
            !expected.ziplines.is_empty(),
            "{name}: expected ziplines at {tick}"
        );
        compare(&frame, expected, &name);
    }
    assert!(
        map.frame_at(GameTick(bounds.victory_tick.0 + 1)).is_none(),
        "{name}: after victory"
    );
    let summary = MatchSummary::read(&recording.path)?;
    Ok(MapReport {
        deaths: death_checks(map, &death_ticks, &summary, &name)?,
        hero_mismatches,
        name,
    })
}

fn reports() -> Result<&'static [MapReport], String> {
    static REPORTS: OnceLock<Result<Vec<MapReport>, String>> = OnceLock::new();
    REPORTS
        .get_or_init(|| {
            let scan = || -> TestResult<Vec<MapReport>> {
                let recordings = Corpus::open_workspace()?.present_demos(DemoSelection::Tracked)?;
                try_in_parallel(&recordings, compare_demo)
            };
            scan().map_err(|error| error.to_string())
        })
        .as_deref()
        .map_err(Clone::clone)
}

#[test]
fn indexed_map_matches_direct_entity_seeks_in_each_recorded_version() -> TestResult {
    reports()?;
    Ok(())
}

#[test]
fn each_death_position_matches_the_summary_death_position() -> TestResult {
    let mut predictions = Vec::new();
    for report in reports()? {
        for death in &report.deaths {
            let case = format!(
                "{}: slot {}, death at {}",
                report.name, death.slot, death.tick
            );
            assert!(death.position.matches(), "{case}: {:?}", death.position);
            if death.position.prediction_error_units.is_some() {
                predictions.push(case);
            }
        }
    }
    assert!(
        predictions.len() <= MAX_PREDICTED_DEATHS,
        "{predictions:#?}"
    );
    Ok(())
}

#[test]
fn the_map_and_the_lineup_name_the_same_hero() -> TestResult {
    let mismatches: Vec<_> = reports()?
        .iter()
        .flat_map(|report| &report.hero_mismatches)
        .collect();
    assert!(mismatches.is_empty(), "{mismatches:#?}");
    Ok(())
}

#[test]
fn dead_pawn_observations_follow_network_origin_without_moving_the_map_marker() -> TestResult {
    let Some(demo) = Corpus::open_workspace()?.selected_demo(MatchId(135_713_754))? else {
        return Ok(());
    };
    let replay = ReplayPlan::new([] as [Metric; 0])
        .with_spatial(SpatialDetail::Core)
        .open(&demo.path)?;
    let map = replay.spatial().ok_or("missing spatial index")?;
    let mut raw = Demo::open(&demo.path)?.into_entity_reader(options());
    raw.seek(GameTick(9_963))?;
    let fields = PlayerFields::bind(raw.schema().ok_or("missing schema")?)?;
    let slot = LobbyPlayerSlot(3);
    let death = WorldPosition {
        x_units: 7_631.843_8,
        y_units: -1_302.406_3,
        z_units: 294.062_5,
    };
    let base = WorldPosition {
        x_units: -1_216.,
        y_units: -10_048.,
        z_units: 1_216.031_3,
    };
    let respawn = WorldPosition {
        z_units: 1_215.843_8,
        ..base
    };
    for (tick, expected) in [
        (9_963, death),
        (9_964, death),
        (10_218, death),
        (10_219, base),
        (10_478, base),
        (10_479, respawn),
    ] {
        let tick = GameTick(tick);
        while raw.next_header_up_to(Tick::Game(tick))?.is_some() {}
        let entities = raw.entities().ok_or("missing entities")?;
        let observed = map.observed_players_at(tick).ok_or("outside the match")?;
        let mut matching = observed
            .iter()
            .filter(|p| p.player.lobby_player_slot == slot);
        let player = matching.next().ok_or("missing observation")?;
        assert!(matching.next().is_none(), "duplicate at {tick}");
        assert_eq!(player.entity.entity_index.as_u32(), 82);
        let entity = entities
            .get(player.entity.entity_index)
            .ok_or("missing pawn")?;
        assert!(entity.is_visible());
        assert_eq!(player.entity, instance(entity));
        assert_eq!(
            fields.read(entities, entity, &fields.default_controller),
            Some(*player)
        );
        assert_eq!(player.position, expected);
        assert_eq!(player.is_alive, expected == respawn);
        let current = if expected == base {
            EntityHandle::INVALID.0
        } else {
            number(entity, &fields.default_controller).ok_or("missing controller")?
        };
        assert_eq!(number(entity, &fields.controller), Some(current));
        let displayed = map
            .players_at(tick)
            .ok_or("missing map")?
            .into_iter()
            .find(|p| p.player.lobby_player_slot == slot);
        assert_eq!(
            displayed,
            matches!(tick.0, 9_963 | 10_479).then_some(*player)
        );
    }
    assert!(!map.player_travel().any(|step| {
        step.player.lobby_player_slot == slot && (9_964..=10_479).contains(&step.tick.0)
    }));
    assert!(
        map.observed_players_at(GameTick(replay.bounds().victory_tick.0 + 1))
            .is_none()
    );
    Ok(())
}

#[test]
fn recorded_hero_teleport_changes_the_interpolation_frame() -> TestResult {
    let recordings = Corpus::open_workspace()?.present_demos(DemoSelection::All)?;
    let Some(recording) = recordings
        .iter()
        .find(|demo| demo.manifest_entry.match_id.0 == 139_906_674)
    else {
        return Ok(());
    };
    let replay = ReplayPlan::new([] as [Metric; 0])
        .with_spatial(SpatialDetail::Core)
        .open(&recording.path)?;
    let map = replay.spatial().ok_or("missing map")?;
    assert_eq!(map.index_memory().troopers, 0);
    let player_at = |tick| {
        map.players_at(GameTick(tick))
            .unwrap_or_default()
            .into_iter()
            .find(|player| player.entity.entity_index.as_u32() == 78)
            .ok_or("missing recorded player")
    };
    let before = player_at(2283)?;
    let after = player_at(2284)?;
    assert_eq!(before.entity, after.entity);
    assert_eq!(
        (before.interpolation_frame, after.interpolation_frame),
        (1, 2)
    );
    assert_ne!(before.position, after.position);
    let mut travel = map
        .player_travel()
        .filter(|step| step.player == after.player)
        .peekable();
    let mut prior = None;
    while let Some(step) = travel.next_if(|step| step.tick.0 <= 2283) {
        prior = Some(step);
    }
    let prior = prior.ok_or("no movement before teleport")?;
    let resumed = travel.next().ok_or("no movement after teleport")?;
    assert!(resumed.tick.0 > 2284);
    let next = player_at(resumed.tick.0)?;
    assert_eq!(next.interpolation_frame, after.interpolation_frame);
    let leg = next.position.distance_squared(after.position).sqrt();
    assert_eq!(resumed.distance_units, prior.distance_units + leg);
    assert!(map.player_changes().any(|(tick, index, player)| {
        tick == GameTick(2284) && index == after.entity.entity_index && player == Some(&after)
    }));
    Ok(())
}

#[test]
fn adjacent_ticks_and_the_victory_boundary_match_forward_decoding() -> TestResult {
    let recordings = Corpus::open_workspace()?.present_demos(DemoSelection::Tracked)?;
    let Some(recording) = recordings
        .iter()
        .max_by_key(|demo| demo.manifest_entry.size_bytes)
    else {
        return Ok(());
    };
    let name = recording.file_name();
    let replay = ReplayPlan::new([Metric::from(PlayerMetric::Deaths)])
        .with_spatial(SpatialDetail::WithTroopers)
        .open(&recording.path)?;
    let map = replay.spatial().ok_or("missing spatial index")?;
    let deaths = death_ticks(&replay)?;
    let bounds = replay.bounds();
    let start = GameTick(bounds.first_tick.0 + super::ticks_in(&replay, 480)?);
    let demo = Demo::open(&recording.path)?;
    let victory_ids = demo
        .info()
        .proto_set
        .message_ids_by_type_name("CCitadelUserMessage_GameOver")
        .collect::<Vec<_>>();
    let mut raw = demo.into_entity_reader(options());
    while raw.next_header_up_to(Tick::Game(start))?.is_some() {}
    let witness = Witness::bind(raw.entities().ok_or("missing entities")?.schema())?;
    for tick in (start.0..=start.0 + 1024).map(GameTick) {
        while raw.next_header_up_to(Tick::Game(tick))?.is_some() {}
        let expected = witness.frame(
            tick,
            raw.entities().ok_or("missing sampled entities")?,
            &deaths,
        )?;
        compare(
            &map.frame_at(tick).ok_or("missing indexed frame")?,
            expected,
            &name,
        );
    }
    while let Some(header) = raw.next_header()? {
        if victory_ids.contains(&header.message_id)
            && !decode::<CCitadelUserMessageGameOver>(raw.read_body()?)?
                .just_a_test
                .unwrap_or_default()
        {
            assert_eq!(
                header.tick.game_tick(),
                Some(bounds.victory_tick),
                "{name}: victory"
            );
            while raw
                .next_header_up_to(Tick::Game(bounds.victory_tick))?
                .is_some()
            {}
            let expected = witness.frame(
                bounds.victory_tick,
                raw.entities().ok_or("missing victory entities")?,
                &deaths,
            )?;
            compare(
                &map.frame_at(bounds.victory_tick)
                    .ok_or("missing final map frame")?,
                expected,
                &name,
            );
            return Ok(());
        }
    }
    Err("no first non-test victory".into())
}
