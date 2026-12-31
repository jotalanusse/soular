use std::num::NonZeroUsize;

use soular_analysis::{HeroId, MatchId, MatchTeam};
use soular_ids::SteamId;
use soular_test_support::{TemporaryDirectory, TestResult};

use crate::database::history::{
    HISTORY_PAGES, player_page, players, players_with_page_size, scoreboard,
};
use crate::database::{Database, preferences};
use crate::library::model::PlayerValues;
use crate::library::records::PerformanceColumn;
use crate::library::records::{PlayerColumn, PlayerSort};
use crate::table::Query;

use super::{game, save};

#[test]
fn player_columns_sort_independently_and_keep_missing_values_last_in_both_directions() -> TestResult
{
    let directory = TemporaryDirectory::new("player-columns")?;
    let mut database = Database::open(directory.path())?;
    let connection = &mut database.connection;
    let (profile, _) = preferences::load(connection)?;
    let mut game = game();
    game.players[3].steam_id = Some(SteamId(4));
    game.players[0].names[0].name = "zeta".to_owned();
    game.players[1].names[0].name = "alpha".to_owned();
    game.players[2].names.clear();
    game.players[3].names[0].name = "Delta".to_owned();
    game.players[3].values = PlayerValues::default();
    for (index, [kills, deaths, assists, damage, healing, net_worth]) in [
        [0, 3, 6, 30, 60, 123_455],
        [1, 2, 4, 40, 50, 123_454],
        [2, 4, 5, 20, 40, 123_456],
    ]
    .into_iter()
    .enumerate()
    {
        game.players[index].values = PlayerValues {
            kills: Some(kills),
            deaths: Some(deaths),
            assists: Some(assists),
            hero_damage: Some(damage),
            hero_healing: Some(healing),
            net_worth: Some(net_worth),
            ..PlayerValues::default()
        };
    }
    let id = save(connection, &profile, &game, 100)?;
    let scores = scoreboard(connection, &profile, &id)?;
    for (column, mut order) in [
        (PlayerColumn::Name, [1, 3, 0, 2]),
        (
            PlayerColumn::Performance(PerformanceColumn::Kills),
            [0, 1, 2, 3],
        ),
        (
            PlayerColumn::Performance(PerformanceColumn::Deaths),
            [1, 0, 2, 3],
        ),
        (
            PlayerColumn::Performance(PerformanceColumn::Assists),
            [1, 2, 0, 3],
        ),
        (
            PlayerColumn::Performance(PerformanceColumn::Damage),
            [2, 0, 1, 3],
        ),
        (
            PlayerColumn::Performance(PerformanceColumn::Healing),
            [2, 1, 0, 3],
        ),
        (
            PlayerColumn::Performance(PerformanceColumn::NetWorth),
            [1, 0, 2, 3],
        ),
    ] {
        for is_descending in [false, true] {
            if is_descending {
                order[..3].reverse();
            }
            let sort = PlayerSort {
                column,
                is_descending,
            };
            let page = players(connection, &profile, "", 0, sort)?;
            let ids = page
                .players
                .rows
                .iter()
                .map(|row| Some(row.id.as_str()))
                .collect::<Vec<_>>();
            assert_eq!(
                ids,
                order.map(|index: usize| scores[index].player_id.as_deref()),
                "{sort:?}"
            );
        }
    }
    Ok(())
}

#[test]
fn both_decimal_identifiers_sort_numerically_and_match_exactly_even_without_a_name() -> TestResult {
    let directory = TemporaryDirectory::new("player-identifiers")?;
    let mut database = Database::open(directory.path())?;
    let connection = &mut database.connection;
    let (profile, _) = preferences::load(connection)?;
    let mut game = game();
    let ids = [
        99,
        (1 << 32) + 10,
        u64::MAX,
        u64::MAX - u64::from(u32::MAX) + 9,
    ]
    .map(SteamId);
    for (player, id) in game.players.iter_mut().zip(ids) {
        player.steam_id = Some(id);
        player.names.clear();
    }
    save(connection, &profile, &game, 1)?;
    drop(database);
    let mut reopened = Database::open(directory.path())?;
    let connection = &mut reopened.connection;
    for (column, mut order) in [
        (PlayerColumn::SteamId, [0, 1, 3, 2]),
        (PlayerColumn::FriendCode, [3, 1, 0, 2]),
    ] {
        for is_descending in [false, true] {
            if is_descending {
                order.reverse();
            }
            let sort = PlayerSort {
                column,
                is_descending,
            };
            let page = players(connection, &profile, "", 0, sort)?;
            let actual = page.players.rows.iter().map(|player| player.steam_id);
            assert!(actual.eq(order.map(|index| ids[index])), "{sort:?}");
        }
    }
    let sort = PlayerSort::default();
    for (id, code) in ids.into_iter().zip([99, 10, u32::MAX, 9]) {
        for query in [id.to_string(), format!(" {code} ")] {
            let page = players(connection, &profile, &query, 0, sort)?;
            assert_eq!(page.total_count, 1);
            let player = &page.players.rows[0];
            assert_eq!(player.steam_id, id);
            assert_eq!(player.name, None);
            assert_eq!(player.matched_name, None);
        }
    }
    for query in ["1844674", "00010", "10.0", "1e1"] {
        assert_eq!(
            players(connection, &profile, query, 0, sort)?.total_count,
            0
        );
    }
    Ok(())
}

