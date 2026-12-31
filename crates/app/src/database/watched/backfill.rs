#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::env::consts::OS;
use std::path::Path;

use diesel::connection::DefaultLoadingMode;
use diesel::sql_types::{BigInt, Integer, Nullable, Text};
use diesel::{
    OptionalExtension as _, QueryableByName, RunQueryDsl as _, SqliteConnection, sql_query,
};

use super::Directory;
use crate::database::{DatabaseError, Result, history, now_ms, replays::Recording, timing};
use crate::library::model::{MatchRecord, ReplayFile};

const STALE: &str = "FROM matches m
    JOIN profile_matches pm ON pm.match_id = m.id AND pm.profile_id = ?1 AND pm.deleted_at IS NULL
    JOIN profiles p ON p.id = pm.profile_id AND p.deleted_at IS NULL
    JOIN application_settings a ON a.active_profile_id = p.id AND a.deleted_at IS NULL
    JOIN profile_settings s ON s.profile_id = p.id AND s.deleted_at IS NULL
    JOIN replays r ON r.match_id = m.id AND r.profile_id = p.id AND r.platform = ?2
        AND r.deleted_at IS NULL AND r.path IS NOT NULL AND r.sha256 IS NOT NULL
        AND (r.directory_id IS NULL OR r.last_opened_at IS NOT NULL OR EXISTS (
            SELECT 1 FROM watched_directories d
            WHERE d.id = r.directory_id AND d.profile_id = p.id AND d.platform = r.platform
                AND d.deleted_at IS NULL AND (NOT d.automatic OR s.discover_replays)))
    WHERE m.deleted_at IS NULL AND m.data_revision < ?3";

pub(crate) struct StaleMatch {
    pub(crate) files: Vec<Recording>,
}

#[derive(QueryableByName)]
struct Candidate {
    #[diesel(sql_type = Nullable<Text>)]
    watch_id: Option<String>,
    #[diesel(embed)]
    file: Recording,
}

#[derive(QueryableByName)]
struct Target {
    #[diesel(embed)]
    file: Recording,
    #[diesel(sql_type = Text)]
    valve_match_id: String,
    #[diesel(sql_type = BigInt)]
    game_version: i64,
    #[diesel(sql_type = Nullable<Integer>)]
    build_number: Option<i32>,
}

pub(crate) fn pending(
    connection: &mut SqliteConnection,
    profile: &str,
    directories: &[Directory],
) -> Result<Vec<StaleMatch>> {
    let roots = directories
        .iter()
        .map(|directory| (directory.id.as_str(), directory.path.as_path()))
        .collect::<HashMap<_, _>>();
    let rows = sql_query(format!(
        "SELECT CASE WHEN r.last_opened_at IS NULL THEN r.directory_id END AS watch_id, r.*
         {STALE} ORDER BY m.data_revision, m.id, r.last_opened_at DESC, r.updated_at DESC, r.id"
    ))
    .bind::<Text, _>(profile)
    .bind::<Text, _>(OS)
    .bind::<BigInt, _>(history::MATCH_DATA_REVISION)
    .load_iter::<Candidate, DefaultLoadingMode>(timing::named(connection, "stale_matches"))?;
    let mut games = Vec::<StaleMatch>::new();
    for row in rows {
        let Candidate { watch_id, file } = row?;
        if let Some(directory) = watch_id
            && roots
                .get(directory.as_str())
                .is_none_or(|root| Path::new(&file.path).parent() != Some(*root))
        {
            continue;
        }
        if let Some(game) = games.last_mut()
            && game
                .files
                .first()
                .is_some_and(|copy| copy.match_id == file.match_id)
        {
            game.files.push(file);
        } else {
            games.push(StaleMatch { files: vec![file] });
        }
    }
    Ok(games)
}

pub(crate) fn finish(
    connection: &mut SqliteConnection,
    profile: &str,
    file: &Recording,
    observed: &ReplayFile,
    record: &MatchRecord,
) -> Result<bool> {
    connection.immediate_transaction(|connection| {
        let target = sql_query(format!(
            "SELECT r.*, m.valve_match_id, m.game_version, m.build_number {STALE}
             AND m.id = ?4 AND r.id = ?5 AND s.save_match_history AND s.backfill_matches"
        ))
        .bind::<Text, _>(profile)
        .bind::<Text, _>(OS)
        .bind::<BigInt, _>(history::MATCH_DATA_REVISION)
        .bind::<Text, _>(&file.match_id)
        .bind::<Text, _>(&file.id)
        .get_result::<Target>(timing::named(connection, "check_backfill"))
        .optional()?;
        let Some(target) = target.filter(|target| target.file == *file) else {
            return Ok(false);
        };
        let id = record.match_id.ok_or(DatabaseError::InvalidData)?;
        if target.valve_match_id != id.0.to_string()
            || target.game_version != i64::from(record.game_version.0)
            || (target.build_number.is_some() && target.build_number != record.build_number)
            || observed.path != Path::new(&file.path)
            || observed.path_key != file.path_key
            || observed.size_bytes != file.size_bytes
            || observed
                .sha256
                .ok_or(DatabaseError::InvalidData)?
                .as_slice()
                != file.sha256
        {
            return Err(DatabaseError::InvalidData);
        }
        let now = now_ms()?;
        if history::store_match(connection, profile, record, id, now)? != file.match_id {
            return Err(DatabaseError::InvalidData);
        }
        if observed.modified_ns != file.modified_ns {
            sql_query("UPDATE replays SET modified_ns = ?, updated_at = ? WHERE id = ?")
                .bind::<BigInt, _>(observed.modified_ns)
                .bind::<BigInt, _>(now)
                .bind::<Text, _>(&file.id)
                .execute(timing::named(connection, "refresh_replay_timestamp"))?;
        }
        Ok(true)
    })
}
