#[cfg(feature = "history-bench")]
mod benchmark;
mod chronology;
mod directory;
mod indexes;
mod observations;
mod profiles;
mod visible_matches;

use diesel::sql_types::{BigInt, Binary, Text};
use diesel::{QueryableByName, RunQueryDsl as _, SqliteConnection, sql_query};
use uuid::{Uuid, Variant, Version};

use soular_analysis::{
    GameTick, GameVersion, HeroId, Lane, LobbyPlayerSlot, MatchId, MatchTeam, WorldPosition,
};
use soular_ids::SteamId;
use soular_test_support::{TemporaryDirectory, TestResult};

use crate::database::{
    Database, DatabaseError, Result, link_player, linked_player, new_id, preferences,
};
use crate::library::model::{
    MatchRecord, PlayerRecord, PlayerValues, RecordedName, ReplayMap, Sample, TeamRecord,
    TeamValues,
};
use crate::library::records::{PlayerOutcome, PlayerSort};

use super::{
    matches, player, players, record, sampled_scoreboard, saved_player, scoreboard, unsigned,
};

pub(super) const OBSERVED_POSITION: WorldPosition = WorldPosition {
    x_units: 1024.125,
    y_units: -31.75,
    z_units: 0.0625,
};

pub(crate) struct Usage {
    pub(crate) view_count: u64,
    pub(crate) match_count: u64,
    pub(crate) tick_count: u64,
    pub(crate) duration_ms: u64,
}

#[derive(QueryableByName)]
struct UsageRow {
    #[diesel(sql_type = BigInt)]
    view_count: i64,
    #[diesel(sql_type = BigInt)]
    match_count: i64,
    #[diesel(sql_type = BigInt)]
    tick_count: i64,
    #[diesel(sql_type = BigInt)]
    duration_ms: i64,
}

#[derive(QueryableByName)]
struct Quantity {
    #[diesel(sql_type = BigInt)]
    value: i64,
}

#[derive(QueryableByName)]
struct SampleKey {
    #[diesel(sql_type = Binary)]
    id: Vec<u8>,
}

pub(crate) fn usage(connection: &mut SqliteConnection, profile_id: &str) -> Result<Usage> {
    let totals = sql_query(
        "SELECT COUNT(*) AS view_count, (SELECT COUNT(*) FROM profile_matches pm JOIN matches m ON m.id = pm.match_id
            WHERE pm.profile_id = ?1 AND pm.deleted_at IS NULL AND m.deleted_at IS NULL) AS match_count,
            COALESCE(SUM(tick_count), 0) AS tick_count, COALESCE(SUM(duration_ms), 0) AS duration_ms
         FROM replay_views WHERE profile_id = ?1 AND deleted_at IS NULL",
    )
    .bind::<Text, _>(profile_id)
    .get_result::<UsageRow>(connection)?;
    Ok(Usage {
        view_count: unsigned(totals.view_count)?,
        match_count: unsigned(totals.match_count)?,
        tick_count: unsigned(totals.tick_count)?,
        duration_ms: unsigned(totals.duration_ms)?,
    })
}

pub(crate) fn match_start(hour: i64) -> i64 {
    1_790_000_000_000 + hour * 3_600_000
}

