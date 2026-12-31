use soular_analysis::{MatchId, MatchTeam};
use soular_test_support::{TemporaryDirectory, TestResult};

use crate::database::history::{matches, player, saved_player, scoreboard};
use crate::database::tests::{legacy_opening, revert_through};
use crate::database::{Database, preferences};
use crate::library::records::PlayerOutcome;

use super::{game, match_start, save};

#[test]
fn reopening_an_older_match_preserves_match_history_order() -> TestResult {
    let directory = TemporaryDirectory::new("match-chronology")?;
    let mut database = Database::open(directory.path())?;
    let connection = &mut database.connection;
    let (profile, _) = preferences::load(connection)?;

    for (number, hour, opened_at) in [(101, 1, 100), (303, 0, 200), (202, 2, 300), (101, 1, 400)] {
        let mut replay = game();
        replay.match_id = Some(MatchId(number));
        replay.started_at = Some(match_start(hour));
        save(connection, &profile, &replay, opened_at)?;
    }

    let history = matches(connection, &profile, None, 0)?;
    let games = history
        .rows
        .iter()
        .map(|row| (row.match_id.0, row.started_at))
        .collect::<Vec<_>>();
    assert_eq!(
        games,
        [
            (202, Some(match_start(2))),
            (101, Some(match_start(1))),
            (303, Some(match_start(0))),
        ]
    );
    assert_eq!(history.rows[1].view_count, 2);
    assert_eq!(history.rows[1].last_opened_at, Some(400));
    Ok(())
}

#[test]
fn undated_games_count_towards_hero_totals_without_replacing_known_names() -> TestResult {
    let directory = TemporaryDirectory::new("undated-match")?;
    let mut database = Database::open(directory.path())?;
    let connection = &mut database.connection;
    let (profile, _) = preferences::load(connection)?;
    let mut replay = game();
    let known = save(connection, &profile, &replay, 100)?;
    let scores = scoreboard(connection, &profile, &known)?;
    let id = scores[0].player_id.as_deref().ok_or("missing player")?;

    replay.match_id = Some(MatchId(124));
    replay.started_at = None;
    replay.winner = Some(MatchTeam::Sapphire);
    replay.players[0].names[0].name = "Undated".to_owned();
    replay.players[0].values.deaths = None;
    replay.players[0].values.hero_damage = Some(100);
    let undated = save(connection, &profile, &replay, 200)?;

    let history = matches(connection, &profile, None, 0)?;
    assert_eq!(history.rows[0].id, known);
    assert_eq!(history.rows[1].id, undated);
    assert_eq!(history.rows[1].started_at, None);
    let career = saved_player(connection, &profile, id)?;
    assert_eq!(career.name.as_deref(), Some("Player 0"));
    assert_eq!((career.match_count, career.wins, career.losses), (2, 1, 1));

    let detail = player(connection, &profile, id)?;
    assert_eq!(detail.aliases, ["Player 0", "Undated"]);
    assert_eq!(detail.appearances[0].game.id, known);
    assert_eq!(detail.appearances[1].game.id, undated);
    assert_eq!(detail.appearances[1].outcome, PlayerOutcome::Loss);
    let record = detail.heroes[0].record;
    assert_eq!((record.match_count, record.wins, record.losses), (2, 1, 1));
    assert_eq!(
        detail.heroes[0].totals,
        [Some(4), None, None, None, None, None]
    );
    Ok(())
}

#[test]
fn upgrading_reads_the_matching_recording_without_reopening_or_reordering_files() -> TestResult {
    let Some(demo) = soular_corpus::Corpus::open_workspace()?.regression_demo()? else {
        return Ok(());
    };
    let directory = TemporaryDirectory::new("match-start-upgrade")?;
    let mut database = Database::open(directory.path())?;
    let connection = &mut database.connection;
    let (profile, _) = preferences::load(connection)?;
    let mut replay = game();
    replay.game_version = demo.manifest_entry.game_version;
    replay.match_id = Some(demo.manifest_entry.match_id);
    let id = save(connection, &profile, &replay, 100)?;
    replay.match_id = Some(MatchId(124));
    let other = save(connection, &profile, &replay, 300)?;
    revert_through(connection, "20261223000100")?;
    let path = demo.path.to_str().ok_or("missing fixture path")?;
    legacy_opening(connection, &profile, &id, path, 100)?;
    legacy_opening(connection, &profile, &id, "missing.dem", 200)?;
    legacy_opening(connection, &profile, &other, &format!("{path}.zst"), 300)?;
    drop(database);

    let mut database = Database::open(directory.path())?;
    let connection = &mut database.connection;
    let games = matches(connection, &profile, None, 0)?.rows;
    assert_eq!(games[0].id, id);
    assert_eq!(games[0].started_at, Some(1_794_433_697_000));
    assert_eq!(games[0].view_count, 1);
    assert_eq!(games[0].last_opened_at, Some(100));
    assert_eq!(games[1].id, other);
    assert_eq!(games[1].started_at, None);
    assert_eq!(games[1].last_opened_at, Some(300));
    Ok(())
}

#[test]
fn reimport_preserves_a_known_start_and_rejects_a_conflict() -> TestResult {
    let directory = TemporaryDirectory::new("match-start-conflict")?;
    let mut database = Database::open(directory.path())?;
    let connection = &mut database.connection;
    let (profile, _) = preferences::load(connection)?;
    let mut replay = game();
    save(connection, &profile, &replay, 100)?;
    replay.started_at = None;
    save(connection, &profile, &replay, 200)?;
    replay.started_at = Some(match_start(1));
    assert!(save(connection, &profile, &replay, 300).is_err());
    let games = matches(connection, &profile, None, 0)?.rows;
    assert_eq!(games[0].started_at, Some(match_start(0)));
    assert_eq!(games[0].view_count, 2);
    Ok(())
}
