use std::collections::{BTreeMap, HashMap};
use std::io::Read;
use std::sync::Arc;

use soular_demo::entities::{Entities, EntityChangeKind, EntityReader, EntityView, Schema};
use soular_demo::ids::{ClassId, EntityHandle};

use crate::clock::MatchClockCollector;
use crate::cooldowns::CooldownCollector;
use crate::economy::NetWorthCollector;
use crate::identity::IdentityCollector;
use crate::inventory::{InventoryCollector, TEAM_CLASS};
use crate::replay::ReplayFeature;
use crate::spatial::SpatialCollector;
use crate::step_history::StepHistory;
use crate::transcript::TranscriptCollector;
use crate::world::WorldCollector;
use crate::{
    AnalysisError, EntityInstance, GameTick, GameVersion, HeroStates, LobbyPlayerSlot, MatchBounds,
    MatchId, Metric, ObjectiveMetric, Observation, Player, PlayerCounters, PlayerMetric,
    ReplayAnalysis, ReplayParts, ReplayPlan, RosterPlayer, ScanStatistics,
};

use super::egg_souls::EggSouls;
use super::projection::{ControllerReading, Credit, GameRules, Projection};
use super::{BOSS_CLASS, CONTROLLER_CLASS, PAWN_CLASS, RULES_CLASS};

const LIVE_STATE: u32 = soular_types::type_set_constant!(EGameState::EGameState_GameInProgress);
const NORMAL_MODE: u32 =
    soular_types::type_set_constant!(ECitadelGameMode::k_ECitadelGameMode_Normal);
const COUNTER_PUBLICATION_TICKS: u32 = 16;

pub(super) struct Collector {
    pub(super) players: BTreeMap<PlayerMetric, Vec<Observation<Player>>>,
    objectives: BTreeMap<ObjectiveMetric, Vec<Observation<EntityInstance>>>,
    has_credit: bool,
    credit: HashMap<LobbyPlayerSlot, Credit>,
    net_worth: Option<NetWorthCollector>,
    stale_balances: BTreeMap<LobbyPlayerSlot, StaleBalance>,
    roster: Option<BTreeMap<LobbyPlayerSlot, RosterPlayer>>,
    identities: Option<IdentityCollector>,
    pub(super) first_tick: Option<GameTick>,
    pub(super) match_id: Option<MatchId>,
    match_clock: Option<MatchClockCollector>,
    hero_states: Option<HeroStates>,
    inventory: Option<InventoryCollector>,
    cooldowns: Option<CooldownCollector>,
    player_counters: Option<PlayerCounters>,
    pub(super) transcript: Option<TranscriptCollector>,
}

impl Collector {
    pub(super) fn new(plan: &ReplayPlan) -> Self {
        let metrics = &plan.metrics;
        let mut players = BTreeMap::new();
        let mut objectives = BTreeMap::new();
        for &metric in metrics {
            match metric {
                Metric::Player(metric) => {
                    players.insert(metric, Vec::new());
                }
                Metric::Objective(metric) => {
                    objectives.insert(metric, Vec::new());
                }
                Metric::TeamNetWorth | Metric::PlayerNetWorth | Metric::Roster => {}
            }
        }
        let team_changes = metrics
            .contains(&Metric::TeamNetWorth)
            .then(StepHistory::default);
        let player_changes = metrics.contains(&Metric::PlayerNetWorth).then(Vec::new);
        let net_worth = (team_changes.is_some() || player_changes.is_some())
            .then(|| NetWorthCollector::new(team_changes, player_changes));
        Self {
            has_credit: players.contains_key(&PlayerMetric::Kills)
                || players.contains_key(&PlayerMetric::Assists),
            players,
            objectives,
            credit: HashMap::new(),
            net_worth,
            stale_balances: BTreeMap::new(),
            roster: metrics.contains(&Metric::Roster).then(BTreeMap::new),
            identities: plan
                .features
                .contains(&ReplayFeature::PlayerIdentities)
                .then(IdentityCollector::default),
            first_tick: None,
            match_id: None,
            match_clock: plan
                .features
                .contains(&ReplayFeature::MatchClock)
                .then(MatchClockCollector::default),
            hero_states: plan
                .features
                .contains(&ReplayFeature::HeroStates)
                .then(HeroStates::default),
            inventory: None,
            cooldowns: None,
            player_counters: plan
                .features
                .contains(&ReplayFeature::PlayerCounters)
                .then(PlayerCounters::default),
            transcript: plan
                .features
                .contains(&ReplayFeature::Transcript)
                .then(TranscriptCollector::default),
        }
    }