pub(crate) fn game() -> MatchRecord {
    let players = (0_u32..4)
        .map(|slot| PlayerRecord {
            lobby_player_slot: LobbyPlayerSlot(slot),
            team: if slot < 2 {
                MatchTeam::Amber
            } else {
                MatchTeam::Sapphire
            },
            steam_id: (slot < 3).then_some(SteamId(76_561_197_960_265_729 + u64::from(slot))),
            hero_id: Some(HeroId(slot + 1)),
            original_lane: Some(Lane(1)),
            names: vec![RecordedName {
                tick: GameTick(10),
                name: format!("Player {slot}"),
            }],
            values: PlayerValues {
                kills: Some(2),
                deaths: Some(0),
                melee_parries: Some(1),
                incoming_melee_attacks: Some(3),
                ..PlayerValues::default()
            },
            samples: vec![Sample {
                tick: GameTick(1930),
                elapsed_ms: 30_000,
                values: PlayerValues {
                    kills: Some(1),
                    ..PlayerValues::default()
                },
            }],
        })
        .collect();
    MatchRecord {
        events: Vec::new(),
        match_id: Some(MatchId(123)),
        started_at: Some(match_start(0)),
        game_version: GameVersion(6819),
        map: ReplayMap::Midtown,
        server_name: Some("Test".to_owned()),
        build_number: Some(100),
        patch_version: Some(2),
        demo_version: Some("desktop".to_owned()),
        replay_tick_count: Some(4000),
        first_tick: GameTick(10),
        victory_tick: GameTick(3850),
        winner: Some(MatchTeam::Amber),
        tick_interval_seconds: 1.0 / 64.0,
        duration_ms: 60_000,
        players,
        teams: MatchTeam::ALL.map(|team| TeamRecord {
            team,
            values: TeamValues { rifts_won: Some(1) },
            samples: Vec::new(),
        }),
    }
}

fn quantity(connection: &mut SqliteConnection, query: &str) -> Result<i64> {
    Ok(sql_query(query).get_result::<Quantity>(connection)?.value)
}

fn save(
    connection: &mut SqliteConnection,
    profile: &str,
    game: &MatchRecord,
    opened_at: i64,
) -> Result<String> {
    connection.immediate_transaction(|connection| {
        record(connection, profile, game, &new_id(), opened_at)?.ok_or(DatabaseError::InvalidData)
    })
}

#[test]
fn reopened_match_replaces_final_and_sampled_values_but_counts_each_successful_open_once()
-> TestResult {
    let directory = TemporaryDirectory::new("reanalysis")?;
    let mut database = Database::open(directory.path())?;
    let connection = &mut database.connection;
    let (profile, _) = preferences::load(connection)?;
    let mut game = game();
    game.match_id = Some(MatchId(u64::MAX));
    let id = save(connection, &profile, &game, 100)?;
    let scores = scoreboard(connection, &profile, &id)?;
    let identity = scores[0].player_id.as_ref().ok_or("missing identity")?;
    assert_eq!(scores[0].values.kills, Some(2));
    assert_eq!(scores[0].values.deaths, Some(0));
    assert_eq!(scores[0].values.hero_healing, None);
    assert_eq!(scores[3].player_id, None);
    assert_eq!(scores[3].name.as_deref(), Some("Player 3"));
    assert_eq!(
        players(connection, &profile, "", 0, PlayerSort::default())?
            .players
            .rows
            .len(),
        3
    );

    for participant in &mut game.players {
        participant.samples.clear();
    }
    game.players[0].values.kills = Some(8);
    game.players[0].names[0].name = "Corrected".to_owned();
    game.teams[0].values.rifts_won = Some(3);
    game.started_at = None;
    let view = new_id();
    for _ in 0..2 {
        let saved = connection
            .immediate_transaction(|connection| record(connection, &profile, &game, &view, 200))?;
        assert_eq!(saved.as_ref(), Some(&id));
    }
    drop(database);
    let mut database = Database::open(directory.path())?;
    let connection = &mut database.connection;
    let history = matches(connection, &profile, None, 0)?;
    assert_eq!(history.rows.len(), 1);
    let saved = &history.rows[0];
    assert_eq!(saved.match_id, MatchId(u64::MAX));
    assert_eq!(saved.started_at, Some(match_start(0)));
    assert_eq!(saved.sample_interval_seconds.get(), 10);
    assert_eq!(saved.view_count, 2);
    assert_eq!(saved.last_opened_at, Some(200));
    assert_eq!(
        sampled_scoreboard(connection, &profile, &id, 30_000)?[0]
            .values
            .kills,
        None
    );
    assert_eq!(
        scoreboard(connection, &profile, &id)?[0].values.kills,
        Some(8)
    );
    let career = saved_player(connection, &profile, identity)?;
    assert_eq!((career.match_count, career.kills), (1, Some(8)));
    assert_eq!(
        player(connection, &profile, identity)?.aliases,
        ["Corrected"]
    );
    assert_eq!(
        quantity(
            connection,
            "SELECT SUM(rifts_won) AS value FROM team_samples"
        )?,
        4
    );
    let seen = usage(connection, &profile)?;
    assert_eq!((seen.view_count, seen.match_count), (2, 1));
    assert_eq!((seen.tick_count, seen.duration_ms), (7682, 120_000));
    Ok(())
}