#[test]
fn scoped_search_only_matches_enabled_identifiers_and_aliases() -> TestResult {
    use PlayerColumn::{FriendCode, Name, SteamId as SteamIdColumn};

    let directory = TemporaryDirectory::new("player-search-scope")?;
    let mut database = Database::open(directory.path())?;
    let connection = &mut database.connection;
    let (profile, _) = preferences::load(connection)?;
    let mut game = game();
    let account = SteamId(727);
    let friend = SteamId((1 << 32) + 727);
    let alias_owner = SteamId(999);
    game.players[0].steam_id = Some(account);
    game.players[0].names[0].name = "Old 727".to_owned();
    game.players[1].steam_id = Some(friend);
    game.players[2].steam_id = Some(alias_owner);
    game.players[2].names[0].name = "Current 727".to_owned();
    save(connection, &profile, &game, 1)?;
    game.match_id = Some(MatchId(124));
    game.started_at = Some(super::match_start(1));
    game.players[0].names[0].name = "Current".to_owned();
    save(connection, &profile, &game, 2)?;

    let sort = PlayerSort {
        column: SteamIdColumn,
        is_descending: false,
    };
    let mut search = |columns: &'static [PlayerColumn]| {
        let query = Query::new(0, sort).search(" 727 ", columns);
        player_page(
            connection,
            &profile,
            &query,
            NonZeroUsize::new(HISTORY_PAGES.page_size).unwrap(),
        )
    };
    let ids = search(&[SteamIdColumn])?;
    assert_eq!(ids.total_count, 1);
    assert_eq!(ids.players.rows[0].steam_id, account);
    assert_eq!(ids.players.rows[0].matched_name, None);
    let names = search(&[Name])?;
    assert_eq!(names.total_count, 2);
    assert_eq!(
        names.players.rows[0].matched_name.as_deref(),
        Some("Old 727")
    );
    assert_eq!(names.players.rows[0].match_count, 2);
    assert_eq!(names.players.rows[1].steam_id, alias_owner);
    let codes = search(&[FriendCode])?;
    assert_eq!(codes.total_count, 2);
    assert_eq!(codes.players.rows[0].matched_name, None);
    assert_eq!(codes.players.rows[1].steam_id, friend);
    assert_eq!(search(&[Name, FriendCode])?.total_count, 3);
    assert_eq!(search(&[])?.total_count, 0);
    Ok(())
}

#[test]
fn total_net_worth_counts_each_final_reading_once_and_requires_every_match() -> TestResult {
    let directory = TemporaryDirectory::new("player-net-worth")?;
    let mut database = Database::open(directory.path())?;
    let connection = &mut database.connection;
    let (profile, _) = preferences::load(connection)?;
    let mut game = game();
    game.players[0].values.net_worth = Some(43_210);
    game.players[0].samples[0].values.net_worth = Some(23_400);
    game.players[1].values.net_worth = Some(1);
    game.players[2].values.net_worth = Some(0);
    save(connection, &profile, &game, 1)?;
    save(connection, &profile, &game, 2)?;
    game.match_id = Some(MatchId(124));
    game.players[0].values.net_worth = Some(50_001);
    game.players[1].values.net_worth = None;
    save(connection, &profile, &game, 3)?;
    let sort = PlayerSort {
        column: PlayerColumn::Performance(PerformanceColumn::NetWorth),
        ..PlayerSort::default()
    };
    let page = players(connection, &profile, "", 0, sort)?;
    let totals = page.players.rows.iter().map(|player| player.net_worth);
    assert!(totals.eq([Some(93_211), Some(0), None]));
    Ok(())
}

