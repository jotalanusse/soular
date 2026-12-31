use std::collections::HashSet;
use std::fmt;
use std::path::Path;

use soular_demo::Demo;
use soular_demo::events::MessageSelection;
use soular_demo::ids::{AccountId, GameTick, HeroId, LobbyPlayerSlot, MatchId, StringToken, Tick};
use soular_demo::protos::{ProtoSet, ProtobufMessage, decode, with_proto_set};

use crate::MatchSummaryError;

/// The first non-test `CCitadelUserMessage_GameOver` and Valve's post-match summary
/// after it, with Valve's names and values.
#[derive(Debug, Clone, PartialEq)]
pub struct MatchSummary {
    pub victory: Victory,
    /// The tick of `CCitadelUserMsg_PostMatchDetails`.
    pub post_match_tick: GameTick,
    pub match_id: MatchId,
    pub start_time: Option<u32>,
    pub duration_s: u32,
    /// `ECitadelLobbyTeam`: 0 for team 2, 1 for team 3.
    pub winning_team: i32,
    pub game_mode: i32,
    /// Each pause is two entries at the same `game_time_s`: one of zero seconds when
    /// it starts and one with its duration.
    pub match_pauses: Vec<Pause>,
    pub objectives: Vec<Objective>,
    pub mid_boss: Vec<MidBoss>,
    pub players: Vec<Player>,
}

impl MatchSummary {
    /// Reads the first non-test victory and the one post-match summary of a demo, at
    /// the cost of reading its message headers.
    pub fn read(path: impl AsRef<Path>) -> Result<Self, MatchSummaryError> {
        let demo = Demo::open(path)?;
        let [victory_message, summary_message] = with_proto_set!(demo.info().proto_set, protos => [
            protos::CCitadelUserMessageGameOver::message_layout().name,
            protos::CCitadelUserMsgPostMatchDetails::message_layout().name,
        ]);
        let selection = MessageSelection::new([victory_message, summary_message])?;
        let mut reader = demo.into_message_reader();
        let mut victory = None;
        let mut summary: Option<Self> = None;
        while let Some(header) = reader.next_header()? {
            let proto_set = reader.proto_set();
            if !selection.contains(proto_set, header.message_id) {
                continue;
            }
            let is_summary = proto_set
                .describe_message(header.message_id)
                .and_then(|description| description.type_name)
                == Some(summary_message);
            if is_summary {
                let tick = game_tick(header.tick, summary_message)?;
                if summary.is_some() {
                    return Err(MatchSummaryError::DuplicateSummary { tick });
                }
                let victory = victory.ok_or(MatchSummaryError::MissingVictory { tick })?;
                summary = Some(Self::from_body(
                    proto_set,
                    reader.read_body()?,
                    tick,
                    victory,
                )?);
            } else if victory.is_none() {
                let tick = game_tick(header.tick, victory_message)?;
                victory = Victory::from_body(proto_set, reader.read_body()?, tick)?;
            }
        }
        summary.ok_or(MatchSummaryError::MissingSummary)
    }

