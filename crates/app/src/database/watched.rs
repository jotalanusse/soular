pub(crate) mod backfill;
pub(crate) mod files;
#[cfg(test)]
mod tests;

use std::env::consts::OS;
use std::path::{Path, PathBuf};

use diesel::prelude::*;
use diesel::sql_types::{Binary, Bool, Text};
use sha2::{Digest as _, Sha256};

use super::preferences::schema::profile_settings as settings;
use super::{DatabaseError, Result, new_id, now_ms, timing};

#[derive(Clone)]
pub(crate) struct Directory {
    pub(crate) id: String,
    pub(crate) path: PathBuf,
    pub(crate) is_automatic: bool,
}

pub(crate) enum Change {
    Add(PathBuf),
    Remove(String),
    Discover(bool),
}

#[derive(QueryableByName)]
struct DirectoryRow {
    #[diesel(sql_type = Text)]
    id: String,
    #[diesel(sql_type = Text)]
    path: String,
    #[diesel(sql_type = Bool)]
    is_automatic: bool,
}

#[derive(Clone, Copy)]
enum Origin {
    Automatic,
    Manual,
}

pub(crate) fn should_discover(connection: &mut SqliteConnection, profile: &str) -> Result<bool> {
    Ok(settings::table
        .filter(settings::profile_id.eq(profile))
        .filter(settings::deleted_at.is_null())
        .select(settings::discover_replays)
        .first(timing::named(connection, "directory_discovery"))?)
}

pub(crate) fn directories(
    connection: &mut SqliteConnection,
    profile: &str,
    discovered: &[PathBuf],
) -> Result<Vec<Directory>> {
    let mut directories = registered(connection, profile)?;
    let missing = discovered
        .iter()
        .filter(|&path| !directories.iter().any(|directory| directory.path == *path))
        .collect::<Vec<_>>();
    if !missing.is_empty() {
        let time = now_ms()?;
        connection.transaction::<_, DatabaseError, _>(|connection| {
            for path in missing {
                register(connection, profile, path, Origin::Automatic, time)?;
            }
            Ok(())
        })?;
        directories = registered(connection, profile)?;
    }
    directories.retain_mut(|directory| {
        if discovered.contains(&directory.path) {
            directory.is_automatic = true;
            true
        } else {
            !directory.is_automatic
        }
    });
    Ok(directories)
}

pub(crate) fn change(
    connection: &mut SqliteConnection,
    profile: &str,
    change: Change,
) -> Result<()> {
    use diesel::sql_types::BigInt;

    let time = now_ms()?;
    match change {
        Change::Discover(enabled) => {
            let settings = settings::table
                .filter(settings::profile_id.eq(profile))
                .filter(settings::deleted_at.is_null());
            diesel::update(settings)
                .set((
                    settings::discover_replays.eq(enabled),
                    settings::updated_at.eq(time),
                ))
                .execute(timing::named(connection, "set_discovery"))?;
        }
        Change::Add(path) => register(connection, profile, &path, Origin::Manual, time)?,
        Change::Remove(id) => {
            let removed = diesel::sql_query(
                "UPDATE watched_directories SET path = NULL, deleted_at = ?1, updated_at = ?1
                 WHERE profile_id = ?2 AND platform = ?3 AND id = ?4 AND NOT automatic AND deleted_at IS NULL",
            )
            .bind::<BigInt, _>(time)
            .bind::<Text, _>(profile)
            .bind::<Text, _>(OS)
            .bind::<Text, _>(&id)
            .execute(timing::named(connection, "remove_directory"))?;
            if removed == 1 {
                diesel::sql_query(
                    "UPDATE replays SET directory_id = NULL, updated_at = ?
                     WHERE directory_id = ? AND last_opened_at IS NOT NULL",
                )
                .bind::<BigInt, _>(time)
                .bind::<Text, _>(&id)
                .execute(timing::named(connection, "retain_opened_replays"))?;
                diesel::sql_query("DELETE FROM replays WHERE directory_id = ?")
                    .bind::<Text, _>(id)
                    .execute(timing::named(connection, "unlink_replays"))?;
            }
        }
    }
    Ok(())
}

fn registered(connection: &mut SqliteConnection, profile: &str) -> Result<Vec<Directory>> {
    let entries = diesel::sql_query(
        "SELECT id, path, automatic AS is_automatic FROM watched_directories
         WHERE profile_id = ? AND platform = ? AND deleted_at IS NULL ORDER BY path",
    )
    .bind::<Text, _>(profile)
    .bind::<Text, _>(OS)
    .load::<DirectoryRow>(timing::named(connection, "watched_directories"))?;
    entries
        .into_iter()
        .map(|entry| {
            let path = PathBuf::from(entry.path);
            if !path.is_absolute() || path.parent().is_none() {
                return Err(DatabaseError::InvalidData);
            }
            Ok(Directory {
                id: entry.id,
                path,
                is_automatic: entry.is_automatic,
            })
        })
        .collect()
}

fn register(
    connection: &mut SqliteConnection,
    profile: &str,
    path: &Path,
    origin: Origin,
    time: i64,
) -> Result<()> {
    use diesel::sql_types::BigInt;

    let path = path.to_str().ok_or(DatabaseError::InvalidData)?;
    diesel::sql_query(
        "INSERT INTO watched_directories
            (id, profile_id, platform, path, path_key, automatic, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)
         ON CONFLICT(profile_id, platform, path_key) DO UPDATE SET
             path = excluded.path, automatic = excluded.automatic,
             deleted_at = NULL, updated_at = excluded.updated_at
         WHERE watched_directories.deleted_at IS NOT NULL
            OR (watched_directories.automatic AND NOT excluded.automatic)",
    )
    .bind::<Text, _>(new_id())
    .bind::<Text, _>(profile)
    .bind::<Text, _>(OS)
    .bind::<Text, _>(path)
    .bind::<Binary, _>(Sha256::digest(path.as_bytes()).as_slice())
    .bind::<Bool, _>(matches!(origin, Origin::Automatic))
    .bind::<BigInt, _>(time)
    .execute(timing::named(connection, "register_directory"))?;
    Ok(())
}
