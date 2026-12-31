use std::collections::{BTreeMap, HashMap, HashSet};

use soular_demo::DemoInfo;
use soular_demo::entities::{Entities, EntityView, FieldKey, FieldValue, Schema};
use soular_demo::ids::{ClassId, EntityHandle, EntityIndex, SteamId, Team, Tick};
use soular_demo::protos::{ProtoSet, decode, with_proto_set};
use soular_match_summary::{AccountKey, MatchSummary, Player};
use soular_test_support::valve_names::{PLAYER_CONTROLLER_CLASS_NAME, PLAYER_PAWN_CLASS_NAME};

use super::TestResult;

const NORMAL_GAME_MODE: i32 = 1;
const SIX_GEESE_CLASS: &str = "CCitadel_Item_SixGeeseALaying";

#[derive(Debug, Default)]
pub(super) struct Report {
    pub(super) problems: Vec<String>,
    clock_problems: Vec<String>,
    player_count: usize,
    max_net_worth_delay_ticks: u32,
    finalization_ticks: u32,
    is_clock_checked: bool,
}

pub(super) struct Observer {
    keys: Option<Keys>,
    server_start_tick: u32,
    interval_seconds: f32,
    victory: Option<(u32, i32)>,
    players: HashMap<AccountKey, PlayerValues>,
    cutoff_clock_seconds: Option<f32>,
    has_checked_postgame: bool,
    has_finished: bool,
    report: Report,
}

impl Observer {
    pub(super) fn new(info: &DemoInfo) -> TestResult<Self> {
        Ok(Self {
            keys: None,
            server_start_tick: info.server_start_tick.ok_or("no server start tick")?.0,
            interval_seconds: info
                .server_info
                .as_ref()
                .and_then(|info| info.tick_interval_seconds)
                .ok_or("no tick interval")?,
            victory: None,
            players: HashMap::new(),
            cutoff_clock_seconds: None,
            has_checked_postgame: false,
            has_finished: false,
            report: Report::default(),
        })
    }

    pub(super) fn game_over(
        &mut self,
        proto_set: ProtoSet,
        body: &[u8],
        entities: &Entities,
        tick: Tick,
    ) -> TestResult {
        if let Some(winner) = game_over_winner(proto_set, body)?
            && self.victory.is_none()
        {
            self.victory = Some((tick.game_tick().ok_or("GameOver during signon")?.0, winner));
            self.observe(entities, tick)?;
        }
        Ok(())
    }

    pub(super) fn observe(&mut self, entities: &Entities, tick: Tick) -> TestResult {
        let Some((end_tick, _)) = self.victory else {
            return Ok(());
        };
        if self.has_finished {
            return Ok(());
        }
        if self.keys.is_none() {
            self.keys = Some(Keys::new(entities.schema())?);
        }
        let keys = self.keys.as_ref().ok_or("no keys")?;
        let tick = tick.game_tick().ok_or("finalization during signon")?.0;
        let goose_owners = goose_owners(entities, keys);
        let team_shares = team_egg_souls(entities, keys)?;
        let class = entities
            .schema()
            .class_by_name(PLAYER_CONTROLLER_CLASS_NAME)
            .ok_or("no controllers")?;
        for controller in entities.entities_by_class(class.class_id) {
            let Some(steam_id) = controller
                .value(&keys.steam_id)
                .and_then(|value| value.as_unsigned())
            else {
                continue;
            };
            let Some(pawn) = resolve_handle(entities, &controller, &keys.pawn_handle) else {
                continue;
            };
            let values = self
                .players
                .entry(AccountKey::from(SteamId(steam_id).account_id()))
                .or_default();
            values.player_slot = controller.entity_index().as_u32().saturating_sub(1);
            values.level = values.level.or_else(|| integer(&pawn, &keys.pawn_level));
            let net_worth = if goose_owners.contains(&pawn.entity_index()) {
                integer(&controller, &keys.controller_net_worth)
            } else {
                let team = pawn_team(&pawn, keys)?;
                let share = team_shares.get(&team).copied().unwrap_or_default();
                integer(&pawn, &keys.pawn_currency)
                    .zip(integer(&pawn, &keys.spent_currency))
                    .map(|(current, spent)| current + spent + share)
            };
            if let Some(net_worth) = net_worth {
                values
                    .net_worths
                    .entry(net_worth)
                    .or_insert(tick - end_tick);
            }
        }
        self.observe_clock(entities, tick)?;
        Ok(())
    }

