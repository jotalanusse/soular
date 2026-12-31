use diesel::sql_types::{BigInt, Float, Integer, Nullable, Text};
use diesel::{
    OptionalExtension as _, QueryableByName, RunQueryDsl as _, SqliteConnection, sql_query,
};

use soular_analysis::{MatchId, MatchTeam};
use soular_ids::SteamId;

use super::{MATCH_DATA_REVISION, events, samples, signed};
use crate::database::{DatabaseError, Result, new_id, timing};
use crate::library::model::{HISTORY_INTERVAL_SECONDS, MatchRecord, PlayerRecord};

#[derive(QueryableByName)]
struct Identity {
    #[diesel(sql_type = Text)]
    id: String,
}

#[derive(QueryableByName)]
struct Slot {
    #[diesel(sql_type = BigInt)]
    lobby_player_slot: i64,
}

#[derive(QueryableByName)]
struct PriorView {
    #[diesel(sql_type = Text)]
    profile_id: String,
    #[diesel(sql_type = Nullable<Text>)]
    match_id: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    valve_match_id: Option<String>,
}

pub(crate) fn record(
    connection: &mut SqliteConnection,
    profile_id: &str,
    record: &MatchRecord,
    view_id: &str,
    opened_at: i64,
) -> Result<Option<String>> {
    let prior = sql_query(
        "SELECT v.profile_id, v.match_id, m.valve_match_id FROM replay_views v
        LEFT JOIN matches m ON m.id = v.match_id WHERE v.id = ?",
    )
    .bind::<Text, _>(view_id)
    .get_result::<PriorView>(timing::named(connection, "previous_view"))
    .optional()?;
    if let Some(prior) = prior {
        if prior.profile_id != profile_id
            || prior.valve_match_id != record.match_id.map(|id| id.0.to_string())
        {
            return Err(DatabaseError::InvalidData);
        }
        return Ok(prior.match_id);
    }
    let match_id = record
        .match_id
        .map(|id| store_match(connection, profile_id, record, id, opened_at))
        .transpose()?;
    let tick_count = record
        .victory_tick
        .0
        .checked_sub(record.first_tick.0)
        .ok_or(DatabaseError::InvalidData)?;
    sql_query(
        "INSERT INTO replay_views
        (id, profile_id, match_id, opened_at, tick_count, duration_ms, created_at, updated_at)
        VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?4, ?4)",
    )
    .bind::<Text, _>(view_id)
    .bind::<Text, _>(profile_id)
    .bind::<Nullable<Text>, _>(&match_id)
    .bind::<BigInt, _>(opened_at)
    .bind::<BigInt, _>(i64::from(tick_count) + 1)
    .bind::<BigInt, _>(signed(record.duration_ms)?)
    .execute(timing::named(connection, "record_view"))?;
    Ok(match_id)
}

pub(in crate::database) fn store_match(
    connection: &mut SqliteConnection,
    profile_id: &str,
    record: &MatchRecord,
    valve_id: MatchId,
    saved_at: i64,
) -> Result<String> {
    if record.teams.each_ref().map(|team| team.team) != MatchTeam::ALL
        || !record.tick_interval_seconds.is_finite()
        || record.players.is_empty()
    {
        return Err(DatabaseError::InvalidData);
    }
    let id = write_metadata(connection, record, valve_id, saved_at)?;
    verify_slots(connection, &id, &record.players)?;
    sql_query(
        "INSERT INTO profile_matches (id, profile_id, match_id, created_at, updated_at)
        VALUES (?1, ?2, ?3, ?4, ?4)
        ON CONFLICT(profile_id, match_id) DO UPDATE SET
            updated_at = excluded.updated_at, deleted_at = NULL",
    )
    .bind::<Text, _>(new_id())
    .bind::<Text, _>(profile_id)
    .bind::<Text, _>(&id)
    .bind::<BigInt, _>(saved_at)
    .execute(timing::named(connection, "link_match"))?;
    for team in &record.teams {
        let team_id = sql_query(
            "INSERT INTO match_teams (id, match_id, team, created_at, updated_at)
            VALUES (?1, ?2, ?3, ?4, ?4) ON CONFLICT(match_id, team) DO UPDATE SET
                updated_at = excluded.updated_at, deleted_at = NULL RETURNING id",
        )
        .bind::<Text, _>(new_id())
        .bind::<Text, _>(&id)
        .bind::<BigInt, _>(i64::from(team.team.team().0))
        .bind::<BigInt, _>(saved_at)
        .get_result::<Identity>(timing::named(connection, "save_team"))?
        .id;
        samples::team(connection, &team_id, team, record, saved_at)?;
    }
    for player in &record.players {
        let participant = write_player(connection, &id, player, saved_at)?;
        samples::player(connection, &participant, player, record, saved_at)?;
    }
    events::replace(connection, &id, record, saved_at)?;
    Ok(id)
}