    /// Decodes a `CCitadelUserMsg_PostMatchDetails` body read at `tick`, after
    /// `victory`.
    pub fn from_body(
        proto_set: ProtoSet,
        body: &[u8],
        tick: GameTick,
        victory: Victory,
    ) -> Result<Self, MatchSummaryError> {
        let summary = with_proto_set!(proto_set, protos => {
            let decode_error = |source| MatchSummaryError::Decode {
                message: protos::CCitadelUserMsgPostMatchDetails::message_layout().name,
                tick,
                source,
            };
            let details = decode::<protos::CCitadelUserMsgPostMatchDetails>(body).map_err(decode_error)?;
            let info = protos::decode_match_details(&details)
                .map_err(decode_error)?
                .match_info
                .ok_or(MatchSummaryError::MissingField { field: "match_info" })?;
            let match_pauses = info.match_pauses.iter().map(|pause| Ok(Pause {
                game_time_s: required(pause.game_time_s, "match_pauses.game_time_s")?,
                pause_duration_s: required(pause.pause_duration_s, "match_pauses.pause_duration_s")?,
            })).collect::<Result<_, MatchSummaryError>>()?;
            let objectives = info.objectives.iter().map(|objective| Ok(Objective {
                team_objective_id: required(objective.team_objective_id, "objectives.team_objective_id")?,
                team: required(objective.team, "objectives.team")?,
                destroyed_time_s: required(objective.destroyed_time_s, "objectives.destroyed_time_s")?,
            })).collect::<Result<_, MatchSummaryError>>()?;
            let mid_boss = info.mid_boss.iter().map(|boss| Ok(MidBoss {
                team_killed: required(boss.team_killed, "mid_boss.team_killed")?,
                team_claimed: required(boss.team_claimed, "mid_boss.team_claimed")?,
                destroyed_time_s: required(boss.destroyed_time_s, "mid_boss.destroyed_time_s")?,
            })).collect::<Result<_, MatchSummaryError>>()?;
            let players = info.players.iter().map(|player| {
                let death_details = player.death_details.iter().map(|death| {
                    let position = death.death_pos.as_ref().ok_or(MatchSummaryError::MissingField { field: "death_details.death_pos" })?;
                    Ok(Death {
                        game_time_s: required(death.game_time_s, "death_details.game_time_s")?,
                        killer_player_slot: LobbyPlayerSlot(required(death.killer_player_slot, "death_details.killer_player_slot")?),
                        death_duration_s: required(death.death_duration_s, "death_details.death_duration_s")?,
                        death_pos: Position {
                            x: required(position.x, "death_details.death_pos.x")?,
                            y: required(position.y, "death_details.death_pos.y")?,
                            z: required(position.z, "death_details.death_pos.z")?,
                        },
                    })
                }).collect::<Result<_, MatchSummaryError>>()?;
                let power_up_buffs = player.power_up_buffs.iter().map(|buff| Ok(PowerUpBuff {
                    r#type: required(buff.r#type.clone(), "power_up_buffs.type")?,
                    value: required(buff.value, "power_up_buffs.value")?,
                    is_permanent: required(buff.is_permanent, "power_up_buffs.is_permanent")?,
                    pickup_times_s: buff.pickup_times_s.clone(),
                })).collect::<Result<_, MatchSummaryError>>()?;
                let stats = player.stats.iter().map(|stats| Ok(PeriodicStats {
                    time_stamp_s: required(stats.time_stamp_s, "stats.time_stamp_s")?,
                    net_worth: required(stats.net_worth, "stats.net_worth")?,
                    player_damage: required(stats.player_damage, "stats.player_damage")?,
                    player_healing: required(stats.player_healing, "stats.player_healing")?,
                    boss_damage: required(stats.boss_damage, "stats.boss_damage")?,
                })).collect::<Result<_, MatchSummaryError>>()?;
                Ok(Player {
                    account_id: AccountKey(AccountId(required(player.account_id, "players.account_id")?)),
                    player_slot: LobbyPlayerSlot(required(player.player_slot, "players.player_slot")?),
                    team: required(player.team, "players.team")?,
                    hero_id: HeroId(required(player.hero_id, "players.hero_id")?),
                    assigned_lane: required(player.assigned_lane, "players.assigned_lane")?,
                    kills: required(player.kills, "players.kills")?,
                    deaths: required(player.deaths, "players.deaths")?,
                    assists: required(player.assists, "players.assists")?,
                    denies: required(player.denies, "players.denies")?,
                    net_worth: required(player.net_worth, "players.net_worth")?,
                    last_hits: required(player.last_hits, "players.last_hits")?,
                    level: required(player.level, "players.level")?,
                    abandon_match_time_s: required(player.abandon_match_time_s, "players.abandon_match_time_s")?,
                    unsold_items: player.items.iter()
                        .filter(|item| item.sold_time_s == Some(0))
                        .map(|item| required(item.item_id, "items.item_id").map(StringToken))
                        .collect::<Result<_, _>>()?,
                    death_details,
                    power_up_buffs,
                    stats,
                })
            }).collect::<Result<Vec<_>, MatchSummaryError>>()?;
            Self {
                victory,
                post_match_tick: tick,
                match_id: MatchId(required(info.match_id, "match_id")?),
                start_time: info.start_time,
                duration_s: required(info.duration_s, "duration_s")?,
                winning_team: required(info.winning_team, "winning_team")?,
                game_mode: required(info.game_mode, "game_mode")?,
                match_pauses,
                objectives,
                mid_boss,
                players,
            }
        });
        require_unique_accounts(summary.players.iter().map(|player| player.account_id))?;
        Ok(summary)
    }

    pub fn player_by_slot(&self, player_slot: LobbyPlayerSlot) -> Option<&Player> {
        self.players
            .iter()
            .find(|player| player.player_slot == player_slot)
    }
}

/// The first `CCitadelUserMessage_GameOver` whose `just_a_test` is not set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Victory {
    pub tick: GameTick,
    /// The winning team as an entity team number (2 or 3).
    pub winning_team: i32,
}