    #[expect(
        clippy::cast_precision_loss,
        clippy::float_cmp,
        reason = "the assertion reproduces the server's exact float32 clock arithmetic"
    )]
    fn observe_clock(&mut self, entities: &Entities, tick: u32) -> TestResult {
        if self.has_checked_postgame {
            return Ok(());
        }
        let keys = self.keys.as_ref().ok_or("no keys")?;
        let class = entities
            .schema()
            .class_by_name("CCitadelGameRulesProxy")
            .ok_or("no game rules class")?;
        let rules = entities
            .entities_by_class(class.class_id)
            .next()
            .ok_or("no game rules")?;
        if integer(&rules, &keys.rules[0]) != Some(8) {
            return Ok(());
        }
        let end_tick = self.victory.ok_or("no victory")?.0;
        let update_tick = integer(&rules, &keys.rules[1]).ok_or("no clock update tick")?;
        let stored_clock = float(&rules, &keys.rules[2])?;
        let state_start = float(&rules, &keys.rules[3])?;
        let game_start = float(&rules, &keys.rules[4])?;
        let paused_ticks = integer(&rules, &keys.rules[5]).ok_or("no paused ticks")?;
        let server_tick = tick + self.server_start_tick;
        let paused_at = match rules.value(&keys.rules[6]) {
            Some(FieldValue::Bool(true)) => {
                Some(integer(&rules, &keys.rules[7]).ok_or("no pause start tick")?)
            }
            Some(FieldValue::Bool(false)) => None,
            _ => return Err("no paused flag".into()),
        };
        let current_tick = paused_at.map_or_else(
            || i64::from(server_tick),
            |pause_tick| i64::from(server_tick).min(pause_tick),
        );
        let end_server_tick = i64::from(end_tick + self.server_start_tick);
        let cutoff_tick = paused_at.map_or(end_server_tick, |pause_tick| {
            end_server_tick.min(pause_tick)
        });
        let adjusted_time = current_tick as f32 * self.interval_seconds
            - paused_ticks as f32 * self.interval_seconds;
        let cutoff_clock = cutoff_tick as f32 * self.interval_seconds
            - paused_ticks as f32 * self.interval_seconds
            - game_start;
        if update_tick != i64::from(server_tick)
            || state_start != adjusted_time
            || stored_clock != state_start - game_start
            || tick.saturating_sub(end_tick) > 1
        {
            self.report.clock_problems.push(format!("clock at tick {tick}: update {update_tick}, expected {server_tick}; state {state_start}, expected {adjusted_time}; stored {stored_clock}, cutoff {cutoff_clock}; GameOver {end_tick}"));
        }
        self.cutoff_clock_seconds = Some(cutoff_clock);
        self.has_checked_postgame = true;
        self.report.is_clock_checked = true;
        Ok(())
    }

    pub(super) fn summary(
        &mut self,
        summary: &MatchSummary,
        entities: &Entities,
        tick: Tick,
    ) -> TestResult {
        self.observe(entities, tick)?;
        if summary.game_mode != NORMAL_GAME_MODE {
            return Err("summary comparison is qualified for normal mode only".into());
        }
        let (duration, winner) = (summary.duration_s, summary.winning_team);
        let (end_tick, game_winner) = self.victory.ok_or("summary without non-test GameOver")?;
        self.report.finalization_ticks =
            tick.game_tick().ok_or("summary during signon")?.0 - end_tick;
        if game_winner != winner + 2 {
            self.report
                .clock_problems
                .push(format!("winner {game_winner}, summary {winner}"));
        }
        let elapsed = self
            .cutoff_clock_seconds
            .ok_or("no post-game clock observation")?;
        if duration != metadata_duration_seconds(elapsed) {
            self.report.clock_problems.push(format!(
                "duration {duration} seconds, cutoff {elapsed} seconds"
            ));
        }
        for player in &summary.players {
            self.check_player(player, duration)?;
        }
        self.has_finished = true;
        Ok(())
    }

    fn check_player(&mut self, player: &Player, duration_seconds: u32) -> TestResult {
        let values = self
            .players
            .get(&player.account_id)
            .ok_or("summary player has no pawn during finalization")?;
        let net_worth = i64::from(player.net_worth);
        let level = i64::from(player.level);
        if values.level != Some(level) {
            self.report.problems.push(format!(
                "slot {}: base level {:?}, summary {level}",
                values.player_slot, values.level
            ));
        }
        if let Some(delay) = values.net_worths.get(&net_worth) {
            self.report.max_net_worth_delay_ticks =
                self.report.max_net_worth_delay_ticks.max(*delay);
        } else {
            self.report.problems.push(format!("slot {}: net worth {net_worth} currency units absent during {} finalization ticks; observed {:?}", values.player_slot, self.report.finalization_ticks, values.net_worths.keys().collect::<Vec<_>>()));
        }
        let mut previous_stamp = None;
        if player.stats.last().map(|stats| stats.time_stamp_s) != Some(duration_seconds) {
            return Err("periodic statistics lack their final duration timestamp".into());
        }
        for stats in &player.stats {
            let stamp = stats.time_stamp_s;
            if previous_stamp.is_some_and(|previous| stamp < previous) {
                return Err("periodic timestamps go backwards".into());
            }
            previous_stamp = Some(stamp);
        }
        self.report.player_count += 1;
        Ok(())
    }

    pub(super) fn finish(self) -> Report {
        self.report
    }
}