    pub(super) fn bind(
        &mut self,
        schema: &Arc<Schema>,
        plan: &ReplayPlan,
        game_version: GameVersion,
    ) -> Result<ClassIds, AnalysisError> {
        let id = |name| {
            schema
                .class_by_name(name)
                .map(|class| class.class_id)
                .ok_or(AnalysisError::MissingClass { name })
        };
        let controller = (self.has_credit
            || self.net_worth.is_some()
            || self.player_counters.is_some()
            || self.roster.is_some()
            || self.hero_states.is_some())
        .then(|| id(CONTROLLER_CLASS))
        .transpose()?;
        let hero_pawn = self
            .hero_states
            .is_some()
            .then(|| id(PAWN_CLASS))
            .transpose()?;
        if plan.features.contains(&ReplayFeature::AbilityCooldowns) {
            self.cooldowns = Some(CooldownCollector::new(
                schema,
                controller.ok_or(AnalysisError::MissingClass {
                    name: CONTROLLER_CLASS,
                })?,
                hero_pawn.ok_or(AnalysisError::MissingClass { name: PAWN_CLASS })?,
                game_version,
            )?);
        }
        if plan.features.contains(&ReplayFeature::Inventories) {
            self.inventory = Some(InventoryCollector::new(schema, game_version)?);
        }
        Ok(ClassIds {
            schema: Arc::clone(schema),
            rules: id(RULES_CLASS)?,
            controller,
            hero_pawn,
            egg_souls: if self.net_worth.is_some() {
                EggSouls::bind(schema)?
            } else {
                None
            },
            boss: (!self.objectives.is_empty())
                .then(|| id(BOSS_CLASS))
                .transpose()?,
        })
    }

    pub(super) fn finish(
        self,
        reader: &EntityReader<impl Read>,
        bounds: MatchBounds,
        mut statistics: ScanStatistics,
        spatial: Option<SpatialCollector>,
        world: Option<WorldCollector>,
    ) -> Result<ReplayAnalysis, AnalysisError> {
        statistics.entity_class_count = reader.entities().map_or(0, Entities::selected_class_count);
        statistics.input_offset_bytes = reader.frame_reader().offset_bytes();
        let (team_net_worth, player_net_worth) = self
            .net_worth
            .map_or((None, None), NetWorthCollector::finish);
        let tick_interval_seconds = reader
            .tick_interval_seconds()
            .filter(|rate| rate.is_finite() && *rate > 0.0);
        let messages = reader.message_reader();
        let match_clock = self
            .match_clock
            .map(|clock| clock.finish(bounds, messages.server_start_tick(), tick_interval_seconds))
            .transpose()?;
        let world_objectives = world.map(|collector| collector.finish(bounds));
        let transcript = self
            .transcript
            .zip(world_objectives.as_ref())
            .map(|(collector, world)| collector.finish(world));
        Ok(ReplayAnalysis {
            parts: ReplayParts {
                game_version: messages.game_version(),
                match_id: self.match_id,
                start_time: None,
                bounds,
                tick_interval_seconds,
                player_series: self.players,
                objective_series: self.objectives,
                team_net_worth,
                player_net_worth,
                roster: self.roster.map(|players| players.into_values().collect()),
                player_identities: self.identities.map(|identities| identities.slots),
                scan_statistics: statistics,
                spatial: spatial.map(|collector| collector.finish(bounds)),
                match_clock,
                inventories: self.inventory.map(|collector| collector.history),
                hero_states: self.hero_states,
                player_counters: self.player_counters,
                world_objectives,
                transcript,
            },
        })
    }

