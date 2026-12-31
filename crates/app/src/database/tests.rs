use soular_test_support::{TemporaryDirectory, TestResult};

use super::{Database, history, new_id, preferences};
use crate::library::model::{MatchRecord, SavedHistory};

pub(crate) fn roundtrip(record: &MatchRecord) -> TestResult<Option<SavedHistory>> {
    let root = TemporaryDirectory::new("recorded-library")?;
    let mut db = Database::open(root.path())?;
    let connection = &mut db.connection;
    let (profile, _) = preferences::load(connection)?;
    let id = connection.immediate_transaction(|connection| {
        history::record(connection, &profile, record, &new_id(), 1)
    })?;
    assert_eq!(history::usage(connection, &profile)?.view_count, 1);
    let Some(id) = id else {
        assert!(record.match_id.is_none());
        return Ok(None);
    };
    let saved = history::saved_history(connection, &profile, &id)?;
    assert_eq!(saved.events, record.events);
    assert_eq!(saved.players.len(), record.players.len());
    for participant in &saved.players {
        let original = record
            .players
            .iter()
            .find(|player| player.lobby_player_slot == participant.slot)
            .ok_or("missing stored slot")?;
        let (victory, samples) = participant
            .samples
            .split_last()
            .ok_or("missing victory sample")?;
        assert_eq!(victory.tick, record.victory_tick);
        assert_eq!(victory.elapsed_ms, record.duration_ms);
        assert_eq!(victory.values, original.values);
        assert_eq!(samples.len(), original.samples.len());
        assert_eq!(samples, original.samples);
    }
    for team in &record.teams {
        let (victory, samples) = saved.teams[team.team.index()]
            .split_last()
            .ok_or("missing team victory sample")?;
        assert_eq!(victory.values, team.values);
        assert_eq!(samples, team.samples);
    }
    let scores = history::scoreboard(connection, &profile, &id)?;
    assert_eq!(scores.len(), record.players.len());
    let page = history::matches(connection, &profile, None, 0)?;
    assert_eq!(page.rows[0].started_at, record.started_at);
    assert_eq!(page.rows[0].sample_interval_seconds.get(), 10);
    let mut players = record.players.iter().collect::<Vec<_>>();
    players.sort_by_key(|p| (p.team, p.lobby_player_slot.0));
    for (score, player) in scores.iter().zip(players) {
        if score.name.as_deref()
            != player
                .names
                .iter()
                .rev()
                .find(|name| name.tick <= record.victory_tick)
                .map(|name| name.name.as_str())
        {
            return Err("recorded display name does not match the victory tick".into());
        }
        assert_eq!(score.team, player.team);
        assert_eq!(score.hero_id, player.hero_id);
        assert_eq!(score.player_id.is_some(), player.steam_id.is_some());
        assert_eq!(score.values, player.values);
    }
    Ok(Some(saved))
}

pub(super) fn revert_through(
    connection: &mut diesel::SqliteConnection,
    version: &str,
) -> TestResult {
    use diesel_migrations::MigrationHarness as _;

    loop {
        let reverted = connection
            .revert_last_migration(super::migrations::MIGRATIONS)
            .map_err(|error| error.to_string())?;
        if reverted == diesel::migration::MigrationVersion::from(version) {
            return Ok(());
        }
    }
}

pub(super) fn legacy_opening(
    connection: &mut diesel::SqliteConnection,
    profile: &str,
    match_id: &str,
    path: &str,
    opened_at: i64,
) -> TestResult {
    use diesel::RunQueryDsl as _;
    use diesel::sql_types::{BigInt, Text};

    diesel::sql_query(
        "INSERT INTO recent_replays
             (id, profile_id, platform, match_id, path, last_opened_at, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6, ?6)",
    )
    .bind::<Text, _>(new_id())
    .bind::<Text, _>(profile)
    .bind::<Text, _>(std::env::consts::OS)
    .bind::<Text, _>(match_id)
    .bind::<Text, _>(path)
    .bind::<BigInt, _>(opened_at)
    .execute(connection)?;
    Ok(())
}

