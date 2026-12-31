use std::num::NonZeroUsize;

use diesel::{RunQueryDsl as _, sql_query};
use soular_analysis::{GameVersion, MatchId, MatchTeam};
use soular_test_support::{TemporaryDirectory, TestResult};

use super::{game, match_start, save};
use crate::database::history::{HISTORY_PAGES, match_page, matches, scoreboard};
use crate::database::{Database, preferences, replays, watched::files};
use crate::library::model::{ReplayFile, ReplayMap};
use crate::library::records::{MatchColumn, MatchList, MatchSort};

fn recording(key: u8) -> ReplayFile {
    ReplayFile {
        path: format!("match-{key}.dem").into(),
        path_key: vec![key; 32],
        sha256: Some([1; 32]),
        size_bytes: 512,
        modified_ns: 100,
    }
}

#[test]
fn a_match_page_loads_only_its_recordings_in_stable_preference_order() -> TestResult {
    let directory = TemporaryDirectory::new("visible-replays")?;
    let mut database = Database::open(directory.path())?;
    let db = &mut database.connection;
    let (profile, _) = preferences::load(db)?;
    for index in 0..=HISTORY_PAGES.page_size {
        let mut replay = game();
        replay.match_id = Some(MatchId(u64::try_from(index)? + 1));
        replay.started_at = Some(match_start(i64::try_from(index)?));
        save(db, &profile, &replay, 100)?;
    }
    let first = matches(db, &profile, None, 0)?;
    let last = matches(db, &profile, None, 1)?;
    assert_eq!(first.page_count, 2);
    assert_eq!(last.page_count, 2);
    let newest = &first.rows[0].id;
    let oldest = &last.rows[0].id;
    for (key, id, at) in [
        (1, newest, 1),
        (2, newest, 2),
        (3, newest, 2),
        (4, oldest, 3),
    ] {
        files::register(db, &profile, None, &recording(key), Some(id), at)?;
    }
    let visible = replays::for_matches(db, &profile, &first.rows)?;
    assert_eq!(visible.len(), 3);
    assert!(visible.iter().all(|file| file.match_id == *newest));
    assert_eq!(visible[2].path, "match-1.dem");
    assert!(visible[0].id < visible[1].id);
    let repeated = [first.rows[0].clone(), first.rows[0].clone()];
    assert!(replays::for_matches(db, &profile, &repeated)? == visible);
    assert!(replays::for_match(db, &profile, newest)? == visible);
    let older = replays::for_matches(db, &profile, &last.rows)?;
    assert_eq!(older.len(), 1);
    assert_eq!(older[0].match_id, *oldest);
    assert!(replays::for_matches(db, &profile, &[])?.is_empty());
    assert!(replays::for_matches(db, "other-profile", &first.rows)?.is_empty());
    sql_query(
        "UPDATE replays SET platform = CASE WHEN platform = 'linux' THEN 'macos' ELSE 'linux' END
         WHERE path = 'match-1.dem'",
    )
    .execute(db)?;
    sql_query("UPDATE replays SET deleted_at = 4 WHERE path = 'match-2.dem'").execute(db)?;
    let remaining = replays::for_matches(db, &profile, &first.rows)?;
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].path, "match-3.dem");
    assert!(replays::is_current(db, &profile, &remaining[0])?);
    sql_query("UPDATE profiles SET deleted_at = 5").execute(db)?;
    assert!(replays::for_matches(db, &profile, &first.rows)?.is_empty());
    assert!(replays::for_match(db, &profile, newest)?.is_empty());
    assert!(!replays::is_current(db, &profile, &remaining[0])?);
    Ok(())
}

