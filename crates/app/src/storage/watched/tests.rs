mod automatic;
mod backfill;

use std::fs;
use std::path::{Path, PathBuf};

use diesel::sql_types::{BigInt, Nullable, Text};
use gpui::{TestAppContext, block_on};

use soular_corpus::Corpus;
use soular_test_support::TestResult;

use super::{State, add, install, reconcile, remove, scan_now, toggle_discovery};
use crate::configuration::Change;
use crate::database::history;
use crate::storage::tests::{flush, install_temporary};
use crate::storage::{request, update};
use crate::test_support::test_context;

#[derive(Debug, PartialEq, Eq, diesel::QueryableByName)]
struct Registration {
    #[diesel(sql_type = Text)]
    path: String,
    #[diesel(sql_type = Nullable<Text>)]
    match_id: Option<String>,
    #[diesel(sql_type = BigInt)]
    updated_at: i64,
}

fn settle(cx: &mut TestAppContext) -> TestResult {
    cx.run_until_parked();
    for _ in 0..6 {
        flush(cx)?;
    }
    Ok(())
}

fn advance(cx: &mut TestAppContext, duration: std::time::Duration) -> TestResult {
    cx.executor().advance_clock(duration);
    settle(cx)
}

fn start(root: &Path) -> TestResult<TestAppContext> {
    let mut cx = test_context();
    install_temporary(&mut cx, root)?;
    cx.update(|app| install(app, Vec::new));
    settle(&mut cx)?;
    Ok(cx)
}

fn execute(cx: &TestAppContext, statement: &'static str) -> TestResult {
    use diesel::RunQueryDsl as _;

    block_on(cx.read(|app| {
        request(app, "test", move |db, _| {
            diesel::sql_query(statement).execute(&mut db.connection)?;
            Ok(())
        })
    }))?;
    Ok(())
}

fn saved(cx: &TestAppContext) -> TestResult<u64> {
    Ok(block_on(cx.read(|app| {
        request(app, "test", |db, profile| {
            let usage = history::usage(&mut db.connection, profile)?;
            assert_eq!(usage.view_count, 0);
            Ok(usage.match_count)
        })
    }))?)
}

fn registrations(cx: &TestAppContext) -> TestResult<Vec<Registration>> {
    use diesel::RunQueryDsl as _;

    Ok(block_on(cx.read(|app| {
        request(app, "test", |db, profile| {
            Ok(diesel::sql_query(
                "SELECT path, match_id, updated_at FROM replays WHERE profile_id = ?
                 AND directory_id IS NOT NULL AND deleted_at IS NULL ORDER BY path",
            )
            .bind::<Text, _>(profile)
            .load(&mut db.connection)?)
        })
    }))?)
}

fn copy_replay(source: &Path, destination: &Path) -> TestResult {
    if fs::hard_link(source, destination).is_err() {
        fs::copy(source, destination)?;
    }
    Ok(())
}

#[test]
fn a_nested_download_is_imported_only_when_its_own_directory_is_watched() -> TestResult {
    let Some(demo) = Corpus::open_workspace()?.regression_demo()? else {
        return Ok(());
    };
    let root = tempfile::tempdir()?;
    let replays = root.path().join("downloads");
    fs::create_dir(&replays)?;
    let mut cx = start(root.path())?;
    cx.update(|app| add(app, replays.clone()));
    settle(&mut cx)?;
    let nested = replays.join("new/season");
    fs::create_dir_all(&nested)?;
    let replay = nested
        .canonicalize()?
        .join(demo.path.file_name().ok_or("no filename")?);
    copy_replay(&demo.path, &replay)?;
    advance(&mut cx, reconcile::RESCAN)?;
    advance(&mut cx, reconcile::SETTLE)?;
    assert_eq!(saved(&cx)?, 0);
    assert_eq!(registrations(&cx)?.len(), 0);
    cx.update(|app| add(app, nested));
    settle(&mut cx)?;
    assert_eq!(registrations(&cx)?.len(), 0);
    advance(&mut cx, reconcile::SETTLE)?;
    assert_eq!(saved(&cx)?, 1);
    let imported = registrations(&cx)?;
    assert_eq!(imported.len(), 1);
    assert_eq!(Path::new(&imported[0].path), replay);
    assert!(imported[0].match_id.is_some());
    block_on(cx.read(|app| {
        request(app, "test", |db, profile| {
            let game = &history::matches(&mut db.connection, profile, None, 0)?.rows[0];
            assert_eq!(game.started_at, Some(1_794_433_697_000));
            assert_eq!(
                history::scoreboard(&mut db.connection, profile, &game.id)?.len(),
                12
            );
            Ok(())
        })
    }))?;
    cx.quit();

    let mut cx = start(root.path())?;
    advance(&mut cx, reconcile::SETTLE)?;
    assert_eq!(registrations(&cx)?, imported);
    cx.update(|app| update(app, &Change::SaveMatchHistory(false)));
    settle(&mut cx)?;
    cx.quit();

    let copy = replays.canonicalize()?.join("copy.dem");
    copy_replay(&replay, &copy)?;
    let mut cx = start(root.path())?;
    cx.update(scan_now);
    settle(&mut cx)?;
    advance(&mut cx, reconcile::SETTLE)?;
    assert_eq!(registrations(&cx)?, imported);
    cx.update(|app| update(app, &Change::SaveMatchHistory(true)));
    settle(&mut cx)?;
    advance(&mut cx, reconcile::SETTLE)?;
    let linked = registrations(&cx)?;
    assert_eq!(linked.len(), 2);
    assert_eq!(Path::new(&linked[0].path), copy);
    assert_eq!(linked[0].match_id, imported[0].match_id);
    assert_eq!(linked[1], imported[0]);
    assert_eq!(saved(&cx)?, 1);
    cx.quit();
    Ok(())
}

