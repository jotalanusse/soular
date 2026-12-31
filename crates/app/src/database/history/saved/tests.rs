use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use diesel::connection::InstrumentationEvent;
use diesel::{Connection as _, RunQueryDsl as _, SqliteConnection, sql_query};
use soular_analysis::{GameTick, LobbyPlayerSlot, MatchId, MatchTeam};
use soular_test_support::{TemporaryDirectory, TestResult};

use super::saved_history;
use crate::database::history::{
    matches, saved_match, store_match,
    tests::{OBSERVED_POSITION, game},
};
use crate::database::{Database, DatabaseError, Result, preferences};
use crate::library::model::{MatchRecord, PlayerValues, RecordedName, Sample, TeamValues};

fn save(db: &mut SqliteConnection, profile: &str, record: &MatchRecord) -> Result<String> {
    db.immediate_transaction(|db| store_match(db, profile, record, MatchId(123), 100))
}

#[test]
fn saved_samples_keep_unknowns_and_resolve_victory_at_an_equal_elapsed_time() -> TestResult {
    let directory = TemporaryDirectory::new("saved-samples")?;
    let mut database = Database::open(directory.path())?;
    let db = &mut database.connection;
    let (profile, _) = preferences::load(db)?;
    let mut record = game();
    let first = &mut record.players[0];
    first.names.insert(
        0,
        RecordedName {
            tick: GameTick(1_000),
            name: "Later".to_owned(),
        },
    );
    first.samples.insert(
        0,
        Sample {
            tick: GameTick(record.victory_tick.0 - 1),
            elapsed_ms: record.duration_ms,
            values: PlayerValues {
                kills: Some(0),
                ..PlayerValues::default()
            },
        },
    );
    first.values = PlayerValues {
        kills: Some(1),
        deaths: Some(2),
        assists: Some(3),
        hero_damage: Some(4),
        hero_healing: Some(5),
        objective_damage: Some(6),
        last_hits: Some(7),
        net_worth: Some(8),
        distance_mm: Some(9_000_000_000),
        light_melee_hits: Some(10),
        heavy_melee_hits: Some(11),
        melee_parries: Some(12),
        incoming_melee_attacks: Some(13),
        times_parried: Some(14),
        bag_souls: Some(15),
        current_health: Some(16),
        max_health: Some(17),
        golden_statue_buffs: Some(18),
        bridge_buffs: Some(19),
        rejuvenators: Some(20),
        position: Some(OBSERVED_POSITION),
        is_alive: Some(true),
    };
    record.players[3].names.clear();
    record.players[3].hero_id = None;
    record.teams[0].samples.push(Sample {
        tick: GameTick(record.victory_tick.0 - 1),
        elapsed_ms: record.duration_ms,
        values: TeamValues { rifts_won: None },
    });
    record.teams[1].values.rifts_won = Some(2);
    let id = save(db, &profile, &record)?;
    let history = saved_history(db, &profile, &id)?;
    assert_eq!(history.players.len(), record.players.len());
    let player = &history.players[0];
    assert_eq!(player.slot, LobbyPlayerSlot(0));
    assert!(player.player_id.is_some());
    assert_eq!(player.hero_id, record.players[0].hero_id);
    assert_eq!(player.team, MatchTeam::Amber);
    assert_eq!(player.names.len(), 2);
    assert_eq!(player.names[0], record.players[0].names[1]);
    assert_eq!(player.names[1], record.players[0].names[0]);
    assert_eq!(player.samples.len(), 3);
    assert!(player.sample_at(29_999).is_none());
    assert_eq!(
        player.samples[0].values,
        record.players[0].samples[1].values
    );
    assert_eq!(player.samples[1].values.kills, Some(0));
    let final_sample = player
        .sample_at(record.duration_ms)
        .ok_or("missing victory")?;
    assert_eq!(final_sample.tick, record.victory_tick);
    assert_eq!(final_sample.values, record.players[0].values);
    let anonymous = &history.players[3];
    assert_eq!(anonymous.player_id, None);
    assert_eq!(anonymous.hero_id, None);
    assert_eq!(anonymous.names, []);
    assert_eq!(anonymous.samples.len(), 2);
    assert_eq!(history.teams[0].len(), 2);
    assert_eq!(history.teams[0][0].values.rifts_won, None);
    assert_eq!(history.teams[0][1].values.rifts_won, Some(1));
    assert_eq!(history.teams[1][0].values.rifts_won, Some(2));
    Ok(())
}

