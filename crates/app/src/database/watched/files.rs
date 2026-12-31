use std::env::consts::OS;
use std::path::Path;

use diesel::sql_types::{BigInt, Binary, Bool, Integer, Nullable, Text};
use diesel::{
    Connection as _, OptionalExtension as _, QueryableByName, RunQueryDsl as _, SqliteConnection,
    sql_query,
};

use crate::database::{DatabaseError, Result, history, new_id, now_ms, timing};
use crate::library::model::{MatchRecord, ReplayFile};

const RETRY_AFTER_MS: i64 = 15 * 60 * 1_000;

#[derive(Clone, Copy)]
pub(crate) enum Import<'a> {
    Analyzed(&'a MatchRecord),
    Linked(&'a str),
    Failed,
}

#[derive(QueryableByName)]
pub(crate) struct MatchSource {
    #[diesel(sql_type = Text)]
    pub(crate) valve_match_id: String,
    #[diesel(sql_type = BigInt)]
    pub(crate) game_version: i64,
    #[diesel(sql_type = Text)]
    pub(crate) match_id: String,
}

#[derive(Default)]
pub(crate) struct Pending {
    pub(crate) files: Vec<ReplayFile>,
    pub(crate) failed: usize,
}

#[derive(QueryableByName)]
struct OpeningPolicy {
    #[diesel(sql_type = Bool)]
    may_save: bool,
}

#[derive(QueryableByName)]
struct Identified {
    #[diesel(sql_type = Text)]
    id: String,
}

#[derive(QueryableByName)]
struct StaleMatch {
    #[diesel(sql_type = Text)]
    id: String,
    #[diesel(sql_type = BigInt)]
    game_version: i64,
    #[diesel(sql_type = Nullable<Integer>)]
    build_number: Option<i32>,
    #[diesel(sql_type = Bool)]
    should_backfill: bool,
}

#[derive(QueryableByName)]
struct KnownFile {
    #[diesel(sql_type = Bool)]
    has_failed: bool,
}

#[derive(QueryableByName)]
struct ActiveDirectory {
    #[diesel(sql_type = Text)]
    path: String,
}

pub(crate) fn pending(
    connection: &mut SqliteConnection,
    directory: &str,
    files: Vec<ReplayFile>,
) -> Result<Pending> {
    let now = now_ms()?;
    connection.transaction(|connection| {
        let mut pending = Pending::default();
        for file in files {
            match known(connection, directory, &file, now)? {
                None => pending.files.push(file),
                Some(entry) => pending.failed += usize::from(entry.has_failed),
            }
        }
        Ok(pending)
    })
}

pub(crate) fn identical(
    connection: &mut SqliteConnection,
    profile: &str,
    file: &ReplayFile,
) -> Result<Option<String>> {
    let digest = file.sha256.as_ref().ok_or(DatabaseError::InvalidData)?;
    Ok(sql_query(
        "SELECT r.match_id AS id FROM replays r
         JOIN matches m ON m.id = r.match_id AND m.deleted_at IS NULL
         JOIN profile_matches p ON p.match_id = m.id AND p.profile_id = r.profile_id AND p.deleted_at IS NULL
         WHERE r.profile_id = ? AND r.sha256 = ? AND r.size_bytes = ? AND r.match_id IS NOT NULL
           AND r.platform = ? AND r.deleted_at IS NULL
         LIMIT 1",
    )
    .bind::<Text, _>(profile)
    .bind::<Binary, _>(digest.as_slice())
    .bind::<BigInt, _>(file.size_bytes)
    .bind::<Text, _>(OS)
    .get_result::<Identified>(timing::named(connection, "identify_replay"))
    .optional()?.map(|row| row.id))
}

pub(crate) fn named_match(
    connection: &mut SqliteConnection,
    profile: &str,
    file: &ReplayFile,
) -> Result<Option<MatchSource>> {
    let path = file.path.with_extension("");
    let hint = if soular_replay_file::is_archive(&file.path) {
        path.file_stem()
    } else {
        path.file_name()
    }
    .and_then(|name| name.to_str())
    .and_then(|name| name.parse::<u64>().ok());

    let Some(id) = hint else {
        return Ok(None);
    };
    Ok(sql_query(
        "SELECT m.id AS match_id, m.valve_match_id, m.game_version FROM matches m
         JOIN profile_matches p ON p.match_id = m.id
         WHERE m.valve_match_id = ? AND p.profile_id = ? AND p.deleted_at IS NULL AND m.deleted_at IS NULL
           AND m.started_at IS NOT NULL",
    )
    .bind::<Text, _>(id.to_string())
    .bind::<Text, _>(profile)
    .get_result(timing::named(connection, "match_for_replay"))
    .optional()?)
}

pub(crate) fn finish(
    connection: &mut SqliteConnection,
    profile: &str,
    directory: &str,
    file: &ReplayFile,
    import: Import<'_>,
) -> Result<bool> {
    connection.immediate_transaction(|connection| {
        let now = now_ms()?;
        if !can_import(connection, profile, directory, file)?
            || known(connection, directory, file, now)?.is_some()
        {
            return Ok(false);
        }
        let match_id = match import {
            Import::Analyzed(record) => Some(store_import(connection, profile, record, now)?),
            Import::Linked(id) => Some(id.to_owned()),
            Import::Failed => None,
        };
        register(
            connection,
            profile,
            Some(directory),
            file,
            match_id.as_deref(),
            now,
        )?;
        Ok(match_id.is_some())
    })
}

pub(crate) fn save_opened(
    connection: &mut SqliteConnection,
    profile: &str,
    match_id: &str,
    file: &ReplayFile,
    opened_at: i64,
) -> Result<()> {
    let policy = sql_query(
        "SELECT EXISTS (
            SELECT 1 FROM profile_matches pm
            JOIN profile_settings s ON s.profile_id = pm.profile_id AND s.deleted_at IS NULL
            WHERE pm.profile_id = ?1 AND pm.match_id = ?2 AND pm.deleted_at IS NULL
              AND s.save_match_history
         ) AND NOT EXISTS (
            SELECT 1 FROM replays
            WHERE profile_id = ?1 AND match_id = ?2 AND platform = ?3
              AND last_opened_at > ?4 AND deleted_at IS NULL
         ) AND NOT EXISTS (
            SELECT 1 FROM replays
            WHERE profile_id = ?1 AND platform = ?3 AND path_key = ?5
              AND last_opened_at > ?4 AND deleted_at IS NULL
         ) AS may_save",
    )
    .bind::<Text, _>(profile)
    .bind::<Text, _>(match_id)
    .bind::<Text, _>(OS)
    .bind::<BigInt, _>(opened_at)
    .bind::<Binary, _>(&file.path_key)
    .get_result::<OpeningPolicy>(timing::named(connection, "check_replay_location"))?;
    if !policy.may_save {
        return Ok(());
    }
    register(connection, profile, None, file, Some(match_id), opened_at)?;
    sql_query(
        "DELETE FROM replays WHERE profile_id = ? AND platform = ? AND match_id = ?
         AND directory_id IS NULL AND path_key <> ?",
    )
    .bind::<Text, _>(profile)
    .bind::<Text, _>(OS)
    .bind::<Text, _>(match_id)
    .bind::<Binary, _>(&file.path_key)
    .execute(timing::named(connection, "replace_replay_location"))?;
    Ok(())
}

