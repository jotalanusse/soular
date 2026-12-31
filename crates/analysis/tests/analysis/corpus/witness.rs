use std::collections::{BTreeMap, BTreeSet};

use soular_analysis::{
    GameTick, LobbyPlayerSlot, MatchEventKind, MatchTeam, ReplayAnalysis, RiftPhase, Team,
    WorldEventKind,
};
use soular_demo::entities::{
    Changes, ClassFilter, Entities, EntityOptions, EntityView, FieldKey, FieldValue, Schema,
};
use soular_demo::ids::{ClassId, EntityHandle};
use soular_test_support::TestResult;
use soular_test_support::valve_names::PLAYER_CONTROLLER_CLASS_NAME;

const SIX_GEESE: &str = "CCitadel_Item_SixGeeseALaying";
const RULES: &str = "CCitadelGameRulesProxy";
const TEAM: &str = "CCitadelTeam";
const PATRON: &str = "CNPC_Boss_Tier3";
const CAMP_WITHOUT_NEXT_SPAWN: f32 = -1.0;
const UNSCORED_RIFT_TEAM: i64 = -1;
const EMERGING_RIFT_GIVE_UP: f32 = f32::MAX;
const NO_HERO: u64 = 0;
const UNASSIGNED_TEAM: &str = "Unassigned";
const NEUTRAL_TEAM: &str = "NEUTRAL";

#[derive(Default)]
pub(super) struct Witness {
    keys: Option<Keys>,
    listed: BTreeMap<Team, BTreeSet<LobbyPlayerSlot>>,
    towers: BTreeSet<(MatchTeam, Team)>,
    names: BTreeMap<Team, String>,
    base_guardian_clears: [Vec<GameTick>; 2],
    rift: Vec<(GameTick, RiftState)>,
    camp_keys: Vec<FieldKey>,
    camp_readings: [u64; 2],
    rejuvenators: Vec<(GameTick, [i64; 2])>,
    heroes: BTreeMap<u64, Vec<(GameTick, u64)>>,
    balances: BTreeMap<u64, Vec<(GameTick, u32)>>,
    egg_souls: Vec<(GameTick, [u32; 2])>,
}

impl Witness {
    pub(super) fn observe(
        &mut self,
        tick: GameTick,
        entities: &Entities,
        changes: Changes<'_>,
    ) -> TestResult {
        let keys = match self.keys.take() {
            Some(keys) => keys,
            None => Keys::new(entities.schema())?,
        };
        let mut team_changed = false;
        let mut rules_changed = false;
        let mut controller_changed = false;
        let mut geese_changed = false;
        for change in changes {
            team_changed |= change.class_id() == keys.team;
            rules_changed |= change.class_id() == keys.rules;
            controller_changed |= change.class_id() == keys.controller;
            geese_changed |= keys
                .geese
                .as_ref()
                .is_some_and(|(id, ..)| *id == change.class_id());
        }
        if geese_changed && let Some((id, team, souls)) = &keys.geese {
            let mut amounts = [0; 2];
            for item in entities
                .entities_by_class(*id)
                .filter(EntityView::is_visible)
            {
                let Some(owner) = item
                    .value(team)
                    .and_then(|v| v.as_unsigned())
                    .and_then(|value| u32::try_from(value).ok())
                    .and_then(|number| MatchTeam::from_team(Team(number)))
                else {
                    continue;
                };
                if let Some(amount) = item.value(souls).and_then(|v| v.as_signed()) {
                    amounts[owner.index()] += u32::try_from(amount)?;
                }
            }
            if self
                .egg_souls
                .last()
                .is_none_or(|&(_, prior)| prior != amounts)
            {
                self.egg_souls.push((tick, amounts));
            }
        }
        if controller_changed {
            for controller in entities.entities_by_class(keys.controller) {
                let unsigned =
                    |key: &FieldKey| controller.value(key).and_then(|value| value.as_unsigned());
                if let (Some(slot), Some(hero)) = (unsigned(&keys.slot), unsigned(&keys.hero)) {
                    if keys.geese.is_some()
                        && let Some(value) = controller
                            .value(&keys.net_worth)
                            .and_then(|v| v.as_signed())
                        && let Ok(value) = u32::try_from(value)
                    {
                        let history = self.balances.entry(slot).or_default();
                        if history.last().is_none_or(|&(_, prior)| prior != value) {
                            history.push((tick, value));
                        }
                    }
                    let history = self.heroes.entry(slot).or_default();
                    if history.last().is_none_or(|&(_, previous)| previous != hero) {
                        history.push((tick, hero));
                    }
                }
            }
        }
        if rules_changed && let Some(rules) = entities.entities_by_class(keys.rules).next() {
            self.observe_rules(&keys, tick, rules, entities)?;
        }
        if team_changed {
            self.observe_teams(&keys, tick, entities)?;
        }
        self.keys = Some(keys);
        Ok(())
    }