#[test]
fn saved_scoreboard_never_uses_a_future_sample_or_player_name() -> TestResult {
    let directory = TemporaryDirectory::new("as-of")?;
    let mut database = Database::open(directory.path())?;
    let connection = &mut database.connection;
    let (profile, _) = preferences::load(connection)?;
    let mut game = game();
    game.players[0].names.push(RecordedName {
        tick: GameTick(1931),
        name: "Later".to_owned(),
    });
    let id = save(connection, &profile, &game, 100)?;
    for (elapsed, kills, name) in [
        (29_999, None, None),
        (30_000, Some(1), Some("Player 0")),
        (59_999, Some(1), Some("Player 0")),
        (60_000, Some(2), Some("Later")),
    ] {
        let scores = sampled_scoreboard(connection, &profile, &id, elapsed)?;
        assert_eq!(
            (scores[0].values.kills, scores[0].name.as_deref()),
            (kills, name)
        );
    }
    Ok(())
}

#[test]
fn player_history_follows_accounts_across_names_teams_and_unknown_results() -> TestResult {
    let directory = TemporaryDirectory::new("identities")?;
    let mut database = Database::open(directory.path())?;
    let connection = &mut database.connection;
    let (profile, _) = preferences::load(connection)?;
    let mut game = game();
    game.players[3].names[0].name = "Player 0".to_owned();
    save(connection, &profile, &game, 100)?;
    game.match_id = Some(MatchId(124));
    game.started_at = Some(match_start(1));
    game.players[0].names[0].name = "Renamed".to_owned();
    game.players[0].team = MatchTeam::Sapphire;
    game.players[0].values.hero_healing = Some(200);
    game.players[0].values.melee_parries = Some(4);
    game.players[0].values.incoming_melee_attacks = Some(5);
    save(connection, &profile, &game, 200)?;
    let rows = players(connection, &profile, "PLAYER 0", 0, PlayerSort::default())?
        .players
        .rows;
    assert_eq!(rows.len(), 1);
    let career = &rows[0];
    assert_eq!(career.name.as_deref(), Some("Renamed"));
    assert_eq!(career.matched_name.as_deref(), Some("Player 0"));
    assert_eq!(career.hero_id, Some(HeroId(1)));
    assert_eq!((career.match_count, career.wins, career.losses), (2, 1, 1));
    assert_eq!(career.kills, Some(4));
    assert_eq!(career.hero_healing, None);
    let pooled = sql_query("SELECT SUM(s.melee_parries) * 10000 / SUM(s.incoming_melee_attacks) AS value FROM player_appearances a
        JOIN player_samples s ON s.match_player_id = a.match_player_id AND s.is_final = 1
        WHERE a.profile_id = ? AND a.player_id = ?")
        .bind::<Text, _>(&profile).bind::<Text,_>(&career.id).get_result::<Quantity>(connection)?;
    assert_eq!(pooled.value, 6250);
    assert!(
        players(connection, &profile, "%", 0, PlayerSort::default())?
            .players
            .rows
            .is_empty()
    );
    let detail = player(connection, &profile, &career.id)?;
    assert_eq!(detail.aliases, ["Renamed", "Player 0"]);
    assert_eq!(detail.appearances[0].outcome, PlayerOutcome::Loss);
    assert_eq!(detail.appearances[1].outcome, PlayerOutcome::Win);
    assert_eq!(detail.teammates.len(), 2);
    assert_eq!(detail.opponents.len(), 2);
    let former = detail
        .opponents
        .iter()
        .find(|other| other.name.as_deref() == Some("Player 1"))
        .ok_or("missing previous teammate")?;
    let against = former.against;
    assert_eq!(
        (against.match_count, against.wins, against.losses),
        (1, 0, 1)
    );
    assert_eq!(
        detail
            .teammates
            .iter()
            .find(|other| other.id == former.id)
            .map(|other| other.with.wins),
        Some(1)
    );
    game.match_id = Some(MatchId(125));
    game.started_at = Some(match_start(2));
    game.winner = None;
    save(connection, &profile, &game, 300)?;
    let career = saved_player(connection, &profile, &career.id)?;
    assert_eq!((career.match_count, career.wins, career.losses), (3, 1, 1));
    assert_eq!(career.matched_name, None);
    let detail = player(connection, &profile, &career.id)?;
    assert_eq!(detail.appearances[0].outcome, PlayerOutcome::Unknown);
    let record = detail.heroes[0].record;
    assert_eq!((record.match_count, record.wins, record.losses), (3, 1, 1));
    Ok(())
}

#[test]
fn unidentified_replays_add_viewing_time_without_creating_fictitious_matches_or_players()
-> TestResult {
    let directory = TemporaryDirectory::new("anonymous")?;
    let mut database = Database::open(directory.path())?;
    let connection = &mut database.connection;
    let (profile, _) = preferences::load(connection)?;
    let mut game = game();
    game.match_id = None;
    assert!(record(connection, &profile, &game, &new_id(), 100)?.is_none());
    let seen = usage(connection, &profile)?;
    assert_eq!(
        (seen.view_count, seen.match_count, seen.duration_ms),
        (1, 0, 60_000)
    );
    assert!(
        players(connection, &profile, "", 0, PlayerSort::default())?
            .players
            .rows
            .is_empty()
    );
    Ok(())
}

#[test]
fn failed_reanalysis_preserves_scores_aliases_and_the_last_successful_opening() -> TestResult {
    let directory = TemporaryDirectory::new("rollback")?;
    let mut database = Database::open(directory.path())?;
    let connection = &mut database.connection;
    let (profile, _) = preferences::load(connection)?;
    let mut game = game();
    let id = save(connection, &profile, &game, 100)?;
    game.players[0].values.kills = Some(9);
    game.players[0].names.clear();
    game.players[3].values.net_worth = Some(u64::MAX);
    assert_eq!(
        save(connection, &profile, &game, 200),
        Err(DatabaseError::InvalidData)
    );
    let scores = scoreboard(connection, &profile, &id)?;
    assert_eq!(
        (scores[0].values.kills, scores[0].name.as_deref()),
        (Some(2), Some("Player 0"))
    );
    assert_eq!(usage(connection, &profile)?.view_count, 1);
    assert_eq!(
        matches(connection, &profile, None, 0)?.rows[0].last_opened_at,
        Some(100)
    );
    Ok(())
}

#[test]
fn shared_matches_preserve_profile_specific_aliases_and_account_links() -> TestResult {
    let directory = TemporaryDirectory::new("profile-isolation")?;
    let mut database = Database::open(directory.path())?;
    let connection = &mut database.connection;
    let (profile, _) = preferences::load(connection)?;
    let other = new_id();
    sql_query("INSERT INTO profiles (id, label, created_at, updated_at) VALUES (?, 'Other', 0, 0)")
        .bind::<Text, _>(&other)
        .execute(connection)?;
    let mut game = game();
    let id = save(connection, &profile, &game, 100)?;
    assert!(scoreboard(connection, &other, &id)?.is_empty());
    assert!(
        players(connection, &other, "", 0, PlayerSort::default())?
            .players
            .rows
            .is_empty()
    );
    let scores = scoreboard(connection, &profile, &id)?;
    let identity = scores[0].player_id.as_deref().ok_or("missing identity")?;
    link_player(connection, &profile, Some(identity))?;
    assert_eq!(save(connection, &other, &game, 200)?, id);
    game.match_id = Some(MatchId(124));
    game.started_at = Some(match_start(1));
    game.players[0].names[0].name = "Only here".to_owned();
    game.players[0].hero_id = Some(HeroId(9));
    game.winner = Some(MatchTeam::Sapphire);
    save(connection, &profile, &game, 300)?;
    let hidden = players(connection, &other, "Only here", 0, PlayerSort::default())?;
    assert_eq!(hidden.total_count, 0);
    let visible = saved_player(connection, &other, identity)?;
    assert_eq!(visible.name.as_deref(), Some("Player 0"));
    assert_eq!(visible.hero_id, Some(HeroId(1)));
    assert_eq!(
        (visible.match_count, visible.wins, visible.losses),
        (1, 1, 0)
    );
    assert_eq!(
        linked_player(connection, &profile)?.as_deref(),
        Some(identity)
    );
    assert_eq!(linked_player(connection, &other)?, None);
    assert_eq!(usage(connection, &profile)?.view_count, 2);
    assert_eq!(usage(connection, &other)?.view_count, 1);
    assert_eq!(scoreboard(connection, &other, &id)?.len(), 4);
    link_player(connection, &profile, None)?;
    assert_eq!(linked_player(connection, &profile)?, None);
    assert_eq!(usage(connection, &profile)?.match_count, 2);
    assert_eq!(usage(connection, &other)?.match_count, 1);
    Ok(())
}

#[test]
fn pages_preserve_every_player_and_match_once_including_ties() -> TestResult {
    let directory = TemporaryDirectory::new("paging")?;
    let mut database = Database::open(directory.path())?;
    let connection = &mut database.connection;
    let (profile, _) = preferences::load(connection)?;
    let mut game = game();
    let total = super::HISTORY_PAGES.page_size + 1;
    for index in 0..total {
        let number = u64::try_from(index)? + 1;
        game.match_id = Some(MatchId(number));
        game.players[0].steam_id = Some(SteamId(76_561_197_960_266_000 + number));
        save(connection, &profile, &game, i64::try_from(index)?)?;
    }
    let first_matches = matches(connection, &profile, None, 0)?;
    let last_matches = matches(connection, &profile, None, 1)?;
    assert_eq!(first_matches.page_count, 2);
    assert_eq!(last_matches.page_count, 2);
    assert_eq!(last_matches.rows.len(), 1);
    assert!(
        first_matches
            .rows
            .iter()
            .chain(&last_matches.rows)
            .is_sorted_by_key(|row| &row.id)
    );
    let ids = first_matches
        .rows
        .iter()
        .chain(&last_matches.rows)
        .map(|row| &row.id)
        .collect::<std::collections::HashSet<_>>();
    assert_eq!(ids.len(), total);

    let first = players(connection, &profile, "", 0, PlayerSort::default())?.players;
    let last = players(connection, &profile, "", 1, PlayerSort::default())?.players;
    assert_eq!(first.page_count, 2);
    assert_eq!(last.page_count, 2);
    assert_eq!(last.rows.len(), 3);
    assert!(
        first
            .rows
            .iter()
            .chain(&last.rows)
            .is_sorted_by_key(|row| (std::cmp::Reverse(row.match_count), &row.id))
    );
    let ids = first
        .rows
        .iter()
        .chain(&last.rows)
        .map(|row| &row.id)
        .collect::<std::collections::HashSet<_>>();
    assert_eq!(ids.len(), total + 2);
    let visitor = &last.rows[0].id;
    let filtered = matches(connection, &profile, Some(visitor), 0)?;
    assert_eq!(filtered.page_count, 1);
    assert_eq!(filtered.rows.len(), 1);
    let beyond = matches(connection, &profile, Some(visitor), 1)?;
    assert_eq!(beyond.page_count, 1);
    assert!(beyond.rows.is_empty());
    let unknown = matches(connection, &profile, Some("unknown"), 0)?;
    assert_eq!(unknown.page_count, 0);
    assert!(unknown.rows.is_empty());
    assert!(matches(connection, &profile, None, usize::MAX).is_err());
    Ok(())
}

#[test]
fn reanalysis_allows_missing_identity_and_tick_corrections_but_rejects_known_roster_conflicts()
-> TestResult {
    let directory = TemporaryDirectory::new("match-identity")?;
    let mut database = Database::open(directory.path())?;
    let connection = &mut database.connection;
    let (profile, _) = preferences::load(connection)?;
    let mut initial = game();
    initial.players[0].steam_id = None;
    initial.players[0].names.clear();
    initial.victory_tick = GameTick(3849);
    let id = save(connection, &profile, &initial, 100)?;
    assert!(
        scoreboard(connection, &profile, &id)?[0]
            .player_id
            .is_none()
    );
    assert_eq!(save(connection, &profile, &game(), 200)?, id);
    let scores = scoreboard(connection, &profile, &id)?;
    assert!(scores[0].player_id.is_some());
    assert_eq!(scores[0].name.as_deref(), Some("Player 0"));
    assert_eq!(
        matches(connection, &profile, None, 0)?.rows[0].tick_count,
        3841
    );
    let mut other_version = game();
    other_version.game_version = GameVersion(7000);
    let mut other_player = game();
    other_player.players[0].steam_id = Some(SteamId(76_561_197_960_266_000));
    let mut other_team = game();
    other_team.players[0].team = MatchTeam::Sapphire;
    let mut missing = game();
    missing.players.pop();
    let mut duplicate = game();
    duplicate.players[3].lobby_player_slot = LobbyPlayerSlot(1);
    let mut other_winner = game();
    other_winner.winner = Some(MatchTeam::Sapphire);
    let mut missing_account = game();
    missing_account.players[0].steam_id = None;
    let mut missing_hero = game();
    missing_hero.players[0].hero_id = None;
    for conflicting in [
        missing_account,
        missing_hero,
        other_version,
        other_player,
        other_team,
        missing,
        duplicate,
        other_winner,
    ] {
        assert_eq!(
            save(connection, &profile, &conflicting, 300),
            Err(DatabaseError::InvalidData)
        );
    }
    assert_eq!(usage(connection, &profile)?.view_count, 2);
    assert_eq!(
        scoreboard(connection, &profile, &id)?[0].player_id,
        scores[0].player_id
    );
    assert_eq!(
        quantity(connection, "SELECT COUNT(*) AS value FROM players")?,
        3
    );
    Ok(())
}

#[test]
fn every_sampled_primitive_has_its_own_column_and_the_final_value_stays_separate() -> TestResult {
    let directory = TemporaryDirectory::new("sampling")?;
    let mut database = Database::open(directory.path())?;
    let connection = &mut database.connection;
    let (profile, _) = preferences::load(connection)?;
    let mut game = game();
    game.players[0].samples[0].values = PlayerValues {
        kills: Some(1),
        deaths: Some(2),
        assists: Some(3),
        hero_damage: Some(4),
        hero_healing: Some(5),
        objective_damage: Some(6),
        last_hits: Some(7),
        net_worth: Some(8),
        distance_mm: Some(9),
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
    game.teams[0].samples.push(Sample {
        tick: GameTick(1930),
        elapsed_ms: 30_000,
        values: TeamValues {
            rifts_won: Some(21),
        },
    });
    save(connection, &profile, &game, 100)?;
    let observed = quantity(
        connection,
        "SELECT COUNT(*) AS value FROM player_samples s
        JOIN match_players p ON p.id = s.match_player_id
        WHERE p.lobby_player_slot = 0 AND s.is_final = 0 AND s.elapsed_ms = 30000 AND s.tick = 1930
        AND s.kills = 1 AND s.deaths = 2 AND s.assists = 3 AND s.hero_damage = 4
        AND s.hero_healing = 5 AND s.objective_damage = 6 AND s.last_hits = 7 AND s.net_worth = 8
        AND s.distance_mm = 9 AND s.light_melee_hits = 10 AND s.heavy_melee_hits = 11
        AND s.melee_parries = 12 AND s.incoming_melee_attacks = 13 AND s.times_parried = 14
        AND s.bag_souls = 15 AND s.current_health = 16 AND s.max_health = 17
        AND s.golden_statue_buffs = 18 AND s.bridge_buffs = 19 AND s.rejuvenators = 20
        AND s.position_x_units = 1024.125 AND s.position_y_units = -31.75 AND s.position_z_units = 0.0625
        AND s.is_alive = 1",
    )?;
    assert_eq!(observed, 1);
    let teams = quantity(
        connection,
        "SELECT COUNT(*) AS value FROM team_samples s
        JOIN match_teams t ON t.id = s.match_team_id
        WHERE t.team = 2 AND s.is_final = 0 AND s.elapsed_ms = 30000 AND s.tick = 1930
        AND s.rifts_won = 21",
    )?;
    assert_eq!(teams, 1);
    assert_eq!(
        quantity(
            connection,
            "SELECT COUNT(*) AS value FROM player_samples WHERE is_final = 1"
        )?,
        4
    );
    Ok(())
}

#[test]
fn deleted_players_teams_and_memberships_leave_no_visible_career_or_relationship() -> TestResult {
    let directory = TemporaryDirectory::new("inactive-participants")?;
    let mut database = Database::open(directory.path())?;
    let connection = &mut database.connection;
    let (profile, _) = preferences::load(connection)?;
    let id = save(connection, &profile, &game(), 100)?;
    let scores = scoreboard(connection, &profile, &id)?;
    let account = scores[0].player_id.as_deref().ok_or("missing identity")?;
    let teammate = scores[1].player_id.as_deref().ok_or("missing teammate")?;
    sql_query("UPDATE players SET deleted_at = 200 WHERE id = ?")
        .bind::<Text, _>(teammate)
        .execute(connection)?;
    let detail = player(connection, &profile, account)?;
    assert!(detail.teammates.is_empty());
    assert_eq!(detail.opponents.len(), 1);
    assert!(
        players(connection, &profile, "Player 1", 0, PlayerSort::default())?
            .players
            .rows
            .is_empty()
    );
    sql_query("UPDATE match_teams SET deleted_at = 300 WHERE team = 3").execute(connection)?;
    assert!(player(connection, &profile, account)?.opponents.is_empty());
    assert_eq!(
        players(connection, &profile, "", 0, PlayerSort::default())?
            .players
            .rows
            .len(),
        1
    );
    sql_query("UPDATE profile_matches SET deleted_at = 400").execute(connection)?;
    assert!(
        players(connection, &profile, "", 0, PlayerSort::default())?
            .players
            .rows
            .is_empty()
    );
    assert!(matches(connection, &profile, None, 0)?.rows.is_empty());
    assert!(scoreboard(connection, &profile, &id)?.is_empty());
    Ok(())
}

#[test]
fn matches_filtered_by_account_include_both_teams_and_exclude_same_name_accounts() -> TestResult {
    let directory = TemporaryDirectory::new("filtered-history")?;
    let mut database = Database::open(directory.path())?;
    let connection = &mut database.connection;
    let (profile, _) = preferences::load(connection)?;
    let mut game = game();
    let first = save(connection, &profile, &game, 100)?;
    let identity = scoreboard(connection, &profile, &first)?[0]
        .player_id
        .clone()
        .ok_or("missing account")?;
    game.match_id = Some(MatchId(124));
    game.started_at = Some(match_start(1));
    game.players[0].team = MatchTeam::Sapphire;
    save(connection, &profile, &game, 200)?;
    game.match_id = Some(MatchId(125));
    game.started_at = Some(match_start(2));
    game.players[0].steam_id = Some(SteamId(76_561_197_960_266_001));
    save(connection, &profile, &game, 300)?;
    let page = matches(connection, &profile, Some(&identity), 0)?;
    let ids = page
        .rows
        .into_iter()
        .map(|row| row.match_id.0)
        .collect::<Vec<_>>();
    assert_eq!(ids, [124, 123]);
    Ok(())
}

#[test]
fn aliases_follow_the_latest_observation_in_each_game_even_after_reopening() -> TestResult {
    let directory = TemporaryDirectory::new("alias-order")?;
    let mut database = Database::open(directory.path())?;
    let connection = &mut database.connection;
    let (profile, _) = preferences::load(connection)?;
    let mut game = game();
    game.players[0].names[0].tick = GameTick(3000);
    let first = save(connection, &profile, &game, 100)?;
    let identity = scoreboard(connection, &profile, &first)?[0]
        .player_id
        .clone()
        .ok_or("missing identity")?;
    game.match_id = Some(MatchId(124));
    game.started_at = Some(match_start(1));
    game.players[0].names[0].tick = GameTick(10);
    game.players[0].names.push(RecordedName {
        tick: GameTick(20),
        name: "Latest".to_owned(),
    });
    save(connection, &profile, &game, 200)?;
    game.players[0].names.clear();
    save(connection, &profile, &game, 300)?;
    assert_eq!(
        player(connection, &profile, &identity)?.aliases,
        ["Latest", "Player 0"]
    );
    assert_eq!(
        saved_player(connection, &profile, &identity)?
            .name
            .as_deref(),
        Some("Latest")
    );
    Ok(())
}

#[test]
fn dense_sample_keys_follow_insertion_order_across_participants_and_games() -> TestResult {
    let directory = TemporaryDirectory::new("sample-keys")?;
    let mut database = Database::open(directory.path())?;
    let connection = &mut database.connection;
    let (profile, _) = preferences::load(connection)?;
    let mut record = game();
    save(connection, &profile, &record, 100)?;
    record.match_id = Some(MatchId(124));
    save(connection, &profile, &record, 200)?;
    for table in ["player_samples", "team_samples"] {
        let keys = sql_query(format!("SELECT id FROM {table} ORDER BY rowid"))
            .load::<SampleKey>(connection)?;
        assert!(keys.len() > 1);
        for key in &keys {
            let id = Uuid::from_slice(&key.id)?;
            assert_eq!(id.get_variant(), Variant::RFC4122);
            assert_eq!(id.get_version(), Some(Version::SortRand));
        }
        assert!(keys.windows(2).all(|pair| pair[0].id < pair[1].id));
    }
    Ok(())
}

#[test]
fn upgrading_keeps_the_recorded_cadence_until_the_match_is_reanalyzed() -> TestResult {
    use diesel::connection::SimpleConnection as _;

    let root = TemporaryDirectory::new("sample-upgrade")?;
    let mut database = Database::open(root.path())?;
    let connection = &mut database.connection;
    let (profile, config) = preferences::load(connection)?;
    let mut record = game();
    let id = save(connection, &profile, &record, 100)?;
    connection.batch_execute("UPDATE matches SET sample_interval_seconds = 30")?;
    crate::database::tests::revert_through(connection, "20261221000400")?;
    connection.batch_execute("UPDATE profile_settings SET sample_interval_seconds = 1")?;
    drop(database);

    let mut database = Database::open(root.path())?;
    let connection = &mut database.connection;
    assert_eq!(preferences::load(connection)?, (profile.clone(), config));
    assert_eq!(
        quantity(
            connection,
            "SELECT COUNT(*) AS value FROM pragma_table_info('profile_settings') WHERE name = 'sample_interval_seconds'"
        )?,
        0
    );
    let previous = matches(connection, &profile, None, 0)?;
    assert_eq!(previous.rows[0].sample_interval_seconds.get(), 30);
    assert_eq!(previous.rows[0].started_at, None);
    assert_eq!(
        sampled_scoreboard(connection, &profile, &id, 10_000)?[0]
            .values
            .kills,
        None
    );
    assert_eq!(
        sampled_scoreboard(connection, &profile, &id, 30_000)?[0]
            .values
            .kills,
        Some(1)
    );

    for player in &mut record.players {
        player.samples[0].elapsed_ms = 10_000;
        player.samples[0].tick = GameTick(650);
    }
    assert_eq!(save(connection, &profile, &record, 200)?, id);
    let updated = matches(connection, &profile, None, 0)?;
    assert_eq!(updated.rows.len(), 1);
    assert_eq!(updated.rows[0].view_count, 2);
    assert_eq!(updated.rows[0].sample_interval_seconds.get(), 10);
    assert_eq!(updated.rows[0].started_at, record.started_at);
    assert_eq!(
        sampled_scoreboard(connection, &profile, &id, 10_000)?[0]
            .values
            .kills,
        Some(1)
    );
    Ok(())
}
