use std::env::consts::OS;
use std::io::ErrorKind;
use std::path::Path;

use diesel::sql_types::{BigInt, Binary, Nullable, Text};
use diesel::{QueryableByName, RunQueryDsl as _, SqliteConnection, sql_query};

use super::connection::{FILE_NAME, PRE_UPGRADE};
use super::replays::{RECORDINGS, Recording};
use super::{DatabaseError, Result, timing};

pub(crate) const REPLAY_BATCH: usize = 256;

pub(crate) struct LibrarySummary {
    pub(crate) matches: u64,
    pub(crate) oldest_match_id: Option<String>,
    pub(crate) oldest_revision: Option<i64>,
}

#[derive(QueryableByName)]
struct SummaryRow {
    #[diesel(sql_type = BigInt)]
    match_count: i64,
    #[diesel(sql_type = Nullable<Text>)]
    oldest_match_id: Option<String>,
    #[diesel(sql_type = Nullable<BigInt>)]
    oldest_revision: Option<i64>,
}

pub(crate) fn library_summary(
    connection: &mut SqliteConnection,
    profile: &str,
) -> Result<LibrarySummary> {
    let row = sql_query(
        "WITH saved AS NOT MATERIALIZED (
             SELECT m.id, m.valve_match_id, m.started_at, m.data_revision
             FROM profile_matches pm
             JOIN profiles p ON p.id = pm.profile_id AND p.deleted_at IS NULL
             JOIN matches m ON m.id = pm.match_id AND m.deleted_at IS NULL
             WHERE pm.profile_id = ? AND pm.deleted_at IS NULL
         )
         SELECT COUNT(*) AS match_count, MIN(data_revision) AS oldest_revision,
             (SELECT valve_match_id FROM saved WHERE started_at IS NOT NULL
              ORDER BY started_at, id LIMIT 1) AS oldest_match_id
         FROM saved",
    )
    .bind::<Text, _>(profile)
    .get_result::<SummaryRow>(timing::named(connection, "library_summary"))?;
    Ok(LibrarySummary {
        matches: u64::try_from(row.match_count).map_err(|_| DatabaseError::InvalidData)?,
        oldest_match_id: row.oldest_match_id,
        oldest_revision: row.oldest_revision,
    })
}

pub(crate) fn replays(
    connection: &mut SqliteConnection,
    profile: &str,
    after_key: &[u8],
) -> Result<Vec<Recording>> {
    Ok(sql_query(format!(
        "{RECORDINGS} AND r.path_key > ? ORDER BY r.path_key LIMIT ?"
    ))
    .bind::<Text, _>(profile)
    .bind::<Text, _>(OS)
    .bind::<Binary, _>(after_key)
    .bind::<BigInt, _>(i64::try_from(REPLAY_BATCH).map_err(|_| DatabaseError::InvalidData)?)
    .load(timing::named(connection, "replay_storage_batch"))?)
}

pub(crate) fn database_and_backup_sizes(root: &Path) -> Result<(u64, u64)> {
    let mut bytes = root
        .join(FILE_NAME)
        .metadata()
        .map_err(|_| DatabaseError::Directory)?
        .len();
    for suffix in ["-wal", "-shm", "-journal"] {
        bytes = bytes.saturating_add(optional_size(&root.join(format!("{FILE_NAME}{suffix}")))?);
    }
    Ok((bytes, optional_size(&root.join(PRE_UPGRADE))?))
}