    pub(super) fn seasonal_balance(
        &self,
        tick: GameTick,
        slot: LobbyPlayerSlot,
        team: MatchTeam,
        sample: u32,
    ) -> Option<u32> {
        let end = self.egg_souls.partition_point(|(at, _)| *at <= tick);
        let share = self.egg_souls.get(end.checked_sub(1)?)?.1[team.index()];
        let balances = self.balances.get(&u64::from(slot.0))?;
        let end = balances.partition_point(|(at, _)| *at <= tick);
        let balance = balances.get(end.checked_sub(1)?)?.1;
        (balance > sample && balance - sample <= share).then_some(balance)
    }

    fn observe_rules(
        &mut self,
        keys: &Keys,
        tick: GameTick,
        rules: EntityView<'_>,
        entities: &Entities,
    ) -> TestResult {
        let time = |key| {
            rules
                .value(key)
                .and_then(|value| value.as_float())
                .ok_or("a Rift time without a value")
        };
        let scoring_team = rules
            .value(&keys.scoring_team)
            .and_then(|value| value.as_signed())
            .ok_or("a Rift without a scoring team")?;
        let cash_in_started = time(&keys.cash_in_started)?;
        let give_up = time(&keys.give_up)?;
        let state = RiftState::read(scoring_team, cash_in_started, give_up).ok_or_else(|| {
            format!(
                "tick {}: the Rift fields {scoring_team}, {cash_in_started}, {give_up} name no state",
                tick.0
            )
        })?;
        if self.rift.last().is_none_or(|(_, last)| *last != state) {
            self.rift.push((tick, state));
        }
        let counts = keys.rejuvenators.each_ref().map(|key| {
            rules
                .value(key)
                .and_then(|value| value.as_signed())
                .unwrap_or_default()
        });
        if self.rejuvenators.last().map_or([0; 2], |(_, last)| *last) != counts {
            self.rejuvenators.push((tick, counts));
        }
        let camp_count = rules
            .value(&keys.camp_count)
            .and_then(|value| value.as_unsigned())
            .unwrap_or_default();
        for camp in 0..usize::try_from(camp_count)? {
            if camp == self.camp_keys.len() {
                self.camp_keys.push(entities.schema().field_key(
                    RULES,
                    &format!("m_pGameRules.m_vecNeutralCampNextSpawnTimes.{camp}"),
                )?);
            }
            let next_spawn = rules
                .value(&self.camp_keys[camp])
                .and_then(|value| value.as_float())
                .ok_or("a camp without a next spawn time")?;
            if next_spawn.to_bits() == CAMP_WITHOUT_NEXT_SPAWN.to_bits() {
                self.camp_readings[0] += 1;
            } else {
                assert!(
                    next_spawn.is_finite() && next_spawn >= 0.0,
                    "tick {}: camp {camp}: the next spawn time {next_spawn}",
                    tick.0
                );
                self.camp_readings[1] += 1;
            }
        }
        for (side, key) in &keys.towers {
            if let Some(team) = rules
                .value(key)
                .and_then(|value| value.as_unsigned())
                .and_then(|handle| {
                    entities.entity_by_handle(EntityHandle(u32::try_from(handle).ok()?))
                })
                .filter(|tower| tower.class_id() == keys.patron)
                .and_then(|tower| tower.value(&keys.patron_team))
                .and_then(|value| value.as_unsigned())
            {
                self.towers.insert((*side, Team(u32::try_from(team)?)));
            }
        }
        Ok(())
    }