#[test]
fn exclusive_owner_releases_on_close_and_backup_restores_a_standalone_library() -> TestResult {
    use super::DatabaseError;
    let root = TemporaryDirectory::new("backup-owner")?;
    let restore = TemporaryDirectory::new("backup-restore")?;
    let path = restore.path().join("soular.sqlite3");
    let mut db = Database::open(root.path())?;
    let (profile, _) = preferences::load(&mut db.connection)?;
    let game = history::tests::game();
    history::record(&mut db.connection, &profile, &game, &new_id(), 123)?;
    assert!(matches!(
        Database::open(root.path()),
        Err(DatabaseError::InUse)
    ));
    db.export(&path)?;
    history::record(&mut db.connection, &profile, &game, &new_id(), 456)?;
    assert_eq!(db.export(&path), Err(DatabaseError::Backup));
    drop(db);
    let mut reopened = Database::open(root.path())?;
    let current = history::matches(&mut reopened.connection, &profile, None, 0)?;
    assert_eq!(current.rows[0].view_count, 2);
    assert_eq!(current.rows[0].last_opened_at, Some(456));
    let mut restored = Database::open(restore.path())?;
    assert_eq!(preferences::load(&mut restored.connection)?.0, profile);
    let snapshot = history::matches(&mut restored.connection, &profile, None, 0)?;
    assert_eq!(snapshot.rows[0].view_count, 1);
    assert_eq!(snapshot.rows[0].last_opened_at, Some(123));
    Ok(())
}

#[test]
fn unknown_files_and_incompatible_migration_histories_are_never_reset() -> TestResult {
    use super::DatabaseError;
    use diesel::connection::SimpleConnection as _;
    let foreign = TemporaryDirectory::new("foreign-library")?;
    let path = foreign.path().join("soular.sqlite3");
    let bytes = b"unrelated file";
    std::fs::write(&path, bytes)?;
    assert!(matches!(
        Database::open(foreign.path()),
        Err(DatabaseError::Unrecognized)
    ));
    assert_eq!(std::fs::read(path)?, bytes);
    for sql in [
        "INSERT INTO __diesel_schema_migrations(version) VALUES ('99999999999999')",
        "DELETE FROM __diesel_schema_migrations WHERE version='20261221000200'",
    ] {
        let root = TemporaryDirectory::new("future-library")?;
        let path = root.path().join("soular.sqlite3");
        let mut db = Database::open(root.path())?;
        db.connection.batch_execute(sql)?;
        drop(db);
        let before = std::fs::read(&path)?;
        assert!(matches!(
            Database::open(root.path()),
            Err(DatabaseError::Unsupported)
        ));
        assert_eq!(std::fs::read(&path)?, before);
        assert!(!root.path().join("soular.pre-upgrade.sqlite3").exists());
    }
    Ok(())
}

fn legacy_preferences(
    connection: &mut diesel::SqliteConnection,
) -> TestResult<(String, bool, i32, bool)> {
    use super::preferences::schema::{application_settings as app, profile_settings as settings};
    use diesel::prelude::*;

    let (profile, collapsed, seconds) = app::table
        .filter(app::deleted_at.is_null())
        .select((
            app::active_profile_id,
            app::sidebar_collapsed,
            app::performance_range_seconds,
        ))
        .first::<(String, bool, i32)>(connection)?;
    let should_save = settings::table
        .filter(settings::profile_id.eq(&profile))
        .filter(settings::deleted_at.is_null())
        .select(settings::save_match_history)
        .first::<bool>(connection)?;
    Ok((profile, collapsed, seconds, should_save))
}

#[test]
fn migration_backs_up_the_previous_schema_and_preserves_user_choices() -> TestResult {
    use super::migrations;
    use diesel::{Connection as _, SqliteConnection};
    use diesel_migrations::MigrationHarness as _;
    let root = TemporaryDirectory::new("upgrade-library")?;
    let mut db = Database::open(root.path())?;
    let (profile, mut config) = preferences::load(&mut db.connection)?;
    config.is_sidebar_collapsed = true;
    preferences::save(&mut db.connection, &profile, &config)?;
    let before = legacy_preferences(&mut db.connection)?;
    db.connection
        .revert_last_migration(migrations::MIGRATIONS)
        .map_err(|e| e.to_string())?;
    drop(db);
    let mut updated = Database::open(root.path())?;
    assert!(!migrations::needs_upgrade(&mut updated.connection)?);
    assert_eq!(
        preferences::load(&mut updated.connection)?,
        (profile, config)
    );
    let copy = root.path().join("soular.pre-upgrade.sqlite3");
    let mut connection = SqliteConnection::establish(copy.to_str().ok_or("invalid test path")?)?;
    diesel::connection::SimpleConnection::batch_execute(&mut connection, "PRAGMA foreign_keys=ON")?;
    assert!(migrations::needs_upgrade(&mut connection)?);
    assert_eq!(legacy_preferences(&mut connection)?, before);
    Ok(())
}