#[derive(Default)]
struct PlayerValues {
    player_slot: u32,
    net_worths: BTreeMap<i64, u32>,
    level: Option<i64>,
}

struct SixGeeseKeys {
    class_id: ClassId,
    owner: FieldKey,
    souls: FieldKey,
}

struct Keys {
    steam_id: FieldKey,
    pawn_handle: FieldKey,
    pawn_team: FieldKey,
    pawn_level: FieldKey,
    pawn_currency: FieldKey,
    spent_currency: FieldKey,
    controller_net_worth: FieldKey,
    goose_owner: Option<FieldKey>,
    six_geese: Option<SixGeeseKeys>,
    rules: Vec<FieldKey>,
}

impl Keys {
    fn new(schema: &Schema) -> TestResult<Self> {
        let controller = |name: &str| schema.field_key(PLAYER_CONTROLLER_CLASS_NAME, name);
        let pawn = |name: &str| schema.field_key(PLAYER_PAWN_CLASS_NAME, name);
        let six_geese = match schema.class_by_name(SIX_GEESE_CLASS) {
            Some(class) => Some(SixGeeseKeys {
                class_id: class.class_id,
                owner: schema.field_key(SIX_GEESE_CLASS, "m_hOwnerEntity")?,
                souls: schema.field_key(SIX_GEESE_CLASS, "m_nEggSouls")?,
            }),
            None => None,
        };
        let rules = [
            "m_eGameState",
            "m_nMatchClockUpdateTick",
            "m_flMatchClockAtLastUpdate",
            "m_flGameStateStartTime",
            "m_flGameStartTime",
            "m_nTotalPausedTicks",
            "m_bGamePaused",
            "m_nPauseStartTick",
        ]
        .into_iter()
        .map(|name| schema.field_key("CCitadelGameRulesProxy", &format!("m_pGameRules.{name}")))
        .collect::<Result<_, _>>()?;
        Ok(Self {
            steam_id: controller("m_steamID")?,
            pawn_handle: controller("m_hHeroPawn")?,
            pawn_team: pawn("m_iTeamNum")?,
            pawn_level: pawn("m_nLevel")?,
            pawn_currency: pawn("m_nCurrencies.0")?,
            spent_currency: pawn("m_nSpentCurrencies.0")?,
            controller_net_worth: controller("m_PlayerDataGlobal.m_iGoldNetWorth")?,
            goose_owner: schema
                .field_key("CCitadel_Item_GooseEgg", "m_hOwnerEntity")
                .ok(),
            six_geese,
            rules,
        })
    }
}

fn integer(entity: &EntityView<'_>, key: &FieldKey) -> Option<i64> {
    let value = entity.value(key)?;
    value.as_signed().or_else(|| {
        value
            .as_unsigned()
            .and_then(|number| i64::try_from(number).ok())
    })
}