    pub(super) fn classes(&self, plan: &ReplayPlan) -> Vec<&'static str> {
        let mut classes = vec![RULES_CLASS];
        if !self.players.is_empty()
            || self.net_worth.is_some()
            || self.roster.is_some()
            || self.hero_states.is_some()
            || self.player_counters.is_some()
            || self.transcript.is_some()
            || plan.features.contains(&ReplayFeature::Inventories)
        {
            classes.push(CONTROLLER_CLASS);
        }
        if self.players.contains_key(&PlayerMetric::Deaths)
            || self.tracks_melee()
            || self.players.contains_key(&PlayerMetric::GoldenStatueBuffs)
            || self.net_worth.is_some()
            || self.hero_states.is_some()
            || self.transcript.is_some()
        {
            classes.push(PAWN_CLASS);
        }
        if self.net_worth.is_some() {
            classes.push(EggSouls::CLASS);
        }
        if self.tracks_melee() {
            classes.push(super::MELEE_CLASS);
        }
        if plan.features.contains(&ReplayFeature::Inventories) {
            classes.push(TEAM_CLASS);
        }
        if let Some(detail) = plan.spatial {
            for class in SpatialCollector::classes(detail) {
                if !classes.contains(&class) {
                    classes.push(class);
                }
            }
        }
        if plan.bridge_buff_sites.is_some() {
            for class in WorldCollector::classes() {
                if !classes.contains(&class) {
                    classes.push(class);
                }
            }
        }
        classes
    }

    pub(super) fn collect_entities<R: Read>(
        &mut self,
        tick: GameTick,
        reader: &EntityReader<R>,
        entities: &Entities,
        class_ids: &ClassIds,
        projection: &Projection,
    ) -> Result<(), AnalysisError> {
        if self.first_tick.is_none() || self.match_clock.is_some() {
            for change in reader
                .entity_changes()
                .filter(|change| change.class_id() == class_ids.rules)
            {
                let Some(entity) = entities.get(change.entity_index()) else {
                    continue;
                };
                if self.first_tick.is_none()
                    && let Some(GameRules {
                        state: LIVE_STATE,
                        mode,
                        match_id,
                    }) = (projection.game_rules)(entity)
                {
                    if mode != NORMAL_MODE {
                        return Err(AnalysisError::UnsupportedMode { mode });
                    }
                    self.first_tick = Some(tick);
                    self.match_id = (match_id.0 != 0).then_some(match_id);
                }
                if self.first_tick.is_some() {
                    if let Some(clock) = &mut self.match_clock
                        && let Some(state) = (projection.clock)(entity)
                    {
                        clock.record(tick, state);
                    }
                    break;
                }
            }
        }
        if let Some(inventory) = &mut self.inventory {
            inventory.collect(tick, entities, reader.entity_changes());
        }
        if class_ids.controller.is_none() && class_ids.boss.is_none() {
            return Ok(());
        }
        for change in reader.entity_changes() {
            let class_id = change.class_id();
            if class_ids.controller == Some(class_id) {
                let Some(entity) = entities
                    .get(change.entity_index())
                    .filter(EntityView::is_visible)
                else {
                    continue;
                };
                let Some(reading) = (projection.controller)(entity) else {
                    continue;
                };
                if self.has_credit {
                    self.collect_credit(reading.player, reading.credit, tick)?;
                }
                if let Some(counters) = &mut self.player_counters {
                    counters.record(reading.player.lobby_player_slot, tick, reading.totals);
                }
                self.collect_net_worth(tick, &reading);
                if let Some(roster) = self.roster.as_mut() {
                    let row = reading.apply(roster);
                    if let Some(identities) = &mut self.identities {
                        identities.record(
                            row.player.lobby_player_slot,
                            tick,
                            (projection.steam_id)(entity),
                            row.display_name.as_deref(),
                        );
                    }
                }
            } else if class_ids.boss == Some(class_id)
                && self.first_tick.is_some()
                && change.kind() == EntityChangeKind::Created
                && let Some(spawns) = self.objectives.get_mut(&ObjectiveMetric::MidBossSpawns)
            {
                spawns.push(Observation {
                    tick,
                    subject: EntityInstance {
                        entity_index: change.entity_index(),
                        serial_number: change.serial_number(),
                    },
                    amount: 1,
                });
            }
        }
        self.record_net_worth(tick, entities, class_ids, projection);
        self.collect_hero_states(tick, reader, entities, class_ids, projection);
        Ok(())
    }

    fn record_net_worth(
        &mut self,
        tick: GameTick,
        entities: &Entities,
        class_ids: &ClassIds,
        projection: &Projection,
    ) {
        if self.first_tick.is_some()
            && let Some(net_worth) = self.net_worth.as_mut()
        {
            let egg_souls = class_ids
                .egg_souls
                .as_ref()
                .filter(|_| !self.stale_balances.is_empty())
                .map_or([0; 2], |egg| egg.by_team(entities));
            for balance in self.stale_balances.values() {
                let value = entities
                    .entity_by_handle(balance.pawn)
                    .filter(EntityView::is_visible)
                    .and_then(projection.pawn_net_worth)
                    .and_then(|gold| {
                        i32::try_from(i64::from(gold) + egg_souls[balance.player.team.index()]).ok()
                    })
                    .unwrap_or(balance.controller_value);
                net_worth.update(tick, balance.player, value);
            }
            net_worth.record(tick);
        }
    }

    fn collect_net_worth(&mut self, tick: GameTick, reading: &ControllerReading<'_>) {
        let Some(net_worth) = self.net_worth.as_mut() else {
            return;
        };
        let slot = reading.player.lobby_player_slot;
        let balance = StaleBalance {
            player: reading.player,
            pawn: reading.hero_pawn,
            controller_value: reading.net_worth,
        };
        if reading.is_disconnected {
            self.stale_balances.insert(slot, balance);
        } else if self.stale_balances.get(&slot) != Some(&balance) {
            self.stale_balances.remove(&slot);
            net_worth.update(tick, reading.player, reading.net_worth);
        }
    }

    pub(super) fn collect_published_counters(
        &mut self,
        projection: &Projection,
        class_ids: Option<&ClassIds>,
        bounds: MatchBounds,
        reader: &EntityReader<impl Read>,
        tick: GameTick,
    ) -> bool {
        let (Some(counters), Some(controller)) = (
            &mut self.player_counters,
            class_ids.and_then(|ids| ids.controller),
        ) else {
            return false;
        };
        if tick.0 - bounds.victory_tick.0 > COUNTER_PUBLICATION_TICKS {
            return false;
        }
        if let Some(entities) = reader.entities() {
            for change in reader
                .entity_changes()
                .filter(|change| change.class_id() == controller)
            {
                if let Some(reading) = entities
                    .get(change.entity_index())
                    .filter(EntityView::is_visible)
                    .and_then(projection.controller)
                {
                    let slot = reading.player.lobby_player_slot;
                    counters.record(slot, tick, reading.totals);
                }
            }
        }
        true
    }

    fn collect_hero_states<R: Read>(
        &mut self,
        tick: GameTick,
        reader: &EntityReader<R>,
        entities: &Entities,
        class_ids: &ClassIds,
        projection: &Projection,
    ) {
        let (Some(first_tick), Some(states), Some(controller)) =
            (self.first_tick, &mut self.hero_states, class_ids.controller)
        else {
            return;
        };
        let changes = reader.entity_changes();
        if tick == first_tick
            || changes.clone().any(|change| {
                let class = change.class_id();
                class == controller || Some(class) == class_ids.hero_pawn
            })
        {
            let observations = entities
                .entities_by_class(controller)
                .filter(EntityView::is_visible)
                .filter_map(|entity| (projection.hero_state)(entity, entities));
            states.record_packet(tick, observations);
        }
        if let Some(cooldowns) = &mut self.cooldowns {
            cooldowns.collect(states, tick, entities, changes);
        }
    }

    fn collect_credit(
        &mut self,
        player: Player,
        current: Credit,
        tick: GameTick,
    ) -> Result<(), AnalysisError> {
        let previous = self.credit.insert(player.lobby_player_slot, current);
        if self.first_tick.is_none() {
            return Ok(());
        }
        let prior = previous.unwrap_or_default();
        for (metric, current, prior) in [
            (PlayerMetric::Kills, current.kills, prior.kills),
            (PlayerMetric::Assists, current.assists, prior.assists),
        ] {
            if !self.players.contains_key(&metric) {
                continue;
            }
            if previous.is_none() && current != 0 {
                return Err(AnalysisError::MissingCreditBaseline {
                    metric,
                    lobby_player_slot: player.lobby_player_slot,
                    tick,
                });
            }
            let amount = u32::try_from(i64::from(current) - i64::from(prior)).map_err(|_| {
                AnalysisError::CreditDecreased {
                    metric,
                    lobby_player_slot: player.lobby_player_slot,
                    tick,
                }
            })?;
            if amount != 0 {
                self.push_player(metric, tick, player, amount);
            }
        }
        Ok(())
    }

    pub(super) fn push_player(
        &mut self,
        metric: PlayerMetric,
        tick: GameTick,
        subject: Player,
        amount: u32,
    ) {
        if let Some(series) = self.players.get_mut(&metric) {
            series.push(Observation {
                tick,
                subject,
                amount,
            });
        }
    }
}

pub(super) struct ClassIds {
    pub(super) schema: Arc<Schema>,
    rules: ClassId,
    controller: Option<ClassId>,
    hero_pawn: Option<ClassId>,
    egg_souls: Option<EggSouls>,
    boss: Option<ClassId>,
}

#[derive(PartialEq, Eq)]
struct StaleBalance {
    player: Player,
    pawn: EntityHandle,
    controller_value: i32,
}