pub(in crate::database) fn register(
    connection: &mut SqliteConnection,
    profile: &str,
    directory: Option<&str>,
    file: &ReplayFile,
    match_id: Option<&str>,
    now: i64,
) -> Result<()> {
    let path = file.path.to_str().ok_or(DatabaseError::InvalidData)?;
    let sha = file.sha256.as_ref().ok_or(DatabaseError::InvalidData)?;
    sql_query(
        "INSERT INTO replays (id, profile_id, platform, directory_id, path, path_key, sha256,
            size_bytes, modified_ns, match_id, created_at, updated_at, last_opened_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?11, CASE WHEN ?4 IS NULL THEN ?11 END)
         ON CONFLICT(profile_id, platform, path_key) DO UPDATE SET
             directory_id = COALESCE(excluded.directory_id, replays.directory_id),
             path = excluded.path, sha256 = excluded.sha256,
             size_bytes = excluded.size_bytes, modified_ns = excluded.modified_ns,
             match_id = excluded.match_id, updated_at = excluded.updated_at, deleted_at = NULL,
             last_opened_at = CASE
                 WHEN excluded.last_opened_at IS NOT NULL THEN excluded.last_opened_at
                 WHEN replays.match_id = excluded.match_id AND replays.sha256 = excluded.sha256
                      AND replays.deleted_at IS NULL THEN replays.last_opened_at
             END",
    )
    .bind::<Text, _>(new_id())
    .bind::<Text, _>(profile)
    .bind::<Text, _>(OS)
    .bind::<Nullable<Text>, _>(directory)
    .bind::<Text, _>(path)
    .bind::<Binary, _>(&file.path_key)
    .bind::<Binary, _>(sha.as_slice())
    .bind::<BigInt, _>(file.size_bytes)
    .bind::<BigInt, _>(file.modified_ns)
    .bind::<Nullable<Text>, _>(match_id)
    .bind::<BigInt, _>(now)
    .execute(timing::named(connection, "register_replay"))?;
    Ok(())
}