fn float(entity: &EntityView<'_>, key: &FieldKey) -> TestResult<f32> {
    entity
        .value(key)
        .and_then(|value| value.as_float())
        .ok_or_else(|| "missing clock float".into())
}

fn resolve_handle<'a>(
    entities: &'a Entities,
    entity: &EntityView<'_>,
    key: &FieldKey,
) -> Option<EntityView<'a>> {
    let handle = entity.value(key)?.as_unsigned()?;
    entities.entity_by_handle(EntityHandle(u32::try_from(handle).ok()?))
}

fn pawn_team(pawn: &EntityView<'_>, keys: &Keys) -> TestResult<Team> {
    let team = integer(pawn, &keys.pawn_team).ok_or("missing pawn team")?;
    Ok(Team(u32::try_from(team)?))
}

fn team_egg_souls(entities: &Entities, keys: &Keys) -> TestResult<HashMap<Team, i64>> {
    let mut shares = HashMap::new();
    let Some(item) = &keys.six_geese else {
        return Ok(shares);
    };
    for entity in entities
        .entities_by_class(item.class_id)
        .filter(EntityView::is_visible)
    {
        let owner =
            resolve_handle(entities, &entity, &item.owner).ok_or("missing Six Geese owner")?;
        let team = pawn_team(&owner, keys)?;
        let souls = integer(&entity, &item.souls).ok_or("missing Six Geese balance")?;
        *shares.entry(team).or_default() += souls;
    }
    Ok(shares)
}

fn goose_owners(entities: &Entities, keys: &Keys) -> HashSet<EntityIndex> {
    let (Some(class), Some(key)) = (
        entities.schema().class_by_name("CCitadel_Item_GooseEgg"),
        &keys.goose_owner,
    ) else {
        return HashSet::new();
    };
    entities
        .entities_by_class(class.class_id)
        .filter_map(|item| resolve_handle(entities, &item, key))
        .map(|owner| owner.entity_index())
        .collect()
}

fn game_over_winner(proto_set: ProtoSet, body: &[u8]) -> TestResult<Option<i32>> {
    with_proto_set!(proto_set, protos => {
        let message = decode::<protos::CCitadelUserMessageGameOver>(body)?;
        if message.just_a_test.unwrap_or_default() {
            Ok(None)
        } else {
            Ok(Some(message.winning_team.ok_or("GameOver has no winner")?))
        }
    })
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the server clamps to zero then converts the rounded float duration to uint32"
)]
fn metadata_duration_seconds(elapsed_seconds: f32) -> u32 {
    (elapsed_seconds + 0.5).max(0.0) as u32
}

#[test]
fn metadata_duration_rounds_half_seconds_up_and_clamps_negative_time() {
    for (elapsed_seconds, expected_seconds) in [
        (-4.0, 0),
        (-0.5, 0),
        (0.25, 0),
        (0.5, 1),
        (1.5, 2),
        (2.5, 3),
    ] {
        assert_eq!(metadata_duration_seconds(elapsed_seconds), expected_seconds);
    }
}

#[test]
fn test_gameover_messages_are_ignored_before_winner_validation() -> TestResult {
    for proto_set in ProtoSet::ALL {
        assert_eq!(game_over_winner(proto_set, &[0x10, 1])?, None);
        assert_eq!(game_over_winner(proto_set, &[0x08, 2])?, Some(2));
        assert!(game_over_winner(proto_set, &[]).is_err());
    }
    Ok(())
}

#[test]
fn final_levels_and_net_worth_match_the_native_finalization_interval() {
    for report in super::reports() {
        assert_eq!(
            report.stats.player_count,
            super::PLAYERS_PER_MATCH,
            "{}: every player compared",
            report.name
        );
        assert!(
            report.stats.problems.is_empty(),
            "{}: {:?}",
            report.name,
            report.stats.problems
        );
    }
}

#[test]
fn native_victory_and_postgame_clocks_agree_with_the_summary() {
    for report in super::reports() {
        assert!(
            report.stats.is_clock_checked,
            "{}: clock checked",
            report.name
        );
        assert!(
            report.stats.clock_problems.is_empty(),
            "{}: {:?}",
            report.name,
            report.stats.clock_problems
        );
    }
}
