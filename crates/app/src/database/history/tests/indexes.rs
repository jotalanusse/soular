use diesel::sql_types::Text;
use diesel::{RunQueryDsl as _, SqliteConnection, sql_query};
use soular_analysis::{HeroId, MatchId};
use soular_test_support::{TemporaryDirectory, TestResult};

use crate::database::history::{matches, player, scoreboard};
use crate::database::{Database, migrations, preferences, tests::revert_through};

use super::{game, match_start, quantity, save};

fn check_keys(db: &mut SqliteConnection) -> TestResult {
    for (index, keys) in [
        ("matches_by_start", "started_at DESC,id"),
        ("matches_by_revision", "data_revision,id"),
        ("match_players_by_hero", "match_id,hero_id"),
        (
            "replays_by_match",
            "match_id,profile_id,platform,last_opened_at DESC,updated_at DESC,id",
        ),
        ("replays_by_digest", "sha256,profile_id"),
    ] {
        let sql = format!(
            "SELECT count(*) AS value FROM (
                SELECT group_concat(name || CASE WHEN [desc] THEN ' DESC' ELSE '' END, ',' ORDER BY seqno) AS fields
                FROM pragma_index_xinfo('{index}') WHERE [key]
             ) WHERE fields = '{keys}'"
        );
        assert_eq!(quantity(db, &sql)?, 1, "{index}");
    }
    assert_eq!(
        quantity(
            db,
            "SELECT count(*) AS value FROM sqlite_schema WHERE type = 'index'
        AND name IN ('profile_matches_by_open', 'match_players_by_game', 'replays_by_date')"
        )?,
        0
    );
    Ok(())
}

#[test]
fn populated_upgrade_restores_chronology_and_hero_queries_and_tracks_later_changes() -> TestResult {
    let root = TemporaryDirectory::new("index-upgrade")?;
    let mut database = Database::open(root.path())?;
    let db = &mut database.connection;
    check_keys(db)?;
    let (profile, _) = preferences::load(db)?;
    let mut replay = game();
    let first = save(db, &profile, &replay, 20)?;
    replay.match_id = Some(MatchId(456));
    replay.started_at = Some(match_start(5));
    replay.players[0].hero_id = None;
    let second = save(db, &profile, &replay, 10)?;
    let identity = scoreboard(db, &profile, &first)?[0]
        .player_id
        .clone()
        .ok_or("missing identity")?;
    revert_through(db, "20261223000500")?;
    assert_eq!(
        quantity(
            db,
            "SELECT count(*) AS value FROM sqlite_schema WHERE type='index'
        AND name IN ('profile_matches_by_open', 'match_players_by_game', 'replays_by_date')"
        )?,
        3
    );
    drop(database);

    let mut upgraded = Database::open(root.path())?;
    let db = &mut upgraded.connection;
    check_keys(db)?;
    let newest = matches(db, &profile, None, 0)?.rows.remove(0);
    assert_eq!(newest.id, second);
    let detail = player(db, &profile, &identity)?;
    assert_eq!(detail.appearances[0].score.hero_id, None);
    assert_eq!(detail.appearances[1].game.id, first);
    assert_eq!(detail.peers.len(), 2);

    replay.players[0].hero_id = Some(HeroId(9));
    save(db, &profile, &replay, 30)?;
    assert_eq!(
        player(db, &profile, &identity)?.appearances[0]
            .score
            .hero_id,
        Some(HeroId(9))
    );
    sql_query("UPDATE matches SET deleted_at = 40 WHERE id = ?")
        .bind::<Text, _>(&second)
        .execute(db)?;
    let remaining = matches(db, &profile, None, 0)?;
    assert_eq!(remaining.rows.len(), 1);
    assert_eq!(remaining.rows[0].id, first);
    assert_eq!(player(db, &profile, &identity)?.appearances.len(), 1);
    migrations::verify(db)?;
    Ok(())
}