fn optional_size(path: &Path) -> Result<u64> {
    match path.symlink_metadata() {
        Ok(metadata) if metadata.is_file() => Ok(metadata.len()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(0),
        _ => Err(DatabaseError::Directory),
    }
}

#[cfg(test)]
mod tests {
    use std::env::consts::OS;
    use std::fs;
    use std::sync::atomic::AtomicBool;

    use diesel::sql_types::Text;
    use diesel::{RunQueryDsl as _, sql_query};
    use soular_analysis::MatchId;
    use soular_test_support::TestResult;

    use super::{
        FILE_NAME, PRE_UPGRADE, REPLAY_BATCH, database_and_backup_sizes, library_summary, replays,
    };
    use crate::database::{
        Database, DatabaseError, history, preferences, watched::files::register,
    };
    use crate::library::model::ReplayFile;
    use crate::storage::{
        disk_usage,
        tests::{flush, install_temporary},
    };
    use crate::test_support::test_context;

    #[test]
    fn library_summary_uses_match_dates_and_includes_undated_games_in_revision_checks() -> TestResult
    {
        let root = tempfile::tempdir()?;
        let mut database = Database::open(root.path())?;
        let connection = &mut database.connection;
        let (profile, _) = preferences::load(connection)?;
        let empty = library_summary(connection, &profile)?;
        assert_eq!(empty.matches, 0);
        assert_eq!(empty.oldest_match_id, None);
        assert_eq!(empty.oldest_revision, None);

        let mut game = history::tests::game();
        game.started_at = None;
        history::store_match(connection, &profile, &game, MatchId(1), 1)?;
        sql_query("UPDATE matches SET data_revision = 1").execute(connection)?;
        let undated = library_summary(connection, &profile)?;
        assert_eq!(undated.matches, 1);
        assert_eq!(undated.oldest_match_id, None);
        assert_eq!(undated.oldest_revision, Some(1));

        game.started_at = Some(history::tests::match_start(2));
        history::store_match(connection, &profile, &game, MatchId(2), 2)?;
        game.started_at = Some(history::tests::match_start(0));
        history::store_match(connection, &profile, &game, MatchId(u64::MAX), 3)?;
        let saved = library_summary(connection, &profile)?;
        assert_eq!(saved.matches, 3);
        assert_eq!(saved.oldest_match_id, Some(u64::MAX.to_string()));
        assert_eq!(saved.oldest_revision, Some(1));
        Ok(())
    }

    #[test]
    fn library_summary_only_includes_visible_matches_for_the_requested_profile() -> TestResult {
        let root = tempfile::tempdir()?;
        let mut database = Database::open(root.path())?;
        let connection = &mut database.connection;
        let (profile, _) = preferences::load(connection)?;
        let game = history::tests::game();
        for id in 1..=3 {
            history::store_match(connection, &profile, &game, MatchId(id), 1)?;
        }
        assert_eq!(library_summary(connection, "other profile")?.matches, 0);
        sql_query(
            "UPDATE matches SET deleted_at = 2, data_revision = 1 WHERE valve_match_id = '1'",
        )
        .execute(connection)?;
        sql_query(
            "UPDATE profile_matches SET deleted_at = 2
             WHERE match_id = (SELECT id FROM matches WHERE valve_match_id = '2')",
        )
        .execute(connection)?;
        let saved = library_summary(connection, &profile)?;
        assert_eq!(saved.matches, 1);
        assert_eq!(saved.oldest_match_id.as_deref(), Some("3"));
        assert_eq!(saved.oldest_revision, Some(history::MATCH_DATA_REVISION));
        sql_query("UPDATE profiles SET deleted_at = 3").execute(connection)?;
        assert_eq!(library_summary(connection, &profile)?.matches, 0);
        Ok(())
    }

    #[test]
    fn database_size_includes_live_sidecars_and_only_the_managed_backup() -> TestResult {
        let directory = tempfile::tempdir()?;
        let root = directory.path();
        assert_eq!(
            database_and_backup_sizes(root),
            Err(DatabaseError::Directory)
        );
        fs::write(root.join(FILE_NAME), [0; 64])?;
        fs::write(root.join("export.sqlite3"), [0; 256])?;
        assert_eq!(database_and_backup_sizes(root)?, (64, 0));
        fs::write(root.join(format!("{FILE_NAME}-wal")), [0; 32])?;
        fs::write(root.join(format!("{FILE_NAME}-shm")), [0; 16])?;
        fs::write(root.join(PRE_UPGRADE), [0; 128])?;
        assert_eq!(database_and_backup_sizes(root)?, (112, 128));
        Ok(())
    }

    #[test]
    fn disk_usage_counts_copies_once_per_location_and_excludes_missing_or_replaced_files()
    -> TestResult {
        let root = tempfile::tempdir()?;
        let mut database = Database::open(root.path())?;
        let connection = &mut database.connection;
        let (profile, _) = preferences::load(connection)?;
        let game = history::tests::game();
        let id = history::store_match(
            connection,
            &profile,
            &game,
            game.match_id.ok_or("no match id")?,
            1,
        )?;
        for name in ["original.dem", "copy.dem", "missing.dem", "replaced.dem"] {
            let path = root.path().join(name);
            fs::write(&path, [1; 36])?;
            let file = ReplayFile::read(path.canonicalize()?)
                .ok_or("no replay metadata")?
                .hashed(&AtomicBool::new(false))?
                .ok_or("no digest")?;
            register(connection, &profile, None, &file, Some(&id), 1)?;
            register(connection, &profile, None, &file, Some(&id), 2)?;
        }
        fs::remove_file(root.path().join("missing.dem"))?;
        fs::write(root.path().join("replaced.dem"), [0; 72])?;
        drop(database);
        let mut cx = test_context();
        install_temporary(&mut cx, root.path())?;
        let reading = cx.read(disk_usage);
        let (send, result) = async_channel::bounded(1);
        cx.update(|app| {
            app.spawn(async move |_| {
                let _ = send.try_send(reading.await);
            })
        })
        .detach();
        flush(&mut cx)?;
        let usage = result.try_recv()??;
        assert_eq!(usage.replay_bytes, 72);
        assert_eq!(
            usage.database_bytes,
            root.path().join(FILE_NAME).metadata()?.len()
        );
        cx.quit();
        Ok(())
    }

    #[test]
    fn storage_pages_only_include_linked_active_replays_on_this_platform() -> TestResult {
        let root = tempfile::tempdir()?;
        let mut database = Database::open(root.path())?;
        let connection = &mut database.connection;
        let (profile, _) = preferences::load(connection)?;
        let game = history::tests::game();
        let id = history::store_match(
            connection,
            &profile,
            &game,
            game.match_id.ok_or("no match id")?,
            1,
        )?;
        connection.immediate_transaction(|connection| -> crate::database::Result<()> {
            for index in 0..REPLAY_BATCH + 5 {
                let mut path_key = vec![0; 32];
                path_key[..8].copy_from_slice(
                    &u64::try_from(index)
                        .map_err(|_| DatabaseError::InvalidData)?
                        .to_be_bytes(),
                );
                let file = ReplayFile {
                    path: format!("{index}.dem").into(),
                    path_key,
                    sha256: Some([1; 32]),
                    size_bytes: 18,
                    modified_ns: 1,
                };
                register(connection, &profile, None, &file, Some(&id), 1)?;
            }
            Ok(())
        })?;
        sql_query("UPDATE replays SET platform = ? WHERE path = '0.dem'")
            .bind::<Text, _>(if OS == "windows" { "linux" } else { "windows" })
            .execute(connection)?;
        sql_query("UPDATE replays SET deleted_at = 2 WHERE path = '1.dem'").execute(connection)?;
        sql_query("UPDATE replays SET sha256 = NULL WHERE path = '2.dem'").execute(connection)?;
        sql_query("UPDATE replays SET match_id = NULL WHERE path = '3.dem'").execute(connection)?;
        let batch = replays(connection, &profile, &[])?;
        assert_eq!(batch.len(), REPLAY_BATCH);
        assert_eq!(batch[0].path, "4.dem");
        let tail = replays(connection, &profile, &batch[REPLAY_BATCH - 1].path_key)?;
        assert_eq!(tail.len(), 1);
        assert_eq!(tail[0].path, format!("{}.dem", REPLAY_BATCH + 4));
        assert!(replays(connection, &profile, &tail[0].path_key)?.is_empty());
        assert!(replays(connection, "other profile", &[])?.is_empty());
        sql_query("UPDATE profile_matches SET deleted_at = 2").execute(connection)?;
        assert!(replays(connection, &profile, &[])?.is_empty());
        Ok(())
    }
}