fn verify_slots(
    connection: &mut SqliteConnection,
    match_id: &str,
    players: &[PlayerRecord],
) -> Result<()> {
    let stored = sql_query(
        "SELECT lobby_player_slot FROM match_players
        WHERE match_id = ? AND deleted_at IS NULL ORDER BY lobby_player_slot",
    )
    .bind::<Text, _>(match_id)
    .load::<Slot>(timing::named(connection, "participant_slots"))?;
    let mut slots = players
        .iter()
        .map(|player| i64::from(player.lobby_player_slot.0))
        .collect::<Vec<_>>();
    slots.sort_unstable();
    if slots.windows(2).any(|pair| pair[0] == pair[1])
        || (!stored.is_empty() && stored.iter().map(|row| row.lobby_player_slot).ne(slots))
    {
        return Err(DatabaseError::InvalidData);
    }
    Ok(())
}

fn write_metadata(
    connection: &mut SqliteConnection,
    record: &MatchRecord,
    valve_id: MatchId,
    saved_at: i64,
) -> Result<String> {
    let tick_count = record
        .replay_tick_count
        .map(i64::try_from)
        .transpose()
        .map_err(|_| DatabaseError::InvalidData)?;
    let row = sql_query(
        "INSERT INTO matches (id, valve_match_id, game_version, map_name, server_name,
            build_number, patch_version, demo_version, replay_tick_count, first_tick,
            victory_tick, tick_interval_seconds, duration_ms, winner, sample_interval_seconds,
            created_at, updated_at, started_at, data_revision)
        VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?16, ?17, ?18)
        ON CONFLICT(valve_match_id) DO UPDATE SET
            data_revision = excluded.data_revision, started_at = COALESCE(matches.started_at, excluded.started_at),
            map_name = excluded.map_name, server_name = excluded.server_name,
            build_number = excluded.build_number, patch_version = excluded.patch_version,
            demo_version = excluded.demo_version, replay_tick_count = excluded.replay_tick_count,
            first_tick = excluded.first_tick, victory_tick = excluded.victory_tick,
            tick_interval_seconds = excluded.tick_interval_seconds, duration_ms = excluded.duration_ms,
            winner = COALESCE(excluded.winner, matches.winner), sample_interval_seconds = excluded.sample_interval_seconds,
            updated_at = excluded.updated_at, deleted_at = NULL
        WHERE matches.game_version = excluded.game_version AND matches.data_revision <= excluded.data_revision
          AND (matches.started_at IS NULL OR excluded.started_at IS NULL OR matches.started_at = excluded.started_at)
          AND (matches.winner IS NULL OR excluded.winner IS NULL OR matches.winner = excluded.winner)
        RETURNING id")
        .bind::<Text,_>(new_id())
        .bind::<Text,_>(valve_id.0.to_string())
        .bind::<BigInt,_>(i64::from(record.game_version.0))
        .bind::<Nullable<Text>,_>(record.map.name())
        .bind::<Nullable<Text>,_>(&record.server_name)
        .bind::<Nullable<Integer>,_>(record.build_number)
        .bind::<Nullable<Integer>,_>(record.patch_version)
        .bind::<Nullable<Text>,_>(&record.demo_version)
        .bind::<Nullable<BigInt>,_>(tick_count)
        .bind::<BigInt,_>(i64::from(record.first_tick.0))
        .bind::<BigInt,_>(i64::from(record.victory_tick.0))
        .bind::<Float,_>(record.tick_interval_seconds)
        .bind::<BigInt,_>(signed(record.duration_ms)?)
        .bind::<Nullable<BigInt>,_>(record.winner.map(|winner| i64::from(winner.team().0)))
        .bind::<BigInt,_>(i64::from(HISTORY_INTERVAL_SECONDS))
        .bind::<BigInt,_>(saved_at)
        .bind::<Nullable<BigInt>,_>(record.started_at)
        .bind::<BigInt,_>(MATCH_DATA_REVISION)
        .get_result::<Identity>(timing::named(connection, "save_match")).optional()?;
    row.map(|row| row.id).ok_or(DatabaseError::InvalidData)
}