    fn observe_teams(&mut self, keys: &Keys, tick: GameTick, entities: &Entities) -> TestResult {
        for team in entities.entities_by_class(keys.team) {
            let number = team
                .value(&keys.team_number)
                .and_then(|value| value.as_unsigned())
                .ok_or("a team without a number")?;
            let player_count = team
                .value(&keys.player_count)
                .and_then(|value| value.as_unsigned())
                .unwrap_or_default();
            let number = Team(u32::try_from(number)?);
            if let Some(side) = MatchTeam::from_team(number) {
                let cleared_lanes = team
                    .value(&keys.base_guardian_lanes_cleared)
                    .and_then(|value| value.as_unsigned())
                    .ok_or("a team without a base guardian lane count")?;
                let ticks = &mut self.base_guardian_clears[side.index()];
                let cleared_lanes = usize::from(u8::try_from(cleared_lanes)?);
                if cleared_lanes > ticks.len() {
                    ticks.resize(cleared_lanes, tick);
                }
            }
            if let Some(FieldValue::String(name)) = team.value(&keys.team_name) {
                self.names
                    .insert(number, String::from_utf8_lossy(name).into_owned());
            }
            let listed = self.listed.entry(number).or_default();
            for index in 0..player_count {
                let handle = team
                    .value(
                        &entities
                            .schema()
                            .field_key(TEAM, &format!("m_aPlayers.{index}"))?,
                    )
                    .and_then(|value| value.as_unsigned())
                    .ok_or("a listed player without a handle")?;
                if let Some(controller) = entities
                    .entity_by_handle(EntityHandle(u32::try_from(handle)?))
                    .filter(|entity| entity.class_id() == keys.controller)
                    && let Some(slot) = controller
                        .value(&keys.slot)
                        .and_then(|value| value.as_unsigned())
                {
                    listed.insert(LobbyPlayerSlot(u32::try_from(slot)?));
                }
            }
        }
        Ok(())
    }

    pub(super) fn base_guardian_clears_through(&self, victory: GameTick) -> [Vec<GameTick>; 2] {
        self.base_guardian_clears
            .each_ref()
            .map(|ticks| ticks[..ticks.partition_point(|&tick| tick <= victory)].to_vec())
    }

    pub(super) fn compare(&self, analysis: &ReplayAnalysis, name: &str) -> TestResult {
        let roster: BTreeSet<_> = analysis
            .roster()
            .ok_or("no roster")?
            .iter()
            .map(|player| (player.player.team.team(), player.player.lobby_player_slot))
            .collect();
        let listing: BTreeSet<_> = self
            .listed
            .iter()
            .filter(|(_, slots)| roster.iter().any(|(_, slot)| slots.contains(slot)))
            .flat_map(|(team, slots)| slots.iter().map(|slot| (*team, *slot)))
            .collect();
        assert_eq!(
            listing, roster,
            "{name}: the controllers the teams of rostered players list"
        );
        let sides = MatchTeam::ALL.map(|side| (side, side.team()));
        assert_eq!(
            listing
                .iter()
                .map(|(team, _)| *team)
                .collect::<BTreeSet<_>>(),
            sides.map(|(_, team)| team).into(),
            "{name}: the teams that list the rostered players"
        );
        assert_eq!(self.towers, sides.into(), "{name}: the teams of the towers");
        for (side, team) in sides {
            assert_eq!(
                self.names.get(&team),
                Some(&format!("{side:?}")),
                "{name}: the name of team {team:?}"
            );
        }
        for player in analysis.roster().ok_or("no roster")? {
            let slot = player.player.lobby_player_slot;
            let heroes = self
                .heroes
                .get(&u64::from(slot.0))
                .ok_or("a rostered player without a controller")?;
            let bounds = analysis.bounds();
            let start = heroes
                .partition_point(|&(tick, _)| tick <= bounds.first_tick)
                .saturating_sub(1);
            let active: BTreeSet<_> = heroes[start..]
                .iter()
                .take_while(|(tick, _)| *tick <= bounds.victory_tick)
                .map(|&(_, hero)| hero)
                .filter(|&hero| hero != NO_HERO)
                .collect();
            assert_eq!(
                active,
                player
                    .hero_id
                    .map(|hero| u64::from(hero.0))
                    .into_iter()
                    .collect(),
                "{name}: slot {slot}: hero assignments during play"
            );
        }
        assert!(
            analysis.bounds().winner.is_some(),
            "{name}: the winner is a match team"
        );
        Ok(())
    }