#[test]
fn failed_schema_upgrade_keeps_the_old_ledger_and_data() -> TestResult {
    use super::{DatabaseError, migrations};
    use diesel::connection::SimpleConnection as _;
    let root = TemporaryDirectory::new("upgrade-rollback")?;
    let mut db = Database::open(root.path())?;
    preferences::load(&mut db.connection)?;
    let before = legacy_preferences(&mut db.connection)?;
    revert_through(&mut db.connection, "20261223000100")?;
    db.connection
        .batch_execute("ALTER TABLE matches ADD COLUMN started_at INTEGER")?;
    assert_eq!(
        migrations::apply(&mut db.connection),
        Err(DatabaseError::Migration)
    );
    assert!(migrations::needs_upgrade(&mut db.connection)?);
    db.connection
        .batch_execute("SELECT first_seen FROM player_appearances")?;
    assert_eq!(legacy_preferences(&mut db.connection)?, before);
    Ok(())
}

#[test]
fn replay_location_upgrade_preserves_verified_files_without_trusting_path_only_openings()
-> TestResult {
    use diesel::prelude::*;
    use diesel::sql_types::{BigInt, Binary, Nullable, Text};

    use super::{replays, watched};

    #[derive(QueryableByName)]
    struct Location {
        #[diesel(sql_type = Text)]
        path: String,
        #[diesel(sql_type = Nullable<BigInt>)]
        last_opened_at: Option<i64>,
    }

    let root = TemporaryDirectory::new("replay-location-upgrade")?;
    let mut database = Database::open(root.path())?;
    let connection = &mut database.connection;
    let (profile, _) = preferences::load(connection)?;
    let game = history::tests::game();
    let id = history::record(connection, &profile, &game, &new_id(), 100)?
        .ok_or("missing recorded match")?;
    let directory = watched::directories(connection, &profile, &[root.path().to_owned()])?
        .pop()
        .ok_or("missing watched directory")?;
    revert_through(connection, "20261229000100")?;
    let opened = "演示 'α'.dem";
    for (index, (name, source)) in [
        (opened, Some(&directory.id)),
        ("watched.dem", Some(&directory.id)),
        ("evicted.dem", None),
    ]
    .into_iter()
    .enumerate()
    {
        diesel::sql_query(
            "INSERT INTO replays (id, profile_id, platform, directory_id, match_id, path, path_key,
                 sha256, size_bytes, modified_ns, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 512, 777, 1, 150)",
        )
        .bind::<Text, _>(new_id())
        .bind::<Text, _>(&profile)
        .bind::<Text, _>(std::env::consts::OS)
        .bind::<Nullable<Text>, _>(source)
        .bind::<Text, _>(&id)
        .bind::<Text, _>(name)
        .bind::<Binary, _>(vec![u8::try_from(index)?; 32])
        .bind::<Binary, _>(vec![9_u8; 32])
        .execute(connection)?;
    }
    legacy_opening(connection, &profile, &id, opened, 100)?;
    legacy_opening(connection, &profile, &id, "unverified.dem", 200)?;
    drop(database);

    let mut upgraded = Database::open(root.path())?;
    let connection = &mut upgraded.connection;
    let locations = diesel::sql_query(
        "SELECT path, last_opened_at FROM replays ORDER BY last_opened_at DESC, path",
    )
    .load::<Location>(connection)?;
    assert_eq!(
        locations
            .iter()
            .map(|row| (row.path.as_str(), row.last_opened_at))
            .collect::<Vec<_>>(),
        [
            (opened, Some(100)),
            ("evicted.dem", None),
            ("watched.dem", None),
        ]
    );
    let files = replays::for_match(connection, &profile, &id)?;
    assert_eq!(files.len(), 3);
    assert_eq!(files[0].path, opened);
    assert_eq!(files[0].sha256, [9; 32]);
    assert_eq!(history::usage(connection, &profile)?.view_count, 1);
    assert_eq!(
        history::scoreboard(connection, &profile, &id)?.len(),
        game.players.len()
    );
    Ok(())
}
