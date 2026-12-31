use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use diesel::Connection as _;
use diesel::connection::InstrumentationEvent;

use gpui::{TestAppContext, block_on};
use soular_test_support::TestResult;

use super::{ReplayOpening, Worker, install, request};

pub(crate) fn install_temporary(cx: &mut TestAppContext, root: &Path) -> TestResult {
    let storage = block_on(Worker::open(root.to_owned()))?;
    cx.update(|cx| install(cx, Ok(storage)));
    Ok(())
}

pub(crate) fn query_count(cx: &TestAppContext) -> TestResult<Arc<AtomicUsize>> {
    Ok(block_on(cx.read(|app| {
        request(app, "test", |db, _| {
            let count = Arc::new(AtomicUsize::default());
            let observed = Arc::clone(&count);
            db.connection
                .set_instrumentation(move |event: InstrumentationEvent<'_>| {
                    if matches!(event, InstrumentationEvent::StartQuery { .. }) {
                        observed.fetch_add(1, Ordering::Relaxed);
                    }
                });
            Ok(count)
        })
    }))?)
}

pub(crate) fn flush(cx: &mut TestAppContext) -> TestResult {
    let barrier = cx.read(|cx| request(cx, "test", |_, _| Ok(())));
    block_on(barrier)?;
    cx.run_until_parked();
    Ok(())
}

#[test]
fn shutdown_drains_history_preferences_and_account_link_writes() -> TestResult {
    use super::update;
    use crate::configuration::Change;
    use crate::database::{Database, history, link_player, linked_player, preferences};
    use crate::library::records::PlayerSort;
    let root = tempfile::tempdir()?;
    let mut cx = crate::test_support::test_context();
    install_temporary(&mut cx, root.path())?;
    let game = Arc::new(history::tests::game());
    cx.update(|cx| {
        let opening = ReplayOpening::begin(cx);
        assert!(opening.should_record());
        opening.accept(cx, None, Some(Arc::clone(&game)));
        ReplayOpening::begin(cx).accept(cx, None, Some(game));
    });
    let linked = block_on(cx.read(|cx| {
        request(cx, "test", |db, profile| {
            let usage = history::usage(&mut db.connection, profile)?;
            assert_eq!((usage.match_count, usage.view_count), (1, 2));
            let players =
                history::players(&mut db.connection, profile, "", 0, PlayerSort::default())?
                    .players;
            assert_eq!(players.rows.len(), 3);
            let player = &players.rows[0].id;
            link_player(&mut db.connection, profile, Some(player))?;
            Ok(player.clone())
        })
    }))?;
    cx.update(|cx| {
        update(cx, &Change::SaveMatchHistory(false));
        update(cx, &Change::SidebarCollapsed(true));
    });
    cx.quit();
    let mut reopened = Database::open(root.path())?;
    let (profile, config) = preferences::load(&mut reopened.connection)?;
    assert!(config.is_sidebar_collapsed);
    assert!(!config.should_save_match_history);
    let connection = &mut reopened.connection;
    assert_eq!(linked_player(connection, &profile)?, Some(linked));
    let usage = history::usage(connection, &profile)?;
    assert_eq!((usage.match_count, usage.view_count), (1, 2));
    Ok(())
}

#[test]
fn opting_back_in_cannot_reauthorize_a_pending_replay() -> TestResult {
    use super::update;
    use crate::configuration::Change;
    use crate::database::history;

    let root = tempfile::tempdir()?;
    let mut cx = crate::test_support::test_context();
    install_temporary(&mut cx, root.path())?;
    let game = Arc::new(history::tests::game());
    cx.update(|cx| {
        let before = ReplayOpening::begin(cx);
        update(cx, &Change::SaveMatchHistory(false));
        let disabled = ReplayOpening::begin(cx);
        assert!(!disabled.should_record());
        update(cx, &Change::SaveMatchHistory(true));
        before.accept(cx, None, Some(Arc::clone(&game)));
        disabled.accept(cx, None, Some(game));
    });
    block_on(cx.read(|cx| {
        request(cx, "test", |db, profile| {
            assert_eq!(history::usage(&mut db.connection, profile)?.view_count, 0);
            Ok(())
        })
    }))?;
    cx.quit();
    Ok(())
}

