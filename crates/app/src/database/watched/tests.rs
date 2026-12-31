use std::path::Path;
use std::slice;

use diesel::sql_types::BigInt;
use diesel::{QueryableByName, RunQueryDsl as _, sql_query};

use soular_test_support::{TemporaryDirectory, TestResult};

use super::files::{self, Import, pending};
use super::{Change, Directory, change, directories, should_discover};
use crate::database::{
    Database, DatabaseError, history, history::tests::game, new_id, preferences, replays,
};
use crate::library::model::ReplayFile;

#[derive(QueryableByName)]
struct MatchCount {
    #[diesel(sql_type = BigInt)]
    total: i64,
}

struct Library {
    database: Database,
    profile: String,
    directory: Directory,
    file: ReplayFile,
}

fn finish(
    connection: &mut diesel::SqliteConnection,
    profile: &str,
    directory: &str,
    file: &ReplayFile,
    record: Option<&crate::library::model::MatchRecord>,
) -> crate::database::Result<bool> {
    files::finish(
        connection,
        profile,
        directory,
        file,
        record.map_or(Import::Failed, Import::Analyzed),
    )
}

fn library(root: &Path) -> TestResult<Library> {
    let mut database = Database::open(root)?;
    let connection = &mut database.connection;
    let (profile, _) = preferences::load(connection)?;
    let path = root.join("replays");
    let directory = directories(connection, &profile, slice::from_ref(&path))?
        .pop()
        .ok_or("default directory missing")?;
    let file = ReplayFile {
        path: path.join("match.dem"),
        path_key: vec![1; 32],
        sha256: Some([9; 32]),
        size_bytes: 512,
        modified_ns: 1_800_000_000_000_000_000,
    };
    Ok(Library {
        database,
        profile,
        directory,
        file,
    })
}

#[test]
fn discovery_controls_automatic_paths_and_preserves_manually_added_directories() -> TestResult {
    let root = TemporaryDirectory::new("watch-discovery")?;
    let Library {
        mut database,
        profile,
        directory,
        file,
    } = library(root.path())?;
    let connection = &mut database.connection;
    let defaults = slice::from_ref(&directory.path);
    assert!(directory.is_automatic);
    assert!(should_discover(connection, &profile)?);
    assert!(finish(
        connection,
        &profile,
        &directory.id,
        &file,
        Some(&game())
    )?);
    change(connection, &profile, Change::Remove(directory.id.clone()))?;
    assert_eq!(
        directories(connection, &profile, defaults)?[0].id,
        directory.id
    );
    assert_eq!(
        pending(connection, &directory.id, vec![file.clone()])?
            .files
            .len(),
        0
    );
    change(connection, &profile, Change::Discover(false))?;
    drop(database);
    let mut reopened = Database::open(root.path())?;
    let connection = &mut reopened.connection;
    assert!(!should_discover(connection, &profile)?);
    assert!(directories(connection, &profile, &[])?.is_empty());
    assert!(!finish(
        connection,
        &profile,
        &directory.id,
        &file,
        Some(&game())
    )?);
    change(connection, &profile, Change::Discover(true))?;
    assert_eq!(
        directories(connection, &profile, defaults)?[0].id,
        directory.id
    );
    change(connection, &profile, Change::Add(directory.path.clone()))?;
    let restored = directories(connection, &profile, defaults)?;
    assert_eq!(restored.len(), 1);
    assert!(restored[0].is_automatic);
    assert_eq!(restored[0].id, directory.id);
    let manual = directories(connection, &profile, &[])?;
    assert_eq!(manual.len(), 1);
    assert!(!manual[0].is_automatic);
    assert_eq!(manual[0].id, directory.id);
    assert_eq!(manual[0].path, directory.path);
    assert_eq!(history::usage(connection, &profile)?.match_count, 1);
    Ok(())
}

#[test]
fn rediscovery_reuses_a_removed_directory_and_does_not_duplicate_it() -> TestResult {
    let root = TemporaryDirectory::new("watch-rediscovery")?;
    let Library {
        mut database,
        profile,
        directory,
        ..
    } = library(root.path())?;
    let connection = &mut database.connection;
    change(connection, &profile, Change::Add(directory.path.clone()))?;
    change(connection, &profile, Change::Remove(directory.id.clone()))?;
    assert!(directories(connection, &profile, &[])?.is_empty());
    let restored = directories(connection, &profile, slice::from_ref(&directory.path))?;
    assert_eq!(restored.len(), 1);
    assert_eq!(restored[0].id, directory.id);
    assert!(restored[0].is_automatic);
    assert_eq!(restored[0].path, directory.path);
    Ok(())
}