#[test]
fn matches_sort_numeric_ids_and_displayed_values_before_paging_with_unknowns_last() -> TestResult {
    let directory = TemporaryDirectory::new("sorted-matches")?;
    let mut database = Database::open(directory.path())?;
    let db = &mut database.connection;
    let (profile, _) = preferences::load(db)?;
    let mut replay = game();
    replay.match_id = Some(MatchId(10));
    replay.map = ReplayMap::Unknown("Plaza".to_owned());
    replay.game_version = GameVersion(6820);
    replay.winner = Some(MatchTeam::Sapphire);
    save(db, &profile, &replay, 100)?;
    replay.match_id = Some(MatchId(2));
    replay.map = ReplayMap::Start;
    replay.game_version = GameVersion(6819);
    replay.started_at = Some(match_start(1));
    replay.duration_ms = 80_000;
    replay.winner = Some(MatchTeam::Amber);
    save(db, &profile, &replay, 100)?;
    let largest = u64::MAX;
    replay.match_id = Some(MatchId(largest));
    replay.map = ReplayMap::Missing;
    replay.game_version = GameVersion(6821);
    replay.started_at = None;
    replay.duration_ms = 40_000;
    replay.winner = None;
    save(db, &profile, &replay, 100)?;
    let page_size = NonZeroUsize::new(2).unwrap();
    for (column, ascending, descending) in [
        (MatchColumn::Match, [2, 10, largest], [largest, 10, 2]),
        (MatchColumn::Played, [10, 2, largest], [2, 10, largest]),
        (MatchColumn::Map, [2, 10, largest], [10, 2, largest]),
        (MatchColumn::Version, [2, 10, largest], [largest, 10, 2]),
        (MatchColumn::Duration, [largest, 10, 2], [2, 10, largest]),
        (MatchColumn::Winner, [2, 10, largest], [10, 2, largest]),
    ] {
        for (is_descending, expected) in [(false, ascending), (true, descending)] {
            let mut result = Vec::new();
            for first_row in [0, page_size.get()] {
                let list = MatchList {
                    sort: MatchSort {
                        column,
                        is_descending,
                    },
                    first_row,
                    player: None,
                };
                let page = match_page(db, &profile, &list, "", page_size)?;
                assert_eq!(page.page_count, 2);
                result.extend(page.rows.iter().map(|row| row.match_id.0));
            }
            assert_eq!(result, expected, "{column:?} descending={is_descending}");
        }
    }
    Ok(())
}

#[test]
fn match_search_uses_only_literal_ids_map_labels_and_participating_hero_names() -> TestResult {
    let directory = TemporaryDirectory::new("searched-matches")?;
    let mut database = Database::open(directory.path())?;
    let db = &mut database.connection;
    let (profile, _) = preferences::load(db)?;
    let mut replay = game();
    replay.map = ReplayMap::Start;
    let id = save(db, &profile, &replay, 100)?;
    let player = scoreboard(db, &profile, &id)?[0]
        .player_id
        .clone()
        .ok_or("missing player")?;
    replay.match_id = Some(MatchId(125));
    replay.started_at = Some(match_start(1));
    replay.map = ReplayMap::Unknown("Somewhere".to_owned());
    replay.players[0].steam_id = None;
    save(db, &profile, &replay, 100)?;
    replay.match_id = Some(MatchId(126));
    replay.players[0].hero_id = None;
    save(db, &profile, &replay, 100)?;
    let mut list = MatchList::default();
    let page_size = NonZeroUsize::new(3).unwrap();
    for (term, expected) in [
        ("23", vec![123]),
        ("  TowN  ", vec![123]),
        ("FeRnu", vec![125, 123]),
        ("start", Vec::new()),
        ("Player 0", Vec::new()),
        ("6819", Vec::new()),
        ("%", Vec::new()),
        ("_", Vec::new()),
        ("' OR 1=1", Vec::new()),
    ] {
        let page = match_page(db, &profile, &list, term, page_size)?;
        assert_eq!(
            page.rows
                .iter()
                .map(|game| game.match_id.0)
                .collect::<Vec<_>>(),
            expected,
            "{term}"
        );
    }
    list.player = Some(player);
    let filtered = match_page(db, &profile, &list, "Fernu", page_size)?;
    assert_eq!(filtered.rows.len(), 1);
    assert_eq!(filtered.rows[0].match_id, MatchId(123));
    Ok(())
}