impl Victory {
    /// Decodes a `CCitadelUserMessage_GameOver` body; `None` for a test victory.
    pub fn from_body(
        proto_set: ProtoSet,
        body: &[u8],
        tick: GameTick,
    ) -> Result<Option<Self>, MatchSummaryError> {
        with_proto_set!(proto_set, protos => {
            let message = decode::<protos::CCitadelUserMessageGameOver>(body).map_err(|source| {
                MatchSummaryError::Decode { message: protos::CCitadelUserMessageGameOver::message_layout().name, tick, source }
            })?;
            if message.just_a_test.unwrap_or_default() {
                return Ok(None);
            }
            Ok(Some(Self { tick, winning_team: required(message.winning_team, "GameOver winning_team")? }))
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pause {
    pub game_time_s: u32,
    pub pause_duration_s: u32,
}

/// A structure of `ECitadelTeamObjective`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Objective {
    pub team_objective_id: i32,
    /// The owner, as `ECitadelLobbyTeam`.
    pub team: i32,
    /// 0 when the structure stands at the end.
    pub destroyed_time_s: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MidBoss {
    pub team_killed: i32,
    pub team_claimed: i32,
    pub destroyed_time_s: u32,
}

/// A row of Valve's post-match scoreboard.
#[derive(Debug, Clone, PartialEq)]
pub struct Player {
    pub account_id: AccountKey,
    pub player_slot: LobbyPlayerSlot,
    /// `ECitadelLobbyTeam`: 0 for team 2, 1 for team 3.
    pub team: i32,
    pub hero_id: HeroId,
    pub assigned_lane: u32,
    pub kills: u32,
    pub deaths: u32,
    pub assists: u32,
    pub denies: u32,
    pub net_worth: u32,
    pub last_hits: u32,
    pub level: u32,
    /// 0 when the player did not abandon.
    pub abandon_match_time_s: u32,
    /// Item IDs with a sale time of zero in the final inventory.
    pub unsold_items: Vec<StringToken>,
    /// In the order of `game_time_s`.
    pub death_details: Vec<Death>,
    pub power_up_buffs: Vec<PowerUpBuff>,
    /// In the order of `time_stamp_s`; the last is stamped `duration_s`.
    pub stats: Vec<PeriodicStats>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Death {
    pub game_time_s: u32,
    /// `LobbyPlayerSlot(0)` when no player is credited.
    pub killer_player_slot: LobbyPlayerSlot,
    pub death_duration_s: u32,
    pub death_pos: Position,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Position {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PowerUpBuff {
    pub r#type: String,
    pub value: u32,
    pub is_permanent: bool,
    pub pickup_times_s: Vec<u32>,
}

/// One periodic sample of `stats`. Its kills, deaths, assists, `max_health` and
/// `creep_kills` are left out: they count something other than the player's totals.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PeriodicStats {
    pub time_stamp_s: u32,
    pub net_worth: u32,
    pub player_damage: u32,
    pub player_healing: u32,
    pub boss_damage: u32,
}

/// A player's account as a join key only: it has no `Display`, and its `Debug`
/// prints no digits, so no test output carries an account id.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct AccountKey(AccountId);

impl From<AccountId> for AccountKey {
    fn from(account_id: AccountId) -> Self {
        Self(account_id)
    }
}

impl fmt::Debug for AccountKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("AccountKey(..)")
    }
}

fn required<T>(value: Option<T>, field: &'static str) -> Result<T, MatchSummaryError> {
    value.ok_or(MatchSummaryError::MissingField { field })
}

fn game_tick(tick: Tick, message: &'static str) -> Result<GameTick, MatchSummaryError> {
    tick.game_tick()
        .ok_or(MatchSummaryError::SignonMessage { message })
}

fn require_unique_accounts(
    accounts: impl IntoIterator<Item = AccountKey>,
) -> Result<(), MatchSummaryError> {
    let mut unique = HashSet::new();
    for account in accounts {
        if !unique.insert(account) {
            return Err(MatchSummaryError::DuplicateAccount);
        }
    }
    if unique.is_empty() {
        return Err(MatchSummaryError::NoPlayers);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(account_id: u32) -> AccountKey {
        AccountKey::from(AccountId(account_id))
    }

    #[test]
    fn summary_players_are_present_and_unique() {
        assert!(require_unique_accounts([key(1), key(2)]).is_ok());
        assert!(matches!(
            require_unique_accounts([key(1), key(1)]),
            Err(MatchSummaryError::DuplicateAccount)
        ));
        assert!(matches!(
            require_unique_accounts([]),
            Err(MatchSummaryError::NoPlayers)
        ));
    }

    #[test]
    fn an_account_key_prints_no_digit_of_the_account() {
        let printed = format!("{:?} {:#?}", key(123_456_789), [key(987)]);
        assert!(!printed.chars().any(|character| character.is_ascii_digit()));
    }
}