    pub(super) fn compare_rift(&self, analysis: &ReplayAnalysis, name: &str) -> TestResult {
        let team_name = |team| self.names.get(&team).map(String::as_str);
        let (_, first) = self.rift.first().ok_or("no Rift reading")?;
        assert!(
            matches!(first, RiftState::Closed(team) if team_name(*team) == Some(UNASSIGNED_TEAM)),
            "{name}: the first Rift state is {first:?}"
        );
        for pair in self.rift.windows(2) {
            let [(_, previous), (tick, next)] = pair else {
                continue;
            };
            let allowed = match (*previous, *next) {
                (RiftState::Closed(_), RiftState::Emerging)
                | (RiftState::Emerging, RiftState::Contestable)
                | (RiftState::Contestable, RiftState::Taken(_)) => true,
                (RiftState::Taken(side), RiftState::Closed(team)) => team == side.team(),
                (RiftState::Contestable, RiftState::Closed(team)) => {
                    team_name(team) == Some(NEUTRAL_TEAM)
                }
                (
                    RiftState::Closed(_)
                    | RiftState::Emerging
                    | RiftState::Contestable
                    | RiftState::Taken(_),
                    _,
                ) => false,
            };
            assert!(
                allowed,
                "{name}: tick {}: {previous:?} then {next:?}",
                tick.0
            );
        }
        let bounds = analysis.bounds();
        let world = analysis.world_objectives().ok_or("no world objectives")?;
        let mut events = Vec::new();
        for (index, &(tick, state)) in self.rift.iter().enumerate() {
            if !(bounds.first_tick..=bounds.victory_tick).contains(&tick) {
                continue;
            }
            let phase = match state {
                RiftState::Emerging => Some(RiftPhase::Emerging),
                RiftState::Contestable => {
                    events.push((tick, WorldEventKind::RiftOpened));
                    Some(RiftPhase::Contestable)
                }
                RiftState::Taken(side) => {
                    events.push((tick, WorldEventKind::RiftWon(side)));
                    None
                }
                RiftState::Closed(_) => None,
            };
            if self
                .rift
                .get(index + 1)
                .is_none_or(|(next, _)| *next != tick)
            {
                assert_eq!(
                    world
                        .frame_at(tick)
                        .ok_or("no world frame")?
                        .rift
                        .map(|rift| rift.phase),
                    phase,
                    "{name}: tick {}",
                    tick.0
                );
            }
        }
        let read: Vec<_> = world
            .events()
            .iter()
            .filter(|event| {
                matches!(
                    event.kind,
                    WorldEventKind::RiftOpened | WorldEventKind::RiftWon(_)
                )
            })
            .map(|event| (event.tick, event.kind))
            .collect();
        assert_eq!(read, events, "{name}: Rift events");
        assert!(
            self.camp_readings.iter().all(|&readings| readings > 0),
            "{name}: camp readings without and with a next spawn: {:?}",
            self.camp_readings
        );
        Ok(())
    }