#[test]
fn failed_removal_keeps_the_directory_and_its_file_ledger_together() -> TestResult {
    let root = TemporaryDirectory::new("watch-rollback")?;
    let Library {
        mut database,
        profile,
        directory,
        file,
    } = library(root.path())?;
    let connection = &mut database.connection;
    change(connection, &profile, Change::Add(directory.path.clone()))?;
    assert!(finish(
        connection,
        &profile,
        &directory.id,
        &file,
        Some(&game())
    )?);
    sql_query(
        "CREATE TEMP TRIGGER prevent_removal BEFORE DELETE ON replays
         BEGIN SELECT RAISE(ABORT, 'removal interrupted'); END",
    )
    .execute(connection)?;
    let result = connection.immediate_transaction(|connection| {
        change(connection, &profile, Change::Remove(directory.id.clone()))
    });
    assert!(result.is_err());
    assert_eq!(
        directories(connection, &profile, &[])?[0].path,
        directory.path
    );
    assert_eq!(
        pending(connection, &directory.id, vec![file])?.files.len(),
        0
    );
    Ok(())
}

#[test]
fn changed_files_update_a_single_match_without_creating_views() -> TestResult {
    let root = TemporaryDirectory::new("watch-update")?;
    let Library {
        mut database,
        profile,
        directory,
        mut file,
    } = library(root.path())?;
    let connection = &mut database.connection;
    let mut replay = game();
    assert!(finish(
        connection,
        &profile,
        &directory.id,
        &file,
        Some(&replay)
    )?);
    drop(database);

    let mut reopened = Database::open(root.path())?;
    let connection = &mut reopened.connection;
    let saved = history::matches(connection, &profile, None, 0)?;
    assert_eq!(saved.rows.len(), 1);
    assert_eq!(saved.rows[0].last_opened_at, None);
    assert_eq!(saved.rows[0].view_count, 0);
    let id = &saved.rows[0].id;
    replay.players[0].values.kills = Some(7);
    assert_eq!(
        pending(connection, &directory.id, vec![file.clone()])?
            .files
            .len(),
        0
    );
    assert!(!finish(
        connection,
        &profile,
        &directory.id,
        &file,
        Some(&replay)
    )?);
    assert_eq!(
        history::scoreboard(connection, &profile, id)?[0]
            .values
            .kills,
        Some(2)
    );
    file.modified_ns += 1;
    assert_eq!(
        pending(connection, &directory.id, vec![file.clone()])?.files,
        slice::from_ref(&file)
    );
    assert!(finish(
        connection,
        &profile,
        &directory.id,
        &file,
        Some(&replay)
    )?);
    assert_eq!(
        history::scoreboard(connection, &profile, id)?[0]
            .values
            .kills,
        Some(7)
    );
    let usage = history::usage(connection, &profile)?;
    assert_eq!((usage.match_count, usage.view_count), (1, 0));
    Ok(())
}

#[test]
fn failed_files_wait_for_retry_but_changed_files_are_eligible_immediately() -> TestResult {
    let root = TemporaryDirectory::new("watch-retry")?;
    let Library {
        mut database,
        profile,
        directory,
        file,
    } = library(root.path())?;
    let connection = &mut database.connection;
    assert!(!finish(connection, &profile, &directory.id, &file, None)?);
    let mut grown = file.clone();
    grown.size_bytes += 1;
    let batch = pending(connection, &directory.id, vec![file.clone(), grown.clone()])?.files;
    assert_eq!(batch, [grown]);
    assert_eq!(history::usage(connection, &profile)?.match_count, 0);
    assert!(!finish(
        connection,
        &profile,
        &directory.id,
        &file,
        Some(&game())
    )?);
    let now = crate::database::now_ms()?;
    let minute_ms = 60_000;
    for (updated_at, waits) in [
        (now - 14 * minute_ms, true),
        (now + minute_ms, false),
        (now - 15 * minute_ms, false),
    ] {
        sql_query("UPDATE replays SET updated_at = ?")
            .bind::<BigInt, _>(updated_at)
            .execute(connection)?;
        let batch = pending(connection, &directory.id, vec![file.clone()])?.files;
        assert_eq!(batch.is_empty(), waits);
    }
    assert!(finish(
        connection,
        &profile,
        &directory.id,
        &file,
        Some(&game())
    )?);
    sql_query("UPDATE replays SET updated_at = 0").execute(connection)?;
    assert_eq!(
        pending(connection, &directory.id, vec![file])?.files.len(),
        0
    );
    Ok(())
}