fn store_import(
    connection: &mut SqliteConnection,
    profile: &str,
    record: &MatchRecord,
    now: i64,
) -> Result<String> {
    let id = record.match_id.ok_or(DatabaseError::InvalidData)?;
    let previous = sql_query(
        "SELECT m.id, m.game_version, m.build_number, s.backfill_matches AS should_backfill
         FROM matches m
         JOIN profile_matches pm ON pm.match_id = m.id AND pm.deleted_at IS NULL
         JOIN profile_settings s ON s.profile_id = pm.profile_id AND s.deleted_at IS NULL
         WHERE m.valve_match_id = ? AND pm.profile_id = ? AND m.deleted_at IS NULL
           AND m.data_revision < ?",
    )
    .bind::<Text, _>(id.0.to_string())
    .bind::<Text, _>(profile)
    .bind::<BigInt, _>(history::MATCH_DATA_REVISION)
    .get_result::<StaleMatch>(timing::named(connection, "import_revision"))
    .optional()?;
    if let Some(previous) = previous {
        if previous.game_version != i64::from(record.game_version.0)
            || (previous.build_number.is_some() && previous.build_number != record.build_number)
        {
            return Err(DatabaseError::InvalidData);
        }
        if !previous.should_backfill {
            return Ok(previous.id);
        }
    }
    history::store_match(connection, profile, record, id, now)
}

fn known(
    connection: &mut SqliteConnection,
    directory: &str,
    file: &ReplayFile,
    now: i64,
) -> Result<Option<KnownFile>> {
    Ok(sql_query(
        "SELECT match_id IS NULL AS has_failed FROM replays
            WHERE directory_id = ? AND path_key = ? AND deleted_at IS NULL AND sha256 IS NOT NULL
                AND size_bytes = ? AND modified_ns = ?
                AND (match_id IS NOT NULL OR (updated_at > ? AND updated_at <= ?))",
    )
    .bind::<Text, _>(directory)
    .bind::<Binary, _>(&file.path_key)
    .bind::<BigInt, _>(file.size_bytes)
    .bind::<BigInt, _>(file.modified_ns)
    .bind::<BigInt, _>(now - RETRY_AFTER_MS)
    .bind::<BigInt, _>(now)
    .get_result::<KnownFile>(timing::named(connection, "known_replay"))
    .optional()?)
}

fn can_import(
    connection: &mut SqliteConnection,
    profile: &str,
    directory: &str,
    file: &ReplayFile,
) -> Result<bool> {
    let active = sql_query(
        "SELECT d.path FROM watched_directories d
         JOIN profiles p ON p.id = d.profile_id AND p.deleted_at IS NULL
         JOIN application_settings a ON a.active_profile_id = p.id AND a.deleted_at IS NULL
         JOIN profile_settings s ON s.profile_id = p.id AND s.deleted_at IS NULL
         WHERE d.id = ? AND d.profile_id = ? AND d.platform = ? AND d.deleted_at IS NULL
            AND s.save_match_history AND s.process_directories
            AND (NOT d.automatic OR s.discover_replays)",
    )
    .bind::<Text, _>(directory)
    .bind::<Text, _>(profile)
    .bind::<Text, _>(OS)
    .get_result::<ActiveDirectory>(timing::named(connection, "active_directory"))
    .optional()?;
    Ok(active.is_some_and(|root| {
        file.path.parent() == Some(Path::new(&root.path)) && file.path.file_name().is_some()
    }))
}
