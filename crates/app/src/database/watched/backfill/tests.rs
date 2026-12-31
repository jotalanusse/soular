use std::env::consts::OS;
use std::path::Path;

use diesel::sql_types::Text;
use diesel::{RunQueryDsl as _, SqliteConnection, sql_query};
use soular_analysis::MatchId;
use soular_test_support::{TemporaryDirectory, TestResult};

use super::{finish, pending};
use crate::database::watched::{self, Change, files};
use crate::database::{
    Database, DatabaseError, history,
    history::tests::game,
    new_id, preferences,
    replays::{self, Recording},
};
use crate::library::model::{MatchRecord, ReplayFile};

fn file(root: &Path, key: u8) -> ReplayFile {
    ReplayFile {
        path: root.join(format!("{key}.dem")),
        path_key: vec![key; 32],
        sha256: Some([9; 32]),
        size_bytes: 512,
        modified_ns: 10,
    }
}

fn stale_opening(
    connection: &mut SqliteConnection,
    profile: &str,
    file: &ReplayFile,
) -> TestResult<Recording> {
    let id =
        history::record(connection, profile, &game(), &new_id(), 20)?.ok_or("missing match")?;
    files::save_opened(connection, profile, &id, file, 20)?;
    assert!(pending(connection, profile, &[])?.is_empty());
    sql_query("UPDATE matches SET data_revision = 1").execute(connection)?;
    Ok(replays::for_match(connection, profile, &id)?
        .pop()
        .ok_or("missing recording")?)
}

#[test]
fn pending_groups_eligible_copies_by_match_in_preferred_order() -> TestResult {
    let root = TemporaryDirectory::new("backfill-locations")?;
    let mut database = Database::open(root.path())?;
    let db = &mut database.connection;
    let (profile, _) = preferences::load(db)?;
    let opened = file(root.path(), 1);
    let recording = stale_opening(db, &profile, &opened)?;
    let path = root.path().join("watched");
    let directories = watched::directories(db, &profile, std::slice::from_ref(&path))?;
    let directory = &directories[0].id;
    for key in 2..=4 {
        files::register(
            db,
            &profile,
            Some(directory),
            &file(&path, key),
            Some(&recording.match_id),
            i64::from(key) + 100,
        )?;
    }
    sql_query("UPDATE replays SET platform = ? WHERE updated_at = 104")
        .bind::<Text, _>(if OS == "windows" { "linux" } else { "windows" })
        .execute(db)?;
    let visible = pending(db, &profile, &directories)?;
    assert_eq!(visible.len(), 1);
    let copies = &visible[0].files;
    assert_eq!(copies.len(), 3);
    assert!(copies[0] == recording);
    assert_eq!(copies[1].path_key, vec![3; 32]);
    assert_eq!(copies[2].path_key, vec![2; 32]);

    let hidden = pending(db, &profile, &[])?;
    assert_eq!(hidden[0].files.len(), 1);
    assert!(hidden[0].files[0] == recording);
    watched::change(db, &profile, Change::Discover(false))?;
    let paused = pending(db, &profile, &directories)?;
    assert_eq!(paused[0].files.len(), 1);
    assert!(!finish(db, &profile, &copies[1], &file(&path, 3), &game())?);
    sql_query("UPDATE replays SET sha256 = NULL WHERE directory_id IS NULL").execute(db)?;
    assert!(pending(db, &profile, &directories)?.is_empty());
    watched::change(db, &profile, Change::Discover(true))?;
    assert!(pending(db, &profile, &[])?.is_empty());
    let restored = pending(db, &profile, &directories)?;
    assert_eq!(restored.len(), 1);
    assert!(restored[0].files == copies[1..]);
    assert!(pending(db, "other profile", &directories)?.is_empty());
    sql_query("UPDATE profile_matches SET deleted_at = 40").execute(db)?;
    assert!(pending(db, &profile, &directories)?.is_empty());
    Ok(())
}