#[test]
fn privacy_changes_reject_late_results_and_manual_directories_work_without_discovery() -> TestResult
{
    let root = TemporaryDirectory::new("watch-privacy")?;
    let Library {
        mut database,
        profile,
        directory,
        file,
    } = library(root.path())?;
    let connection = &mut database.connection;
    let replay = game();
    let import = |connection: &mut diesel::SqliteConnection| {
        finish(connection, &profile, &directory.id, &file, Some(&replay))
    };
    let (_, mut config) = preferences::load(connection)?;
    config.should_save_match_history = false;
    preferences::save(connection, &profile, &config)?;
    assert!(!import(connection)?);
    config.should_save_match_history = true;
    preferences::save(connection, &profile, &config)?;
    change(connection, &profile, Change::Discover(false))?;
    assert!(!import(connection)?);
    change(connection, &profile, Change::Add(directory.path))?;
    assert!(import(connection)?);
    let mut changed = file;
    changed.modified_ns += 1;
    config.should_save_match_history = false;
    preferences::save(connection, &profile, &config)?;
    assert!(!finish(
        connection,
        &profile,
        &directory.id,
        &changed,
        Some(&replay)
    )?);
    assert_eq!(history::usage(connection, &profile)?.match_count, 1);
    assert_eq!(
        pending(connection, &directory.id, vec![changed.clone()])?.files,
        slice::from_ref(&changed)
    );
    config.should_save_match_history = true;
    preferences::save(connection, &profile, &config)?;
    assert!(finish(
        connection,
        &profile,
        &directory.id,
        &changed,
        Some(&replay)
    )?);
    Ok(())
}

#[test]
fn malformed_records_roll_back_and_results_must_belong_to_the_watched_directory() -> TestResult {
    let root = TemporaryDirectory::new("watch-invalid")?;
    let Library {
        mut database,
        profile,
        directory,
        file,
    } = library(root.path())?;
    let connection = &mut database.connection;
    for path in ["../outside.dem", "nested/match.dem"] {
        let mut outside = file.clone();
        outside.path = directory.path.join(path);
        assert!(!finish(
            connection,
            &profile,
            &directory.id,
            &outside,
            Some(&game())
        )?);
    }
    let mut malformed = game();
    malformed.players[1].lobby_player_slot = malformed.players[0].lobby_player_slot;
    assert_eq!(
        finish(connection, &profile, &directory.id, &file, Some(&malformed)),
        Err(DatabaseError::InvalidData)
    );
    let count =
        sql_query("SELECT COUNT(*) AS total FROM matches").get_result::<MatchCount>(connection)?;
    assert_eq!(count.total, 0);
    assert_eq!(
        pending(connection, &directory.id, vec![file.clone()])?.files,
        slice::from_ref(&file)
    );
    assert!(finish(
        connection,
        &profile,
        &directory.id,
        &file,
        Some(&game())
    )?);
    Ok(())
}

#[test]
fn identical_copies_share_the_match_even_if_the_filename_claims_another_id() -> TestResult {
    let root = TemporaryDirectory::new("replay-content")?;
    let Library {
        mut database,
        profile,
        directory,
        mut file,
    } = library(root.path())?;
    let connection = &mut database.connection;
    assert!(finish(
        connection,
        &profile,
        &directory.id,
        &file,
        Some(&game())
    )?);
    let game_id = history::matches(connection, &profile, None, 0)?.rows[0]
        .id
        .clone();
    file.path = directory.path.join("999.dem");
    file.path_key = vec![2; 32];
    assert_eq!(
        files::identical(connection, &profile, &file)?,
        Some(game_id.clone())
    );
    assert!(files::finish(
        connection,
        &profile,
        &directory.id,
        &file,
        Import::Linked(&game_id)
    )?);
    let usage = history::usage(connection, &profile)?;
    assert_eq!((usage.match_count, usage.view_count), (1, 0));
    let linked = pending(connection, &directory.id, vec![file.clone()])?.files;
    assert_eq!(linked.len(), 0);
    file.sha256 = Some([10; 32]);
    file.path = directory.path.join("123.dem");
    assert!(files::identical(connection, &profile, &file)?.is_none());
    Ok(())
}

