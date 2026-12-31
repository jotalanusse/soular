use diesel::connection::SimpleConnection as _;
use diesel::prelude::*;
use soular_test_support::{TemporaryDirectory, TestResult};

use super::{load, save};
use crate::configuration::{Change, Configuration, UpdatePreferences};
use crate::database::{Database, DatabaseError, history, new_id, tests::revert_through, watched};
use crate::performance::HistoryRange;

fn assert_local_preferences_only(connection: &mut SqliteConnection) -> TestResult {
    #[derive(QueryableByName)]
    struct RetiredSettings {
        #[diesel(sql_type = diesel::sql_types::BigInt)]
        total: i64,
    }

    let retired = diesel::sql_query(
        "SELECT (SELECT count(*) FROM sqlite_schema WHERE name IN
            ('statistic_usage', 'statistic_selections', 'visibility_preferences', 'recent_replays'))
         + (SELECT count(*) FROM pragma_table_info('profile_settings') WHERE name IN
            ('remember_recent_replays', 'imports_paused', 'remember_dashboard', 'remember_statistic_usage', 'dashboard_page',
             'playback_speed_percent', 'formation_window_seconds', 'formation_radius_meters')) AS total",
    )
    .get_result::<RetiredSettings>(connection)?;
    assert_eq!(retired.total, 0);
    Ok(())
}

#[test]
fn local_preferences_round_trip_through_a_file_reopen() -> TestResult {
    let root = TemporaryDirectory::new("preferences")?;
    let mut database = Database::open(root.path())?;
    let connection = &mut database.connection;
    let (profile, mut expected) = load(connection)?;
    assert_local_preferences_only(connection)?;
    assert_eq!(expected, Configuration::default());
    assert!(expected.should_process_directories);
    assert!(expected.should_backfill_matches);
    assert_eq!(uuid::Uuid::try_parse(&profile)?.get_version_num(), 4);
    watched::change(connection, &profile, watched::Change::Discover(false))?;
    for change in [
        Change::SidebarCollapsed(true),
        Change::UpdatePrompts(UpdatePreferences {
            is_dialog_muted: true,
            skipped_version: Some("1.0.1".to_owned()),
        }),
        Change::PerformanceRange(HistoryRange::ALL[2]),
        Change::ProcessDirectories(false),
        Change::SaveMatchHistory(false),
        Change::BackfillMatches(false),
        Change::ProcessDirectories(true),
    ] {
        assert!(change.apply(&mut expected), "{change:?}");
        assert!(!change.apply(&mut expected), "{change:?}");
        save(connection, &profile, &expected)?;
        assert_eq!(load(connection)?.1, expected);
    }
    drop(database);
    let mut reopened = Database::open(root.path())?;
    assert!(!watched::should_discover(
        &mut reopened.connection,
        &profile
    )?);
    assert!(!expected.should_save_match_history);
    assert!(expected.should_process_directories);
    assert!(!expected.should_backfill_matches);
    assert_eq!(load(&mut reopened.connection)?, (profile, expected));
    Ok(())
}

#[test]
fn retiring_dashboard_settings_preserves_history_without_resuming_paused_imports() -> TestResult {
    let root = TemporaryDirectory::new("preferences-upgrade")?;
    let mut database = Database::open(root.path())?;
    let connection = &mut database.connection;
    let (profile, mut expected) = load(connection)?;
    expected.is_sidebar_collapsed = true;
    save(connection, &profile, &expected)?;
    let game = history::tests::game();
    let id = history::record(connection, &profile, &game, &new_id(), 123)?
        .ok_or("fixture has no match")?;
    revert_through(connection, "20261223000400")?;
    connection.batch_execute(
        "UPDATE profile_settings SET imports_paused=1, discover_replays=0,
             remember_statistic_usage=1, dashboard_page='comparison', playback_speed_percent=400;
         INSERT INTO statistic_usage
             (id, profile_id, statistic_key, selection_count, last_selected_at, created_at, updated_at)
             SELECT id, profile_id, 'kills', 7, 1, 1, 1 FROM profile_settings;
         INSERT INTO statistic_selections
             (id, profile_id, surface, statistic_key, window_seconds, created_at, updated_at)
             SELECT id, profile_id, 'trend', 'kills', 60, 1, 1 FROM profile_settings;
         INSERT INTO visibility_preferences
             (id, profile_id, category, entry_key, visible, created_at, updated_at)
             SELECT id, profile_id, 'map_layer', 'trails', 0, 1, 1 FROM profile_settings;",
    )?;
    drop(database);
    let mut reopened = Database::open(root.path())?;
    let connection = &mut reopened.connection;
    assert_local_preferences_only(connection)?;
    expected.should_save_match_history = false;
    assert_eq!(load(connection)?, (profile.clone(), expected));
    assert!(!watched::should_discover(connection, &profile)?);
    assert_eq!(
        history::scoreboard(connection, &profile, &id)?.len(),
        game.players.len()
    );
    Ok(())
}

#[test]
fn preferences_reject_another_profile_and_roll_back_partial_writes() -> TestResult {
    let root = TemporaryDirectory::new("preferences-rollback")?;
    let mut database = Database::open(root.path())?;
    let connection = &mut database.connection;
    let (profile, original) = load(connection)?;
    let changed = Configuration {
        is_sidebar_collapsed: true,
        should_save_match_history: false,
        should_process_directories: false,
        should_backfill_matches: false,
        ..Configuration::default()
    };
    assert_eq!(
        save(connection, &new_id(), &changed),
        Err(DatabaseError::InvalidData)
    );
    assert_eq!(load(connection)?.1, original);
    connection.batch_execute(
        "CREATE TEMP TRIGGER reject_settings BEFORE UPDATE ON profile_settings
         BEGIN SELECT RAISE(ABORT, 'profile write failed'); END",
    )?;
    assert!(save(connection, &profile, &changed).is_err());
    assert_eq!(load(connection)?.1, original);
    connection.batch_execute("DROP TRIGGER reject_settings")?;
    save(connection, &profile, &changed)?;
    assert_eq!(load(connection)?.1, changed);
    Ok(())
}