#[test]
fn the_filtered_count_and_damage_order_cover_the_entire_selection_before_paging() -> TestResult {
    let directory = TemporaryDirectory::new("player-sort-paging")?;
    let mut database = Database::open(directory.path())?;
    let connection = &mut database.connection;
    let (profile, _) = preferences::load(connection)?;
    let mut game = game();
    game.players[1].names[0].name = "Group regular".to_owned();
    game.players[1].values.hero_damage = Some(0);
    let visitors = u64::try_from(HISTORY_PAGES.page_size)? + 2;
    for number in 1..=visitors {
        game.match_id = Some(MatchId(number));
        game.players[0].steam_id = Some(SteamId(number));
        game.players[0].names[0].name = format!("Group {number}");
        game.players[0].values.hero_damage = Some(number);
        game.players[0].samples[0].values.hero_damage = Some(1_000 - number);
        save(connection, &profile, &game, 100)?;
    }
    let sort = PlayerSort {
        column: PlayerColumn::Performance(PerformanceColumn::Damage),
        ..PlayerSort::default()
    };
    let first = players(connection, &profile, " GROUP ", 0, sort)?;
    let last = players(connection, &profile, "group", 1, sort)?;
    let beyond = players(connection, &profile, "Group", 2, sort)?;
    for page in [&first, &last, &beyond] {
        assert_eq!(page.total_count, visitors + 1);
        assert_eq!(page.players.page_count, 2);
    }
    assert!(beyond.players.rows.is_empty());
    assert_eq!(first.players.rows.len(), HISTORY_PAGES.page_size);
    let damage = first
        .players
        .rows
        .iter()
        .chain(&last.players.rows)
        .map(|row| row.hero_damage);
    assert!(damage.eq((0..=visitors).rev().map(Some)));
    let size = NonZeroUsize::new(5).unwrap();
    let shorter = players_with_page_size(connection, &profile, "group", 4, sort, size)?;
    assert_eq!(shorter.players.page_count, 5);
    assert_eq!(shorter.total_count, visitors + 1);
    let damage = shorter.players.rows.iter().map(|row| row.hero_damage);
    assert!(damage.eq([Some(2), Some(1), Some(0)]));
    assert!(players(connection, &profile, "", usize::MAX, sort).is_err());
    Ok(())
}

#[test]
fn win_rate_sorts_by_the_fraction_of_decided_matches_and_unknown_rates_stay_last() -> TestResult {
    let directory = TemporaryDirectory::new("player-win-rate")?;
    let mut database = Database::open(directory.path())?;
    let connection = &mut database.connection;
    let (profile, _) = preferences::load(connection)?;
    for number in 1..=6 {
        let mut game = game();
        game.match_id = Some(MatchId(number));
        if number == 2 || number == 3 {
            game.players[0].steam_id = None;
        }
        if number == 2 {
            game.winner = Some(MatchTeam::Sapphire);
        }
        if number > 2 {
            game.players[2].steam_id = None;
        }
        if number == 4 {
            game.players[3].steam_id = Some(SteamId(4));
        }
        if number >= 4 {
            game.players[1].steam_id = None;
            game.winner = None;
        }
        save(connection, &profile, &game, i64::try_from(number)?)?;
    }
    for (column, is_descending, expected) in [
        (PlayerColumn::Matches, true, [4, 3, 2, 1]),
        (PlayerColumn::Matches, false, [1, 2, 3, 4]),
        (PlayerColumn::Wins, false, [1, 4, 2, 3]),
        (PlayerColumn::Wins, true, [3, 4, 2, 1]),
        (PlayerColumn::Losses, false, [4, 1, 3, 2]),
        (PlayerColumn::Losses, true, [3, 2, 4, 1]),
        (PlayerColumn::WinRate, false, [2, 3, 4, 1]),
        (PlayerColumn::WinRate, true, [4, 3, 2, 1]),
    ] {
        let sort = PlayerSort {
            column,
            is_descending,
        };
        let page = players(connection, &profile, "", 0, sort)?;
        let counts = page
            .players
            .rows
            .iter()
            .map(|row| row.match_count)
            .collect::<Vec<_>>();
        assert_eq!(counts, expected, "{sort:?}");
    }
    Ok(())
}