#[test]
fn a_missing_file_digest_rolls_back_the_entire_opening() -> TestResult {
    use crate::database::{Database, history, preferences};
    let root = tempfile::tempdir()?;
    let mut db = Database::open(root.path())?;
    let (profile, _) = preferences::load(&mut db.connection)?;
    let game = history::tests::game();
    let path = root.path().join("unhashed.dem");
    std::fs::write(&path, b"unverified")?;
    let file = crate::library::model::ReplayFile::for_opening(&path).ok_or("missing file")?;
    assert!(super::save_opening(&mut db, &profile, &game, Some(&file), 100).is_err());
    assert_eq!(history::usage(&mut db.connection, &profile)?.view_count, 0);
    assert!(
        history::matches(&mut db.connection, &profile, None, 0)?
            .rows
            .is_empty()
    );
    Ok(())
}

#[test]
fn offline_sessions_keep_preferences_in_memory_and_log_only_the_error_class() {
    use crate::configuration::Change;
    use crate::database::DatabaseError;
    let cx = crate::test_support::test_context();
    let events = crate::logging::capture::events(|| {
        cx.update(|app| {
            install(app, Err(DatabaseError::InUse));
            super::update(app, &Change::SidebarCollapsed(true));
            assert!(super::configuration(app).is_sidebar_collapsed);
            assert!(!ReplayOpening::begin(app).should_record());
            assert!(!super::is_available(app));
        });
    });
    let failure = events
        .iter()
        .find(|event| event["event"] == "storage.failed")
        .expect("storage failure");
    assert_eq!(failure["operation"], "open");
    assert_eq!(failure["reason"], "InUse");
    assert!(!failure.to_string().contains("sqlite3"));
    cx.quit();
}

#[test]
fn failed_history_opt_out_takes_effect_immediately_and_retries_on_the_next_edit() -> TestResult {
    use diesel::RunQueryDsl as _;

    use super::{has_unsaved_preferences, update};
    use crate::configuration::Change;
    use crate::database::preferences;

    let root = tempfile::tempdir()?;
    let mut cx = crate::test_support::test_context();
    install_temporary(&mut cx, root.path())?;
    block_on(cx.read(|cx| {
        request(cx, "test", |db, _| {
            diesel::sql_query(
                "CREATE TEMP TRIGGER reject_preferences BEFORE UPDATE ON profile_settings
                 BEGIN SELECT RAISE(ABORT, 'test failure'); END",
            )
            .execute(&mut db.connection)?;
            Ok(())
        })
    }))?;
    cx.update(|cx| update(cx, &Change::SaveMatchHistory(false)));
    flush(&mut cx)?;
    assert!(cx.read(has_unsaved_preferences));
    assert!(!cx.read(|app| ReplayOpening::begin(app).should_record()));
    block_on(cx.read(|cx| {
        request(cx, "test", |db, _| {
            assert!(
                preferences::load(&mut db.connection)?
                    .1
                    .should_save_match_history
            );
            diesel::sql_query("DROP TRIGGER reject_preferences").execute(&mut db.connection)?;
            Ok(())
        })
    }))?;
    cx.update(|cx| update(cx, &Change::SidebarCollapsed(true)));
    flush(&mut cx)?;
    assert!(!cx.read(has_unsaved_preferences));
    let saved = block_on(cx.read(|cx| {
        request(cx, "test", |db, _| {
            Ok(preferences::load(&mut db.connection)?.1)
        })
    }))?;
    assert!(!saved.should_save_match_history);
    assert!(saved.is_sidebar_collapsed);
    cx.quit();
    Ok(())
}

#[test]
fn worker_scopes_queries_to_the_submitted_operation_and_resets_between_jobs() -> TestResult {
    use crate::logging::capture;

    capture::install();
    let root = tempfile::tempdir()?;
    let (worker, _) = block_on(Worker::open(root.path().to_owned()))?;
    let mut previous_id = 0;
    for operation in ["first", "second"] {
        let reply = worker.submit(operation, |db, profile| {
            Ok(capture::events(|| {
                crate::database::linked_player(&mut db.connection, profile).unwrap();
            }))
        })?;
        let logs = block_on(reply.recv())??;
        let [statement] = logs.as_slice() else {
            panic!("unexpected worker events: {logs:?}");
        };
        assert_eq!(statement["operation"], operation);
        assert_eq!(statement["query"], "linked_player");
        assert_eq!(statement["query_index"], 1);
        let request_id = statement["request_id"].as_u64().unwrap();
        assert!(request_id > previous_id);
        previous_id = request_id;
    }
    worker.shutdown();
    Ok(())
}
