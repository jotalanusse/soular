use std::fs;

use gpui::{TestAppContext, block_on};
use soular_corpus::Corpus;
use soular_test_support::TestResult;

use super::{
    add, advance, copy_replay, execute, reconcile, registrations, request, saved, settle, start,
    update,
};
use crate::configuration::Change;
use crate::database::history;

fn has_positions(cx: &TestAppContext) -> TestResult<bool> {
    Ok(block_on(cx.read(|app| {
        request(app, "test", |db, profile| {
            let matches = history::matches(&mut db.connection, profile, None, 0)?;
            let game = history::saved_history(&mut db.connection, profile, &matches.rows[0].id)?;
            Ok(game.players.iter().any(|player| {
                player.samples.iter().any(|sample| {
                    sample.values.position.is_some() && sample.values.is_alive.is_some()
                })
            }))
        })
    }))?)
}

#[test]
fn a_returned_replay_updates_stale_observations_while_imports_stay_paused() -> TestResult {
    let Some(demo) = Corpus::open_workspace()?.regression_demo()? else {
        return Ok(());
    };
    let root = tempfile::tempdir()?;
    let downloads = root.path().join("downloads");
    fs::create_dir(&downloads)?;
    let replay = downloads.join("match.dem");
    copy_replay(&demo.path, &replay)?;
    let mut cx = start(root.path())?;
    cx.update(|app| {
        update(app, &Change::BackfillMatches(false));
        add(app, downloads.clone());
    });
    settle(&mut cx)?;
    advance(&mut cx, reconcile::SETTLE)?;
    assert_eq!(saved(&cx)?, 1);
    assert!(has_positions(&cx)?);
    execute(&cx, "UPDATE matches SET data_revision = 1")?;
    execute(
        &cx,
        "UPDATE player_samples SET is_alive = NULL, position_x_units = NULL, position_y_units = NULL, position_z_units = NULL",
    )?;
    cx.update(|app| update(app, &Change::ProcessDirectories(false)));
    settle(&mut cx)?;
    advance(&mut cx, reconcile::RESCAN)?;
    assert!(!has_positions(&cx)?);
    cx.quit();

    let moved = root.path().join("elsewhere.dem");
    fs::rename(&replay, &moved)?;
    fs::write(downloads.join("pending.dem"), b"pending")?;
    let mut cx = start(root.path())?;
    cx.update(|app| update(app, &Change::BackfillMatches(true)));
    settle(&mut cx)?;
    assert_eq!(registrations(&cx)?.len(), 1);
    assert!(!has_positions(&cx)?);

    fs::rename(&moved, &replay)?;
    advance(&mut cx, reconcile::RESCAN)?;
    assert!(has_positions(&cx)?);
    assert_eq!(saved(&cx)?, 1);
    let registered = registrations(&cx)?;
    assert_eq!(registered.len(), 1);
    assert_eq!(std::path::Path::new(&registered[0].path), replay);
    assert!(registered[0].match_id.is_some());
    cx.quit();
    Ok(())
}

#[test]
fn pausing_during_settling_defers_the_first_attempt_until_imports_resume() -> TestResult {
    let root = tempfile::tempdir()?;
    let downloads = root.path().join("downloads");
    fs::create_dir(&downloads)?;
    fs::write(downloads.join("incomplete.dem"), b"PB")?;
    let mut cx = start(root.path())?;
    cx.update(|app| add(app, downloads));
    settle(&mut cx)?;
    cx.update(|app| update(app, &Change::ProcessDirectories(false)));
    settle(&mut cx)?;
    advance(&mut cx, reconcile::SETTLE)?;
    assert_eq!(registrations(&cx)?.len(), 0);
    cx.update(|app| update(app, &Change::ProcessDirectories(true)));
    settle(&mut cx)?;
    advance(&mut cx, reconcile::SETTLE)?;
    let first_attempt = registrations(&cx)?;
    assert_eq!(first_attempt.len(), 1);
    assert!(first_attempt[0].match_id.is_none());
    advance(&mut cx, reconcile::RESCAN)?;
    assert_eq!(registrations(&cx)?, first_attempt);
    cx.quit();
    Ok(())
}
