use diesel::connection::SimpleConnection as _;
use diesel::{RunQueryDsl as _, sql_query};
use soular_analysis::{MatchId, WorldPosition};
use soular_test_support::{TemporaryDirectory, TestResult};

use super::{OBSERVED_POSITION, game, quantity, save};
use crate::database::history::{MATCH_DATA_REVISION, saved_history, usage};
use crate::database::{Database, DatabaseError, preferences, tests::revert_through};

#[test]
fn upgrading_keeps_missing_observations_unknown_until_reanalysis() -> TestResult {
    let root = TemporaryDirectory::new("observation-upgrade")?;
    let mut database = Database::open(root.path())?;
    let db = &mut database.connection;
    let (profile, _) = preferences::load(db)?;
    let mut replay = game();
    replay.players[0].values.current_health = Some(700);
    replay.players[1].values.current_health = Some(0);
    let id = save(db, &profile, &replay, 100)?;
    revert_through(db, "20261229000200")?;
    assert_eq!(
        quantity(
            db,
            "SELECT count(*) AS value FROM pragma_table_info('player_samples')
             WHERE name IN ('position_x_units', 'position_y_units', 'position_z_units', 'is_alive')"
        )?,
        0
    );
    drop(database);

    let mut upgraded = Database::open(root.path())?;
    let db = &mut upgraded.connection;
    assert_eq!(
        quantity(db, "SELECT data_revision AS value FROM matches")?,
        1
    );
    let old = saved_history(db, &profile, &id)?;
    for (saved, source) in old.players.iter().zip(&replay.players) {
        assert_eq!(saved.samples[0].values, source.samples[0].values);
        assert_eq!(saved.samples[1].values, source.values);
    }

    replay.players[0].samples[0].values.position = Some(OBSERVED_POSITION);
    replay.players[0].values.is_alive = Some(true);
    replay.players[1].values.is_alive = Some(false);
    replay.players[2].values.position = Some(OBSERVED_POSITION);
    replay.players[2].values.is_alive = Some(true);
    assert_eq!(save(db, &profile, &replay, 200)?, id);
    assert_eq!(
        quantity(db, "SELECT data_revision AS value FROM matches")?,
        MATCH_DATA_REVISION
    );
    let refreshed = saved_history(db, &profile, &id)?;
    assert_eq!(refreshed.players.len(), replay.players.len());
    for (saved, source) in refreshed.players.iter().zip(&replay.players) {
        assert_eq!(saved.samples.len(), 2);
        assert_eq!(saved.samples[0], source.samples[0]);
        assert_eq!(saved.samples[1].values, source.values);
    }
    assert_eq!(usage(db, &profile)?.match_count, 1);
    Ok(())
}

#[test]
fn nonfinite_positions_roll_back_the_complete_reanalysis() -> TestResult {
    let root = TemporaryDirectory::new("observation-rollback")?;
    let mut database = Database::open(root.path())?;
    let db = &mut database.connection;
    let (profile, _) = preferences::load(db)?;
    let mut replay = game();
    replay.players[0].samples[0].values.position = Some(OBSERVED_POSITION);
    let id = save(db, &profile, &replay, 100)?;
    let original = saved_history(db, &profile, &id)?;
    replay.players[0].samples[0].values.position = None;
    for coordinate in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        replay.players[1].values.position = Some(WorldPosition {
            z_units: coordinate,
            ..OBSERVED_POSITION
        });
        assert_eq!(
            save(db, &profile, &replay, 200),
            Err(DatabaseError::InvalidData)
        );
        assert!(saved_history(db, &profile, &id)? == original);
    }
    assert_eq!(usage(db, &profile)?.view_count, 1);
    Ok(())
}

#[test]
fn partial_and_nonfinite_coordinates_are_rejected_on_write_and_read() -> TestResult {
    let root = TemporaryDirectory::new("invalid-observation")?;
    let mut database = Database::open(root.path())?;
    let db = &mut database.connection;
    let (profile, _) = preferences::load(db)?;
    let id = save(db, &profile, &game(), 100)?;
    assert!(
        sql_query("UPDATE player_samples SET is_alive = 2")
            .execute(db)
            .is_err()
    );
    for assignments in [
        "position_x_units = 5, position_y_units = NULL, position_z_units = NULL",
        "position_x_units = 0, position_y_units = 1e400, position_z_units = 0",
    ] {
        let update = format!("UPDATE player_samples SET {assignments}");
        assert!(sql_query(&update).execute(db).is_err());
        db.batch_execute("PRAGMA ignore_check_constraints = ON")?;
        sql_query(&update).execute(db)?;
        db.batch_execute("PRAGMA ignore_check_constraints = OFF")?;
        assert!(matches!(
            saved_history(db, &profile, &id),
            Err(DatabaseError::InvalidData)
        ));
    }
    Ok(())
}

#[test]
fn revision_upgrade_recognizes_only_persisted_pawn_observations() -> TestResult {
    let root = TemporaryDirectory::new("match-revision-upgrade")?;
    let mut database = Database::open(root.path())?;
    let db = &mut database.connection;
    let (profile, _) = preferences::load(db)?;
    for id in 1..=4 {
        let mut replay = game();
        replay.match_id = Some(MatchId(id));
        match id {
            1 => replay.players[0].values.current_health = Some(0),
            2 => replay.players[0].values.is_alive = Some(false),
            _ => replay.players[1].samples[0].values.position = Some(OBSERVED_POSITION),
        }
        save(db, &profile, &replay, 10)?;
    }
    assert_eq!(
        quantity(db, "SELECT min(data_revision) AS value FROM matches")?,
        MATCH_DATA_REVISION
    );
    revert_through(db, "20261229000300")?;
    sql_query(
        "UPDATE player_samples SET deleted_at = 15 WHERE match_player_id IN
         (SELECT p.id FROM match_players p JOIN matches m ON m.id = p.match_id
          WHERE m.valve_match_id = '4')",
    )
    .execute(db)?;
    drop(database);

    let mut upgraded = Database::open(root.path())?;
    let db = &mut upgraded.connection;
    for (id, expected) in [(1, 1), (2, 2), (3, 2), (4, 1)] {
        let sql =
            format!("SELECT data_revision AS value FROM matches WHERE valve_match_id = '{id}'");
        assert_eq!(quantity(db, &sql)?, expected);
    }
    assert!(
        sql_query("UPDATE matches SET data_revision = 0")
            .execute(db)
            .is_err()
    );
    assert_eq!(usage(db, &profile)?.view_count, 4);
    Ok(())
}

#[test]
fn older_writers_cannot_replace_newer_saved_data() -> TestResult {
    let root = TemporaryDirectory::new("future-match-revision")?;
    let mut database = Database::open(root.path())?;
    let db = &mut database.connection;
    let (profile, _) = preferences::load(db)?;
    let mut replay = game();
    let id = save(db, &profile, &replay, 10)?;
    let original = saved_history(db, &profile, &id)?;
    sql_query("UPDATE matches SET data_revision = data_revision + 1").execute(db)?;
    replay.players[0].values.kills = Some(30);
    assert_eq!(
        save(db, &profile, &replay, 20),
        Err(DatabaseError::InvalidData)
    );
    assert!(saved_history(db, &profile, &id)? == original);
    assert_eq!(usage(db, &profile)?.view_count, 1);
    Ok(())
}