#[test]
fn hero_ties_and_aliases_follow_play_order_even_after_reopening() -> TestResult {
    let directory = TemporaryDirectory::new("player-sequence")?;
    let mut database = Database::open(directory.path())?;
    let connection = &mut database.connection;
    let (profile, _) = preferences::load(connection)?;
    let win = Some(MatchTeam::Amber);
    let loss = Some(MatchTeam::Sapphire);
    let observations = [
        (Some(9), win),
        (Some(9), None),
        (None, win),
        (Some(8), loss),
        (Some(8), None),
        (Some(9), win),
        (Some(8), win),
        (Some(10), loss),
    ];
    for (opening, index) in (0..observations.len()).rev().chain([0]).enumerate() {
        let mut game = game();
        let (hero, winner) = observations[index];
        game.match_id = Some(MatchId(200 - u64::try_from(index)?));
        game.started_at = Some(super::match_start(i64::try_from(index)?));
        game.winner = winner;
        game.players[0].hero_id = hero.map(HeroId);
        game.players[0].names[0].name = if index + 1 == observations.len() {
            "Current".to_owned()
        } else {
            format!("Past {index}")
        };
        game.players[1].hero_id = None;
        game.players[2].hero_id = (index == 0).then_some(HeroId(2));
        save(connection, &profile, &game, i64::try_from(opening)?)?;
    }
    let sort = PlayerSort::default();
    let page = players(connection, &profile, "pAst", 0, sort)?;
    assert_eq!(page.total_count, 1);
    let career = &page.players.rows[0];
    assert_eq!(career.name.as_deref(), Some("Current"));
    assert_eq!(career.matched_name.as_deref(), Some("Past 6"));
    assert_eq!(career.hero_id, Some(HeroId(8)));
    assert_eq!((career.match_count, career.wins, career.losses), (8, 4, 2));
    let current = players(connection, &profile, "CURRENT", 0, sort)?;
    assert_eq!(current.players.rows[0].matched_name, None);
    let unknown = players(connection, &profile, "Player 1", 0, sort)?;
    assert_eq!(unknown.players.rows[0].hero_id, None);
    let known = players(connection, &profile, "Player 2", 0, sort)?;
    assert_eq!(known.players.rows[0].hero_id, Some(HeroId(2)));
    Ok(())
}

#[test]
fn cached_careers_follow_reanalysis_profile_switches_and_external_commits() -> TestResult {
    use diesel::sql_types::Text;
    use diesel::{Connection as _, RunQueryDsl as _, SqliteConnection, sql_query};

    let root = TemporaryDirectory::new("career-invalidation")?;
    let mut database = Database::open(root.path())?;
    let connection = &mut database.connection;
    let (profile, _) = preferences::load(connection)?;
    let mut replay = game();
    replay.players[0].names[0].name = "Étoile".to_owned();
    let game_id = save(connection, &profile, &replay, 1)?;
    let scores = scoreboard(connection, &profile, &game_id)?;
    let owner = scores[0].player_id.as_deref().ok_or("missing owner")?;
    let other = crate::database::new_id();
    sql_query("INSERT INTO profiles (id, label, created_at, updated_at) VALUES (?, 'Other', 0, 0)")
        .bind::<Text, _>(&other)
        .execute(connection)?;
    let cache = &mut database.player_directory;
    assert_eq!(
        cache
            .get(connection, &profile)?
            .player(owner)?
            .name
            .as_deref(),
        Some("Étoile")
    );
    assert!(cache.get(connection, &other)?.player(owner).is_err());
    let original = cache.get(connection, &profile)?.player(owner)?;
    assert_eq!(original.match_count, 1);

    replay.players[0].values.kills = Some(41);
    replay.players[0]
        .names
        .push(crate::library::model::RecordedName {
            tick: soular_analysis::GameTick(20),
            name: "Lumière".to_owned(),
        });
    save(connection, &profile, &replay, 2)?;
    let directory = cache.get(connection, &profile)?;
    let query = Query::new(0, PlayerSort::default()).search("ÉTOI", &PlayerColumn::SEARCHABLE);
    let filtered = directory.page(&query, NonZeroUsize::MIN)?;
    assert_eq!(filtered.total_count, 1);
    let player = &filtered.players.rows[0];
    assert_eq!(player.match_count, 1);
    assert_eq!(player.kills, Some(41));
    assert_eq!(player.name.as_deref(), Some("Lumière"));
    assert_eq!(player.matched_name.as_deref(), Some("Étoile"));

    let path = root.path().join(crate::database::connection::FILE_NAME);
    let mut external = SqliteConnection::establish(path.to_str().ok_or("invalid test path")?)?;
    sql_query("UPDATE profile_matches SET deleted_at = 3 WHERE profile_id = ?")
        .bind::<Text, _>(&profile)
        .execute(&mut external)?;
    assert!(cache.get(connection, &profile)?.player(owner).is_err());
    Ok(())
}