fn identify(connection: &mut SqliteConnection, steam_id: SteamId, saved_at: i64) -> Result<String> {
    let row = sql_query(
        "INSERT INTO players (id, steam_id, created_at, updated_at)
        VALUES (?1, ?2, ?3, ?3) ON CONFLICT(steam_id) DO UPDATE SET
            updated_at = excluded.updated_at, deleted_at = NULL RETURNING id",
    )
    .bind::<Text, _>(new_id())
    .bind::<Text, _>(steam_id.0.to_string())
    .bind::<BigInt, _>(saved_at)
    .get_result::<Identity>(timing::named(connection, "save_player"))?;
    Ok(row.id)
}

fn write_player(
    connection: &mut SqliteConnection,
    match_id: &str,
    player: &PlayerRecord,
    saved_at: i64,
) -> Result<String> {
    let player_id = player
        .steam_id
        .map(|steam_id| identify(connection, steam_id, saved_at))
        .transpose()?;
    let participant = sql_query(
        "INSERT INTO match_players (id, match_id, player_id, lobby_player_slot, team, hero_id,
            original_lane, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8)
         ON CONFLICT(match_id, lobby_player_slot) DO UPDATE SET
            player_id = excluded.player_id, team = excluded.team, hero_id = excluded.hero_id,
            original_lane = excluded.original_lane, updated_at = excluded.updated_at, deleted_at = NULL
         WHERE match_players.team = excluded.team
           AND (match_players.player_id IS NULL OR match_players.player_id = excluded.player_id)
           AND (match_players.hero_id IS NULL OR match_players.hero_id = excluded.hero_id)
         RETURNING id")
        .bind::<Text,_>(new_id())
        .bind::<Text,_>(match_id)
        .bind::<Nullable<Text>,_>(&player_id)
        .bind::<BigInt,_>(i64::from(player.lobby_player_slot.0))
        .bind::<BigInt,_>(i64::from(player.team.team().0))
        .bind::<Nullable<BigInt>,_>(player.hero_id.map(|hero| i64::from(hero.0)))
        .bind::<Nullable<Integer>,_>(player.original_lane.map(|lane| i32::from(lane.0)))
        .bind::<BigInt,_>(saved_at)
        .get_result::<Identity>(timing::named(connection, "save_participant")).optional()?.ok_or(DatabaseError::InvalidData)?.id;
    if player.names.is_empty() {
        return Ok(participant);
    }
    sql_query("DELETE FROM player_names WHERE match_player_id = ?")
        .bind::<Text, _>(&participant)
        .execute(timing::named(connection, "clear_names"))?;
    for name in &player.names {
        sql_query(
            "INSERT INTO player_names (id, match_player_id, tick, name, created_at, updated_at)
            VALUES (?1, ?2, ?3, ?4, ?5, ?5)",
        )
        .bind::<Text, _>(new_id())
        .bind::<Text, _>(&participant)
        .bind::<BigInt, _>(i64::from(name.tick.0))
        .bind::<Text, _>(&name.name)
        .bind::<BigInt, _>(saved_at)
        .execute(timing::named(connection, "insert_name"))?;
    }
    Ok(participant)
}