#[test]
fn a_stale_match_enters_the_queue_when_a_recording_is_linked() -> TestResult {
    let root = TemporaryDirectory::new("backfill-unlinked")?;
    let mut database = Database::open(root.path())?;
    let db = &mut database.connection;
    let (profile, _) = preferences::load(db)?;
    let mut unlinked = game();
    unlinked.match_id = Some(MatchId(456));
    let id = history::record(db, &profile, &unlinked, &new_id(), 30)?.ok_or("missing match")?;
    sql_query("UPDATE matches SET data_revision = 1").execute(db)?;
    assert!(pending(db, &profile, &[])?.is_empty());

    files::save_opened(db, &profile, &id, &file(root.path(), 1), 40)?;
    let jobs = pending(db, &profile, &[])?;
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].files.len(), 1);
    assert_eq!(jobs[0].files[0].match_id, id);
    Ok(())
}

#[test]
fn a_watched_import_stamps_the_revision_but_a_link_alone_does_not() -> TestResult {
    let root = TemporaryDirectory::new("backfill-watch-import")?;
    let mut database = Database::open(root.path())?;
    let db = &mut database.connection;
    let (profile, _) = preferences::load(db)?;
    let directories = watched::directories(db, &profile, &[root.path().to_owned()])?;
    let directory = &directories[0].id;
    let original = file(root.path(), 1);
    assert!(files::finish(
        db,
        &profile,
        directory,
        &original,
        files::Import::Analyzed(&game()),
    )?);
    assert!(pending(db, &profile, &directories)?.is_empty());
    let id = files::identical(db, &profile, &original)?.ok_or("missing saved recording")?;
    sql_query("UPDATE matches SET data_revision = 1").execute(db)?;
    assert!(files::finish(
        db,
        &profile,
        directory,
        &file(root.path(), 2),
        files::Import::Linked(&id),
    )?);
    assert_eq!(pending(db, &profile, &directories)?[0].files.len(), 2);
    files::save_opened(db, &profile, &id, &original, 42)?;
    watched::change(db, &profile, Change::Discover(false))?;
    let opened = pending(db, &profile, &[])?;
    assert_eq!(opened[0].files.len(), 1);
    assert_eq!(opened[0].files[0].path_key, original.path_key);
    Ok(())
}

#[test]
fn replacement_requires_the_original_identity_and_current_permissions_and_link() -> TestResult {
    let root = TemporaryDirectory::new("backfill-guards")?;
    let mut database = Database::open(root.path())?;
    let db = &mut database.connection;
    let (profile, _) = preferences::load(db)?;
    let observed = file(root.path(), 1);
    let saved = stale_opening(db, &profile, &observed)?;
    let invalid = Err(DatabaseError::InvalidData);
    let mut wrong = game();
    wrong.match_id = Some(MatchId(456));
    assert_eq!(finish(db, &profile, &saved, &observed, &wrong), invalid);
    wrong = game();
    wrong.game_version.0 += 1;
    assert_eq!(finish(db, &profile, &saved, &observed, &wrong), invalid);
    wrong = game();
    wrong.build_number = Some(999);
    assert_eq!(finish(db, &profile, &saved, &observed, &wrong), invalid);
    let mut rewritten = observed.clone();
    rewritten.sha256 = Some([0; 32]);
    assert_eq!(finish(db, &profile, &saved, &rewritten, &game()), invalid);
    assert_eq!(
        finish(db, &profile, &saved, &file(root.path(), 2), &game()),
        invalid
    );
    for setting in ["save_match_history", "backfill_matches"] {
        sql_query(format!("UPDATE profile_settings SET {setting} = 0")).execute(db)?;
        assert!(!finish(db, &profile, &saved, &observed, &game())?);
        sql_query(format!("UPDATE profile_settings SET {setting} = 1")).execute(db)?;
    }
    assert!(!finish(db, "other profile", &saved, &observed, &game())?);
    sql_query("UPDATE replays SET modified_ns = 99").execute(db)?;
    assert!(!finish(db, &profile, &saved, &observed, &game())?);
    assert_eq!(pending(db, &profile, &[])?.len(), 1);
    assert_eq!(history::usage(db, &profile)?.match_count, 1);
    Ok(())
}