#[test]
fn saved_history_only_reads_active_members_of_the_requested_profile_and_match() -> TestResult {
    let directory = TemporaryDirectory::new("saved-visibility")?;
    let mut database = Database::open(directory.path())?;
    let db = &mut database.connection;
    let (profile, _) = preferences::load(db)?;
    let record = game();
    let id = save(db, &profile, &record)?;
    let other = saved_history(db, "other-profile", &id)?;
    assert!(other.players.is_empty() && other.teams.iter().all(Vec::is_empty));
    for statement in [
        "UPDATE match_players SET deleted_at = 1 WHERE lobby_player_slot = 1",
        "UPDATE match_teams SET deleted_at = 1 WHERE team = 3",
        "UPDATE players SET deleted_at = 1",
        "UPDATE player_names SET deleted_at = 1",
        "UPDATE player_samples SET deleted_at = 1 WHERE is_final = 0",
        "UPDATE team_samples SET deleted_at = 1",
    ] {
        sql_query(statement).execute(db)?;
    }
    let history = saved_history(db, &profile, &id)?;
    assert_eq!(history.players.len(), 1);
    let active = &history.players[0];
    assert_eq!(active.slot, LobbyPlayerSlot(0));
    assert_eq!(active.player_id, None);
    assert_eq!(active.names, []);
    assert_eq!(active.samples.len(), 1);
    assert_eq!(active.samples[0].tick, record.victory_tick);
    assert!(history.teams.iter().all(Vec::is_empty));

    assert_eq!(matches(db, &profile, None, 0)?.rows.len(), 1);
    assert_eq!(saved_match(db, &profile, MatchId(123))?.id, id);
    for table in ["profiles", "profile_matches", "matches"] {
        sql_query(format!("UPDATE {table} SET deleted_at = 1")).execute(db)?;
        assert!(matches(db, &profile, None, 0)?.rows.is_empty());
        assert!(matches!(
            saved_match(db, &profile, MatchId(123)),
            Err(DatabaseError::InvalidData)
        ));
        let hidden = saved_history(db, &profile, &id)?;
        assert!(hidden.players.is_empty());
        sql_query(format!("UPDATE {table} SET deleted_at = NULL")).execute(db)?;
    }
    Ok(())
}

#[test]
fn saved_history_uses_the_same_number_of_queries_for_more_players_and_samples() -> TestResult {
    let directory = TemporaryDirectory::new("saved-query-count")?;
    let mut database = Database::open(directory.path())?;
    let db = &mut database.connection;
    let (profile, _) = preferences::load(db)?;
    let mut record = game();
    let full = save(db, &profile, &record)?;
    record.players.truncate(1);
    record.players[0].samples.clear();
    record.match_id = Some(MatchId(124));
    let small =
        db.immediate_transaction(|db| store_match(db, &profile, &record, MatchId(124), 101))?;
    let query_count = Arc::new(AtomicUsize::default());
    let observed = Arc::clone(&query_count);
    db.set_instrumentation(move |event: InstrumentationEvent<'_>| {
        if matches!(event, InstrumentationEvent::StartQuery { .. }) {
            observed.fetch_add(1, Ordering::Relaxed);
        }
    });
    let few = saved_history(db, &profile, &small)?;
    let queries = query_count.swap(0, Ordering::Relaxed);
    assert_eq!(few.players.len(), 1);
    assert_eq!(few.players[0].samples.len(), 1);
    let many = saved_history(db, &profile, &full)?;
    assert_eq!(many.players.len(), 4);
    assert_eq!(many.players[0].samples.len(), 2);
    assert!(queries > 0);
    assert_eq!(query_count.load(Ordering::Relaxed), queries);
    Ok(())
}