#[test]
fn a_failed_directory_edit_keeps_scanning_and_a_successful_retry_clears_its_error() -> TestResult {
    let root = tempfile::tempdir()?;
    let downloads = root.path().join("downloads");
    fs::create_dir(&downloads)?;
    let downloads = downloads.canonicalize()?;
    let mut cx = start(root.path())?;
    cx.update(|app| add(app, downloads.clone()));
    settle(&mut cx)?;
    execute(
        &cx,
        "CREATE TEMP TRIGGER reject_removal BEFORE UPDATE ON watched_directories
         BEGIN SELECT RAISE(ABORT, 'test write failure'); END",
    )?;
    let id = cx.read(|app| app.global::<State>().directories[0].id.clone());
    cx.update(|app| remove(app, id.clone()));
    settle(&mut cx)?;
    cx.read(|app| {
        assert!(app.global::<State>().edit_error.is_some());
        assert_eq!(app.global::<State>().directories[0].path, downloads);
        assert!(!app.global::<State>().is_busy);
    });
    fs::remove_dir(&downloads)?;
    advance(&mut cx, reconcile::RESCAN)?;
    fs::create_dir(&downloads)?;
    fs::write(downloads.join("unfinished.dem"), b"PB")?;
    advance(&mut cx, reconcile::RESCAN)?;
    advance(&mut cx, reconcile::SETTLE)?;
    assert_eq!(registrations(&cx)?.len(), 1);
    assert!(cx.read(|app| app.global::<State>().edit_error.is_some()));
    execute(&cx, "DROP TRIGGER reject_removal")?;
    cx.update(|app| remove(app, id));
    settle(&mut cx)?;
    cx.read(|app| {
        let state = app.global::<State>();
        assert!(state.edit_error.is_none());
        assert!(state.directories.is_empty());
        assert!(crate::storage::status(app).message().is_none());
    });
    assert_eq!(registrations(&cx)?.len(), 0);
    assert!(downloads.join("unfinished.dem").is_file());
    cx.quit();
    Ok(())
}

#[test]
fn settings_changes_cancel_pending_scans_and_persist_after_restart() -> TestResult {
    let root = tempfile::tempdir()?;
    let downloads = root.path().join("downloads");
    fs::create_dir(&downloads)?;
    fs::write(downloads.join("unfinished.dem"), b"PBDEMS2")?;
    let mut cx = start(root.path())?;
    cx.update(toggle_discovery);
    settle(&mut cx)?;
    cx.update(|app| add(app, downloads));
    settle(&mut cx)?;
    let id = cx.read(|app| app.global::<State>().directories[0].id.clone());
    cx.update(|app| remove(app, id));
    settle(&mut cx)?;
    advance(&mut cx, reconcile::SETTLE)?;
    assert_eq!(registrations(&cx)?.len(), 0);
    cx.quit();
    let cx = start(root.path())?;
    cx.read(|app| {
        let state = app.global::<State>();
        assert!(!state.discovery.is_enabled());
        assert!(state.directories.is_empty());
    });
    assert_eq!(saved(&cx)?, 0);
    cx.quit();
    Ok(())
}

#[test]
fn a_changing_download_is_deferred_and_only_a_stable_failure_enters_retry_backoff() -> TestResult {
    let root = tempfile::tempdir()?;
    let downloads = root.path().join("downloads");
    fs::create_dir(&downloads)?;
    let replay = downloads.canonicalize()?.join("unfinished.dem");
    fs::write(&replay, b"PB")?;
    let mut cx = start(root.path())?;
    cx.update(|app| add(app, downloads));
    settle(&mut cx)?;
    fs::write(&replay, b"PBDEMS2")?;
    advance(&mut cx, reconcile::SETTLE)?;
    assert_eq!(registrations(&cx)?.len(), 0);
    advance(&mut cx, reconcile::RESCAN)?;
    advance(&mut cx, reconcile::SETTLE)?;
    execute(&cx, "UPDATE replays SET updated_at = updated_at - 1000")?;
    let failed = registrations(&cx)?;
    assert_eq!(failed.len(), 1);
    assert_eq!(Path::new(&failed[0].path), replay);
    assert_eq!(failed[0].match_id, None);
    cx.update(scan_now);
    settle(&mut cx)?;
    advance(&mut cx, reconcile::SETTLE)?;
    assert_eq!(registrations(&cx)?, failed);
    execute(&cx, "UPDATE replays SET updated_at = 0")?;
    advance(&mut cx, reconcile::RESCAN)?;
    advance(&mut cx, reconcile::SETTLE)?;
    assert!(registrations(&cx)?[0].updated_at > 0);
    assert_eq!(saved(&cx)?, 0);
    cx.quit();
    Ok(())
}