#[test]
fn upgrading_anonymous_signatures_requires_one_content_check_and_keeps_the_match() -> TestResult {
    use diesel::sql_types::{Binary, Text};
    let root = TemporaryDirectory::new("upgrade-signatures")?;
    let Library {
        mut database,
        profile,
        directory,
        file,
    } = library(root.path())?;
    let connection = &mut database.connection;
    assert!(finish(
        connection,
        &profile,
        &directory.id,
        &file,
        Some(&game())
    )?);
    crate::database::tests::revert_through(connection, "20261223000300")?;
    drop(database);
    let mut updated = Database::open(root.path())?;
    let connection = &mut updated.connection;
    assert_eq!(history::usage(connection, &profile)?.match_count, 1);
    assert_eq!(
        pending(connection, &directory.id, vec![file.clone()])?.files,
        slice::from_ref(&file)
    );
    let mut numbered = file.clone();
    numbered.path = directory.path.join("123.dem.zst");
    let existing =
        files::named_match(connection, &profile, &numbered)?.ok_or("no filename match")?;
    assert_eq!(existing.valve_match_id, "123");
    assert!(files::finish(
        connection,
        &profile,
        &directory.id,
        &file,
        Import::Linked(&existing.match_id)
    )?);
    let entries =
        sql_query("SELECT count(*) AS total FROM replays WHERE directory_id = ? AND sha256 = ?")
            .bind::<Text, _>(&directory.id)
            .bind::<Binary, _>([9_u8; 32].as_slice())
            .get_result::<MatchCount>(connection)?;
    assert_eq!(entries.total, 1);
    assert_eq!(
        pending(connection, &directory.id, vec![file])?.files.len(),
        0
    );
    Ok(())
}

#[test]
fn an_opened_match_follows_its_new_path_and_ignores_older_or_disabled_openings() -> TestResult {
    let root = TemporaryDirectory::new("opened-location")?;
    let Library {
        mut database,
        profile,
        file,
        ..
    } = library(root.path())?;
    let connection = &mut database.connection;
    let id =
        history::record(connection, &profile, &game(), &new_id(), 100)?.ok_or("missing match")?;
    files::save_opened(connection, &profile, &id, &file, 100)?;
    let original = replays::for_match(connection, &profile, &id)?.remove(0);
    let mut moved = file.clone();
    moved.path = root.path().join("renamed.dem");
    moved.path_key = vec![2; 32];
    files::save_opened(connection, &profile, &id, &moved, 200)?;
    files::save_opened(connection, &profile, &id, &moved, 200)?;
    files::save_opened(connection, &profile, &id, &file, 150)?;
    assert!(!replays::is_current(connection, &profile, &original)?);
    let (_, mut config) = preferences::load(connection)?;
    config.should_save_match_history = false;
    preferences::save(connection, &profile, &config)?;
    files::save_opened(connection, &profile, &id, &file, 300)?;
    drop(database);

    let mut reopened = Database::open(root.path())?;
    let saved = replays::for_match(&mut reopened.connection, &profile, &id)?;
    assert_eq!(saved.len(), 1);
    assert_eq!(Path::new(&saved[0].path), moved.path);
    assert_eq!(saved[0].path_key, moved.path_key);
    assert_eq!(
        history::usage(&mut reopened.connection, &profile)?.match_count,
        1
    );
    Ok(())
}

#[test]
fn an_explicit_open_survives_discovery_and_untracking_without_reimporting_other_copies()
-> TestResult {
    let root = TemporaryDirectory::new("watch-opened")?;
    let Library {
        mut database,
        profile,
        directory,
        file,
    } = library(root.path())?;
    let connection = &mut database.connection;
    change(connection, &profile, Change::Add(directory.path.clone()))?;
    let id =
        history::record(connection, &profile, &game(), &new_id(), 100)?.ok_or("missing match")?;
    files::save_opened(connection, &profile, &id, &file, 100)?;
    let mut copy = file.clone();
    copy.path = directory.path.join("copy.dem");
    copy.path_key = vec![2; 32];
    for candidate in [&file, &copy] {
        assert!(files::finish(
            connection,
            &profile,
            &directory.id,
            candidate,
            Import::Linked(&id)
        )?);
    }
    let saved = replays::for_match(connection, &profile, &id)?;
    assert_eq!(saved.len(), 2);
    assert_eq!(Path::new(&saved[0].path), file.path);
    assert_eq!(Path::new(&saved[1].path), copy.path);
    assert_eq!(
        pending(connection, &directory.id, vec![file.clone(), copy])?
            .files
            .len(),
        0
    );
    change(connection, &profile, Change::Remove(directory.id))?;
    let detached = replays::for_match(connection, &profile, &id)?;
    assert_eq!(detached.len(), 1);
    assert_eq!(detached[0].id, saved[0].id);
    assert_eq!(Path::new(&detached[0].path), file.path);
    Ok(())
}