    pub(super) fn compare_rejuvenator(&self, analysis: &ReplayAnalysis, name: &str) -> TestResult {
        let count_at = |tick: GameTick| {
            self.rejuvenators
                .iter()
                .rfind(|(at, _)| *at <= tick)
                .map_or([0; 2], |(_, counts)| *counts)
        };
        for event in analysis.transcript().ok_or("no transcript")? {
            let MatchEventKind::RejuvenatorClaimed { player } = event.kind else {
                continue;
            };
            let player = player.ok_or("a Rejuvenator capture without a player")?;
            let side = player.team;
            let index = side.index();
            let tick = event.tick;
            assert!(
                count_at(GameTick(tick.0 - 1))[index] < count_at(tick)[index],
                "{name}: tick {}: a Rejuvenator capture by {side:?} without a rise of its count",
                tick.0
            );
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RiftState {
    Closed(Team),
    Emerging,
    Contestable,
    Taken(MatchTeam),
}

impl RiftState {
    fn read(scoring_team: i64, cash_in_started: f32, give_up: f32) -> Option<Self> {
        if cash_in_started.to_bits() == 0 && give_up.to_bits() == 0 {
            return u32::try_from(scoring_team)
                .ok()
                .map(|team| Self::Closed(Team(team)));
        }
        if !(cash_in_started > 0.0 && give_up > cash_in_started && give_up.is_finite()) {
            return None;
        }
        match (
            scoring_team,
            give_up.to_bits() == EMERGING_RIFT_GIVE_UP.to_bits(),
        ) {
            (UNSCORED_RIFT_TEAM, true) => Some(Self::Emerging),
            (UNSCORED_RIFT_TEAM, false) => Some(Self::Contestable),
            (team, false) => u32::try_from(team)
                .ok()
                .map(Team)
                .and_then(MatchTeam::from_team)
                .map(Self::Taken),
            (_, true) => None,
        }
    }
}

struct Keys {
    rules: ClassId,
    scoring_team: FieldKey,
    cash_in_started: FieldKey,
    give_up: FieldKey,
    camp_count: FieldKey,
    rejuvenators: [FieldKey; 2],
    towers: [(MatchTeam, FieldKey); 2],
    patron: ClassId,
    patron_team: FieldKey,
    team: ClassId,
    team_number: FieldKey,
    team_name: FieldKey,
    base_guardian_lanes_cleared: FieldKey,
    player_count: FieldKey,
    controller: ClassId,
    slot: FieldKey,
    hero: FieldKey,
    net_worth: FieldKey,
    geese: Option<(ClassId, FieldKey, FieldKey)>,
}

impl Keys {
    fn new(schema: &Schema) -> TestResult<Self> {
        let class =
            |name| -> TestResult<ClassId> { Ok(schema.class_by_name(name).ok_or(name)?.class_id) };
        let rule = |name| schema.field_key(RULES, &format!("m_pGameRules.{name}"));
        Ok(Self {
            rules: class(RULES)?,
            scoring_team: rule("m_nKothScoringTeam")?,
            cash_in_started: rule("m_timeKothCashInStarted")?,
            give_up: rule("m_timeKothGiveUp")?,
            camp_count: rule("m_vecNeutralCampNextSpawnTimes")?,
            rejuvenators: [rule("m_iAmberRejuvCount")?, rule("m_iSapphireRejuvCount")?],
            towers: [
                (MatchTeam::Amber, rule("m_hTowerAmber")?),
                (MatchTeam::Sapphire, rule("m_hTowerSapphire")?),
            ],
            patron: class(PATRON)?,
            patron_team: schema.field_key(PATRON, "m_iTeamNum")?,
            team: class(TEAM)?,
            team_number: schema.field_key(TEAM, "m_iTeamNum")?,
            team_name: schema.field_key(TEAM, "m_szTeamname")?,
            base_guardian_lanes_cleared: schema.field_key(TEAM, "m_nBaseGuardianLanesCleared")?,
            player_count: schema.field_key(TEAM, "m_aPlayers")?,
            controller: class(PLAYER_CONTROLLER_CLASS_NAME)?,
            slot: schema.field_key(PLAYER_CONTROLLER_CLASS_NAME, "m_unLobbyPlayerSlot")?,
            hero: schema.field_key(PLAYER_CONTROLLER_CLASS_NAME, "m_PlayerDataGlobal.m_nHeroID")?,
            net_worth: schema.field_key(
                PLAYER_CONTROLLER_CLASS_NAME,
                "m_PlayerDataGlobal.m_iGoldNetWorth",
            )?,
            geese: match schema.class_by_name(SIX_GEESE) {
                Some(class) => Some((
                    class.class_id,
                    schema.field_key(SIX_GEESE, "m_iTeamNum")?,
                    schema.field_key(SIX_GEESE, "m_nEggSouls")?,
                )),
                None => None,
            },
        })
    }
}

pub(super) fn options() -> EntityOptions {
    EntityOptions {
        classes: ClassFilter::only([RULES, TEAM, PLAYER_CONTROLLER_CLASS_NAME, PATRON, SIX_GEESE]),
        ..Default::default()
    }
}