#[test]
fn a_reappearing_copy_updates_readings_and_timestamp_together_without_an_opening() -> TestResult {
    let root = TemporaryDirectory::new("backfill-transaction")?;
    let mut database = Database::open(root.path())?;
    let db = &mut database.connection;
    let (profile, _) = preferences::load(db)?;
    let mut observed = file(root.path(), 1);
    let saved = stale_opening(db, &profile, &observed)?;
    let original = history::saved_history(db, &profile, &saved.match_id)?;
    let mut replay = game();
    replay.started_at = None;
    replay.players[0].values.is_alive = Some(false);
    replay.players[0].samples[0].values.is_alive = Some(true);
    observed.modified_ns += 1;
    sql_query("UPDATE profile_settings SET process_directories = 0").execute(db)?;
    sql_query(
        "CREATE TEMP TRIGGER interrupt_refresh BEFORE UPDATE OF modified_ns ON replays
         BEGIN SELECT RAISE(ABORT, 'interrupted'); END",
    )
    .execute(db)?;
    assert!(finish(db, &profile, &saved, &observed, &replay).is_err());
    assert!(history::saved_history(db, &profile, &saved.match_id)? == original);
    assert!(pending(db, &profile, &[])?[0].files[0] == saved);
    sql_query("DROP TRIGGER interrupt_refresh").execute(db)?;
    assert!(finish(db, &profile, &saved, &observed, &replay)?);
    let refreshed = replays::for_match(db, &profile, &saved.match_id)?
        .pop()
        .ok_or("missing refreshed file")?;
    assert_eq!(refreshed.modified_ns, observed.modified_ns);
    assert_eq!(refreshed.id, saved.id);
    assert!(!finish(db, &profile, &refreshed, &observed, &game())?);
    assert!(pending(db, &profile, &[])?.is_empty());
    let values = &history::saved_history(db, &profile, &saved.match_id)?.players[0].samples;
    assert_eq!(values[0].values.is_alive, Some(true));
    assert_eq!(values[1].values.is_alive, Some(false));
    let games = history::matches(db, &profile, None, 0)?.rows;
    assert_eq!(games.len(), 1);
    assert_eq!(games[0].started_at, game().started_at);
    assert_eq!(games[0].view_count, 1);
    assert_eq!(games[0].last_opened_at, Some(20));
    Ok(())
}

#[test]
fn an_unrecognized_copy_links_without_refreshing_a_paused_match() -> TestResult {
    let root = TemporaryDirectory::new("paused-replay-copy")?;
    let mut database = Database::open(root.path())?;
    let db = &mut database.connection;
    let (profile, _) = preferences::load(db)?;
    let saved = stale_opening(db, &profile, &file(root.path(), 1))?;
    let directories = watched::directories(db, &profile, &[root.path().to_owned()])?;
    let mut copy = file(root.path(), 2);
    copy.path = root.path().join("renamed.dem");
    copy.sha256 = Some([7; 32]);
    sql_query("UPDATE profile_settings SET backfill_matches = 0").execute(db)?;
    let mut replay = game();
    let initial = history::saved_history(db, &profile, &saved.match_id)?;
    replay.players[0].values.kills = Some(99);
    let import = |db: &mut SqliteConnection, replay: &MatchRecord| {
        files::finish(
            db,
            &profile,
            &directories[0].id,
            &copy,
            files::Import::Analyzed(replay),
        )
    };
    let mut wrong_build = game();
    wrong_build.build_number = Some(999);
    assert_eq!(import(db, &wrong_build), Err(DatabaseError::InvalidData));
    assert!(import(db, &replay)?);
    assert!(history::saved_history(db, &profile, &saved.match_id)? == initial);
    let stale = pending(db, &profile, &directories)?;
    assert_eq!(stale.len(), 1);
    assert_eq!(stale[0].files.len(), 2);
    assert_eq!(history::usage(db, &profile)?.view_count, 1);
    Ok(())
}