#[test]
fn replacing_a_path_does_not_reassign_opening_priority_to_different_content() -> TestResult {
    let root = TemporaryDirectory::new("reused-path")?;
    let Library {
        mut database,
        profile,
        directory,
        mut file,
    } = library(root.path())?;
    let connection = &mut database.connection;
    assert!(finish(
        connection,
        &profile,
        &directory.id,
        &file,
        Some(&game())
    )?);
    let original = files::identical(connection, &profile, &file)?.ok_or("missing original")?;
    files::save_opened(connection, &profile, &original, &file, 100)?;
    let mut replacement = game();
    replacement.match_id = Some(soular_analysis::MatchId(456));
    let replacement_id = history::record(connection, &profile, &replacement, &new_id(), 150)?
        .ok_or("missing replacement")?;
    file.sha256 = Some([13; 32]);
    file.modified_ns += 1;
    let mut preferred = file.clone();
    preferred.path = root.path().join("preferred.dem");
    preferred.path_key = vec![2; 32];
    files::save_opened(connection, &profile, &replacement_id, &preferred, 50)?;
    assert!(files::finish(
        connection,
        &profile,
        &directory.id,
        &file,
        Import::Linked(&replacement_id)
    )?);
    assert_eq!(
        replays::for_match(connection, &profile, &original)?.len(),
        0
    );
    let recordings = replays::for_match(connection, &profile, &replacement_id)?;
    assert_eq!(recordings.len(), 2);
    assert_eq!(Path::new(&recordings[0].path), preferred.path);
    assert_eq!(Path::new(&recordings[1].path), file.path);
    Ok(())
}

#[test]
fn manual_relocation_only_replaces_the_current_profile_and_platform() -> TestResult {
    use diesel::sql_types::Text;

    let root = TemporaryDirectory::new("opening-isolation")?;
    let Library {
        mut database,
        profile,
        mut file,
        ..
    } = library(root.path())?;
    let connection = &mut database.connection;
    let other = new_id();
    sql_query("INSERT INTO profiles (id, label, created_at, updated_at) VALUES (?, 'Other', 0, 0)")
        .bind::<Text, _>(&other)
        .execute(connection)?;
    let id =
        history::record(connection, &profile, &game(), &new_id(), 100)?.ok_or("missing match")?;
    history::record(connection, &other, &game(), &new_id(), 200)?;
    files::register(connection, &other, None, &file, Some(&id), 300)?;
    files::save_opened(connection, &profile, &id, &file, 300)?;
    sql_query("UPDATE replays SET platform = CASE WHEN platform = 'linux' THEN 'macos' ELSE 'linux' END WHERE profile_id = ?")
        .bind::<Text, _>(&profile)
        .execute(connection)?;
    assert!(files::identical(connection, &profile, &file)?.is_none());
    file.path_key = vec![2; 32];
    file.path = root.path().join("moved.dem");
    files::save_opened(connection, &profile, &id, &file, 200)?;
    let current = replays::for_match(connection, &profile, &id)?;
    assert_eq!(current.len(), 1);
    assert_eq!(Path::new(&current[0].path), file.path);
    let other_files = replays::for_match(connection, &other, &id)?;
    assert_eq!(other_files.len(), 1);
    assert_eq!(other_files[0].path_key, [1; 32]);
    let rows =
        sql_query("SELECT count(*) AS total FROM replays").get_result::<MatchCount>(connection)?;
    assert_eq!(rows.total, 3);
    Ok(())
}

#[test]
fn saved_locations_survive_more_than_twenty_distinct_openings_and_a_restart() -> TestResult {
    let root = TemporaryDirectory::new("all-opened-locations")?;
    let Library {
        mut database,
        profile,
        mut file,
        ..
    } = library(root.path())?;
    let connection = &mut database.connection;
    let mut matches = Vec::new();
    for index in 1..=24_u8 {
        let mut replay = game();
        replay.match_id = Some(soular_analysis::MatchId(u64::from(index)));
        file.path = root.path().join(format!("{index}.dem"));
        file.path_key = vec![index; 32];
        file.sha256 = Some([index; 32]);
        let opened_at = i64::from(index);
        let id = history::record(connection, &profile, &replay, &new_id(), opened_at)?
            .ok_or("missing match")?;
        files::save_opened(connection, &profile, &id, &file, opened_at)?;
        matches.push((id, file.path.clone()));
    }
    drop(database);
    let mut reopened = Database::open(root.path())?;
    for (id, expected) in matches {
        let locations = replays::for_match(&mut reopened.connection, &profile, &id)?;
        assert_eq!(locations.len(), 1);
        assert_eq!(Path::new(&locations[0].path), expected);
    }
    Ok(())
}
