use diesel::{RunQueryDsl as _, SqliteConnection, sql_query};
use soular_analysis::{BridgeBuffKind, GameTick, Lane, LobbyPlayerSlot, MatchId, MatchTeam};
use soular_test_support::{TemporaryDirectory, TestResult};

use crate::database::history::{saved_history, store_match, tests::game};
use crate::database::{
    Database, DatabaseError, Result, preferences, replays, tests::revert_through, watched::files,
};
use crate::library::model::{MatchRecord, ReplayFile, SavedEvent, SavedEventKind, StructureKind};

fn event(tick: u32, kind: SavedEventKind) -> SavedEvent {
    SavedEvent {
        tick: GameTick(tick),
        elapsed_ms: u64::from(tick) * 10,
        kind,
    }
}

fn pickup(slot: u32) -> SavedEvent {
    event(
        120,
        SavedEventKind::BridgeBuffCollected {
            buff: BridgeBuffKind::Survival,
            slot: LobbyPlayerSlot(slot),
        },
    )
}

fn save(db: &mut SqliteConnection, profile: &str, record: &MatchRecord) -> Result<String> {
    let id = record.match_id.ok_or(DatabaseError::InvalidData)?;
    db.immediate_transaction(|db| store_match(db, profile, record, id, 100))
}

#[test]
fn a_saved_timeline_keeps_source_order_within_each_tick_and_survives_replay_removal() -> TestResult
{
    let root = TemporaryDirectory::new("saved-timeline")?;
    let mut database = Database::open(root.path())?;
    let db = &mut database.connection;
    let (profile, _) = preferences::load(db)?;
    let mut record = game();
    record.events = vec![
        event(200, SavedEventKind::MidBossArrived),
        event(200, SavedEventKind::RejuvenatorDescending),
        event(250, SavedEventKind::RiftOpened),
        pickup(3),
    ];
    for kind in [
        StructureKind::Guardian,
        StructureKind::Walker,
        StructureKind::BaseGuardian,
        StructureKind::Shrine,
        StructureKind::PatronPhaseOne,
        StructureKind::PatronPhaseTwo,
    ] {
        record.events.push(event(
            300,
            SavedEventKind::Structure {
                owner: MatchTeam::Sapphire,
                lane: matches!(kind, StructureKind::Guardian | StructureKind::Walker)
                    .then_some(Lane(2)),
                kind,
            },
        ));
    }
    for buff in [
        BridgeBuffKind::Gun,
        BridgeBuffKind::Survival,
        BridgeBuffKind::Movement,
        BridgeBuffKind::Casting,
    ] {
        record
            .events
            .push(event(100, SavedEventKind::BridgeBuffArrived(buff)));
    }
    let id = save(db, &profile, &record)?;
    let path = root.path().canonicalize()?.join("fixture.dem");
    std::fs::write(&path, b"replay")?;
    let file = ReplayFile::read(path.clone())
        .ok_or("missing fixture")?
        .hashed(&std::sync::atomic::AtomicBool::new(false))?
        .ok_or("missing digest")?;
    files::register(db, &profile, None, &file, Some(&id), 100)?;
    let recordings = replays::for_match(db, &profile, &id)?;
    assert_eq!(recordings.len(), 1);
    assert!(recordings[0].is_present());
    std::fs::remove_file(path)?;
    assert!(!recordings[0].is_present());
    drop(database);
    let mut database = Database::open(root.path())?;
    let history = saved_history(&mut database.connection, &profile, &id)?;
    record.events.sort_by_key(|event| event.tick);
    assert_eq!(history.events, record.events);
    Ok(())
}