#[test]
fn paused_imports_follow_steam_relocation_and_preserve_manual_watches() -> TestResult {
    use std::sync::OnceLock;

    static INSTALLATIONS: OnceLock<[PathBuf; 2]> = OnceLock::new();
    let root = tempfile::tempdir()?;
    let root_path = root.path().canonicalize()?;
    let original = root_path.join("original");
    let relocated = root_path.join("relocated");
    let manual = original.join("season");
    fs::create_dir_all(&manual)?;
    fs::write(original.join("unfinished.dem"), b"PB")?;
    INSTALLATIONS
        .set([original.clone(), relocated.clone()])
        .expect("first installation");

    let mut cx = test_context();
    install_temporary(&mut cx, root.path())?;
    cx.update(|app| {
        update(app, &Change::SaveMatchHistory(false));
        install(app, || {
            let [original, relocated] = INSTALLATIONS.get().expect("test installation");
            let current = if relocated.exists() {
                relocated
            } else {
                original
            };
            vec![current.clone()]
        });
    });
    settle(&mut cx)?;
    cx.update(|app| add(app, manual.clone()));
    settle(&mut cx)?;
    let check_locations = |cx: &TestAppContext, current: Option<&Path>| {
        cx.read(|app| {
            let state = app.global::<State>();
            assert_eq!(state.discovery.is_enabled(), current.is_some());
            assert_eq!(state.directories.len(), 1 + usize::from(current.is_some()));
            assert!(
                state
                    .directories
                    .iter()
                    .any(|entry| !entry.is_automatic && entry.path == manual)
            );
            assert_eq!(
                state
                    .directories
                    .iter()
                    .find(|entry| entry.is_automatic)
                    .map(|entry| entry.path.as_path()),
                current,
            );
        });
    };
    check_locations(&cx, Some(&original));
    fs::create_dir(&relocated)?;
    let download = relocated.join("unfinished.dem");
    fs::write(&download, b"PB")?;
    advance(&mut cx, reconcile::RESCAN)?;
    check_locations(&cx, Some(&relocated));
    execute(
        &cx,
        "CREATE TEMP TRIGGER reject_registration BEFORE INSERT ON watched_directories
         BEGIN SELECT RAISE(ABORT, 'unexpected directory registration'); END",
    )?;
    advance(&mut cx, reconcile::RESCAN)?;
    advance(&mut cx, reconcile::SETTLE)?;
    assert_eq!(registrations(&cx)?.len(), 0);
    cx.update(toggle_discovery);
    settle(&mut cx)?;
    check_locations(&cx, None);
    cx.update(|app| update(app, &Change::SaveMatchHistory(true)));
    settle(&mut cx)?;
    advance(&mut cx, reconcile::SETTLE)?;
    check_locations(&cx, None);
    assert_eq!(registrations(&cx)?.len(), 0);
    cx.update(toggle_discovery);
    settle(&mut cx)?;
    check_locations(&cx, Some(&relocated));
    advance(&mut cx, reconcile::SETTLE)?;
    let registered = registrations(&cx)?;
    assert_eq!(registered.len(), 1);
    assert_eq!(Path::new(&registered[0].path), download);
    cx.quit();
    Ok(())
}

#[test]
fn hash_is_of_the_bytes_and_rejects_cancellation_and_changed_files() -> TestResult {
    use crate::library::model::ReplayFile;
    use sha2::{Digest as _, Sha256};
    use std::sync::atomic::AtomicBool;

    let root = tempfile::tempdir()?;
    let path = root.path().join("test.dem");
    let payload = vec![42; 300_000];
    fs::write(&path, &payload)?;
    let file = ReplayFile::read(path.clone()).ok_or("missing test replay")?;
    let expected: [u8; 32] = Sha256::digest(payload).into();
    assert_eq!(
        file.clone()
            .hashed(&AtomicBool::new(false))?
            .and_then(|f| f.sha256),
        Some(expected)
    );
    assert!(file.clone().hashed(&AtomicBool::new(true))?.is_none());
    fs::write(path, [1])?;
    assert!(file.hashed(&AtomicBool::new(false))?.is_none());
    Ok(())
}