#[test]
fn reanalysis_replaces_events_atomically_and_rejects_a_collector_from_another_match() -> TestResult
{
    let root = TemporaryDirectory::new("event-reanalysis")?;
    let mut database = Database::open(root.path())?;
    let db = &mut database.connection;
    let (profile, _) = preferences::load(db)?;
    let mut record = game();
    save(db, &profile, &record)?;
    record.match_id = Some(MatchId(124));
    record.players.truncate(2);
    record.events = vec![pickup(0), pickup(1)];
    let id = save(db, &profile, &record)?;
    record.events = vec![event(100, SavedEventKind::RiftOpened)];
    assert_eq!(save(db, &profile, &record)?, id);
    assert_eq!(saved_history(db, &profile, &id)?.events, record.events);
    record.events = vec![pickup(0), pickup(3)];
    record.players[0].values.kills = Some(99);
    assert_eq!(save(db, &profile, &record), Err(DatabaseError::InvalidData));
    for tick in [record.first_tick.0 - 1, record.victory_tick.0 + 1] {
        record.events = vec![event(tick, SavedEventKind::MidBossArrived)];
        assert_eq!(save(db, &profile, &record), Err(DatabaseError::InvalidData));
    }
    let prior = saved_history(db, &profile, &id)?;
    assert_eq!(prior.events, [event(100, SavedEventKind::RiftOpened)]);
    assert_eq!(
        prior.players[0].samples.last().and_then(|s| s.values.kills),
        Some(2)
    );
    record.events.clear();
    save(db, &profile, &record)?;
    assert_eq!(saved_history(db, &profile, &id)?.events, []);
    Ok(())
}

#[test]
fn timeline_requires_an_active_match_and_active_owners_and_collectors() -> TestResult {
    let root = TemporaryDirectory::new("event-visibility")?;
    let mut database = Database::open(root.path())?;
    let db = &mut database.connection;
    let (profile, _) = preferences::load(db)?;
    let mut record = game();
    record.events = vec![
        pickup(0),
        pickup(2),
        event(
            200,
            SavedEventKind::Structure {
                owner: MatchTeam::Sapphire,
                kind: StructureKind::Shrine,
                lane: None,
            },
        ),
        event(300, SavedEventKind::RiftOpened),
        event(400, SavedEventKind::MidBossArrived),
    ];
    let id = save(db, &profile, &record)?;
    assert_eq!(saved_history(db, "other", &id)?.events, []);
    for statement in [
        "UPDATE match_players SET deleted_at = 1 WHERE lobby_player_slot = 0",
        "UPDATE match_teams SET deleted_at = 1 WHERE team = 3",
        "UPDATE match_events SET deleted_at = 1 WHERE tick = 300",
    ] {
        sql_query(statement).execute(db)?;
    }
    assert_eq!(
        saved_history(db, &profile, &id)?.events,
        [event(400, SavedEventKind::MidBossArrived)]
    );
    sql_query("UPDATE profile_matches SET deleted_at = 1").execute(db)?;
    assert_eq!(saved_history(db, &profile, &id)?.events, []);
    Ok(())
}

#[test]
fn upgrading_a_library_without_event_data_preserves_history_until_reanalysis() -> TestResult {
    let root = TemporaryDirectory::new("event-upgrade")?;
    let mut database = Database::open(root.path())?;
    let db = &mut database.connection;
    let (profile, _) = preferences::load(db)?;
    let mut record = game();
    let id = save(db, &profile, &record)?;
    revert_through(db, "20261223000600")?;
    drop(database);

    let mut upgraded = Database::open(root.path())?;
    let db = &mut upgraded.connection;
    let history = saved_history(db, &profile, &id)?;
    assert_eq!(history.players.len(), record.players.len());
    assert_eq!(history.events, []);
    record.events.push(pickup(1));
    save(db, &profile, &record)?;
    assert_eq!(saved_history(db, &profile, &id)?.events, record.events);
    Ok(())
}

#[test]
fn database_rejects_timeline_rows_with_a_payload_for_another_kind() -> TestResult {
    let root = TemporaryDirectory::new("event-payload")?;
    let mut database = Database::open(root.path())?;
    let db = &mut database.connection;
    let (profile, _) = preferences::load(db)?;
    let mut record = game();
    record.events.push(pickup(0));
    let id = save(db, &profile, &record)?;
    for column in [
        "kind = 'bridge_buff_arrived'",
        "kind = 'guardian'",
        "kind = 'rift_opened'",
        "owner_team = 2",
        "lane = 1",
        "bridge_buff = NULL",
        "bridge_buff = 'unknown'",
        "lobby_player_slot = NULL",
    ] {
        let result = sql_query(format!("UPDATE match_events SET {column}"))
            .execute(db)
            .map_err(DatabaseError::from);
        assert_eq!(result, Err(DatabaseError::InvalidData), "{column}");
    }
    assert_eq!(saved_history(db, &profile, &id)?.events, record.events);
    Ok(())
}
