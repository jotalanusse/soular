use diesel::sql_types::Text;
use diesel::{RunQueryDsl as _, sql_query};

use soular_analysis::{GameTick, HeroId, MatchId, MatchTeam};
use soular_ids::SteamId;
use soular_test_support::{TemporaryDirectory, TestResult};

use crate::database::history::{player, scoreboard};
use crate::database::{Database, new_id, preferences};
use crate::library::model::{PlayerValues, RecordedName};
use crate::library::records::{HeroRecord, Outcomes, PlayerOutcome};

use super::{OBSERVED_POSITION, game, match_start, save};

#[test]
fn hero_records_and_final_scores_follow_match_time_even_after_reanalysis() -> TestResult {
    let directory = TemporaryDirectory::new("hero-records")?;
    let mut database = Database::open(directory.path())?;
    let connection = &mut database.connection;
    let (profile, _) = preferences::load(connection)?;
    let mut replay = game();
    let win = Some(MatchTeam::Amber);
    let loss = Some(MatchTeam::Sapphire);
    for (index, winner) in [loss, None, win, loss, None, win, loss, win]
        .into_iter()
        .enumerate()
        .rev()
    {
        replay.match_id = Some(MatchId(u64::try_from(index)? + 1));
        replay.started_at = Some(match_start(i64::try_from(index)?));
        replay.winner = winner;
        let values = &mut replay.players[0].values;
        values.assists = Some(2);
        values.hero_healing = Some(10);
        values.hero_damage = Some(75);
        values.net_worth = Some(200);
        save(connection, &profile, &replay, 8 - i64::try_from(index)?)?;
    }
    replay.match_id = Some(MatchId(9));
    replay.started_at = Some(match_start(8));
    replay.players[0].hero_id = None;
    replay.winner = None;
    replay.players[0].values.hero_damage = None;
    save(connection, &profile, &replay, 9)?;
    replay.match_id = Some(MatchId(10));
    replay.started_at = Some(match_start(9));
    replay.players[0].hero_id = Some(HeroId(7));
    replay.players[0].names[0].name = "Latest".to_owned();
    let latest = save(connection, &profile, &replay, 10)?;
    let scores = scoreboard(connection, &profile, &latest)?;
    let id = scores[0].player_id.as_deref().ok_or("missing player")?;

    let mut first = game();
    first.match_id = Some(MatchId(1));
    first.winner = loss;
    first.players[0].values = PlayerValues {
        kills: Some(4),
        deaths: Some(3),
        assists: Some(5),
        hero_damage: Some(900),
        hero_healing: Some(0),
        net_worth: Some(450),
        ..PlayerValues::default()
    };
    let reopened = save(connection, &profile, &first, 11)?;
    let detail = player(connection, &profile, id)?;
    assert_eq!(detail.appearances.len(), 10);
    assert_eq!(detail.appearances[0].game.id, latest);
    assert_eq!(detail.appearances[0].score.name.as_deref(), Some("Latest"));
    let oldest = &detail.appearances[9];
    assert_eq!(oldest.game.id, reopened);
    assert_eq!(oldest.game.view_count, 2);
    assert_eq!(oldest.game.duration_ms, 60_000);
    assert_eq!(oldest.outcome, PlayerOutcome::Loss);
    let score = &oldest.score;
    assert_eq!(score.name.as_deref(), Some("Player 0"));
    assert_eq!(score.values, first.players[0].values);
    check_hero_records(&detail.heroes);
    Ok(())
}

fn check_hero_records(heroes: &[HeroRecord]) {
    assert_eq!(heroes.len(), 3);
    let most_played = &heroes[0];
    assert_eq!(most_played.hero_id, Some(HeroId(1)));
    assert_eq!(
        most_played.totals,
        [
            Some(18),
            Some(3),
            Some(19),
            Some(70),
            Some(1425),
            Some(1850)
        ]
    );
    assert_eq!(
        most_played.record,
        Outcomes {
            match_count: 8,
            wins: 3,
            losses: 3
        }
    );
    assert_eq!(heroes[1].hero_id, Some(HeroId(7)));
    assert_eq!(
        heroes[1].totals,
        [Some(2), Some(0), Some(2), Some(10), None, Some(200)]
    );
    assert_eq!(heroes[2].hero_id, None);
    assert_eq!(
        heroes[2].record,
        Outcomes {
            match_count: 1,
            wins: 0,
            losses: 0
        }
    );
}

#[test]
fn peer_counts_follow_the_viewed_player_and_exclude_other_profiles() -> TestResult {
    let directory = TemporaryDirectory::new("shared-history")?;
    let mut database = Database::open(directory.path())?;
    let connection = &mut database.connection;
    let (profile, _) = preferences::load(connection)?;
    let mut game = game();
    game.players[1].names.push(RecordedName {
        tick: GameTick(200),
        name: "Alias".into(),
    });
    let first = save(connection, &profile, &game, 80)?;
    let scores = scoreboard(connection, &profile, &first)?;
    let id = scores[0].player_id.as_deref().ok_or("missing player")?;
    let peer = scores[1].player_id.as_deref().ok_or("missing peer")?;
    game.match_id = Some(MatchId(124));
    game.started_at = Some(match_start(1));
    game.players[0].team = MatchTeam::Sapphire;
    game.players[0].hero_id = Some(HeroId(8));
    game.players[1].hero_id = None;
    game.players[1].names.pop();
    game.players[1].names[0].name = "Renamed".to_owned();
    save(connection, &profile, &game, 20)?;
    game.match_id = Some(MatchId(125));
    game.started_at = Some(match_start(2));
    game.players[1].team = MatchTeam::Sapphire;
    game.players[1].hero_id = Some(HeroId(9));
    game.winner = None;
    save(connection, &profile, &game, 30)?;
    save(connection, &profile, &game, 40)?;
    game.match_id = Some(MatchId(126));
    game.started_at = Some(match_start(3));
    let saved_identity = game.players[1].steam_id.take();
    save(connection, &profile, &game, 50)?;

    let other = new_id();
    sql_query("INSERT INTO profiles (id, label, created_at, updated_at) VALUES (?, 'Other', 0, 0)")
        .bind::<Text, _>(&other)
        .execute(connection)?;
    game.match_id = Some(MatchId(127));
    game.started_at = Some(match_start(4));
    game.players[1].steam_id = saved_identity;
    game.players[1].names[0].name = "Other library".to_owned();
    save(connection, &other, &game, 60)?;
    let detail = player(connection, &profile, id)?;
    assert_eq!(detail.appearances.len(), 4);
    assert_eq!(detail.peers.len(), 2);
    let partner = &detail.peers[1].partner;
    assert_eq!(partner.id, peer);
    assert_eq!(partner.name.as_deref(), Some("Renamed"));
    assert_eq!(partner.hero_id, Some(HeroId(9)));
    let with = partner.with;
    let against = partner.against;
    assert_eq!((with.match_count, with.wins, with.losses), (2, 1, 0));
    assert_eq!(
        (against.match_count, against.wins, against.losses),
        (1, 0, 1)
    );
    let shared = &detail.peers[1];
    let games = shared
        .games
        .iter()
        .map(|game| {
            let appearance = &detail.appearances[game.appearance];
            (
                appearance.game.match_id.0,
                game.is_teammate,
                appearance.score.hero_id,
                game.hero_id,
                appearance.outcome,
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        games,
        [
            (
                125,
                true,
                Some(HeroId(8)),
                Some(HeroId(9)),
                PlayerOutcome::Unknown
            ),
            (124, false, Some(HeroId(8)), None, PlayerOutcome::Loss),
            (
                123,
                true,
                Some(HeroId(1)),
                Some(HeroId(2)),
                PlayerOutcome::Win
            ),
        ]
    );
    Ok(())
}

#[test]
fn previews_use_the_top_five_per_side_and_link_to_the_full_peer_list() -> TestResult {
    let directory = TemporaryDirectory::new("peer-leaders")?;
    let mut database = Database::open(directory.path())?;
    let connection = &mut database.connection;
    let (profile, _) = preferences::load(connection)?;
    let mut game = game();
    let mut number = 0;
    for count in 1..=7 {
        game.players[1].steam_id = Some(SteamId(500 + count));
        game.players[2].steam_id = Some(SteamId(600 + count));
        for _ in 0..count {
            number += 1;
            game.match_id = Some(MatchId(number));
            save(connection, &profile, &game, 100)?;
        }
    }
    let latest = save(connection, &profile, &game, 200)?;
    let scores = scoreboard(connection, &profile, &latest)?;
    let id = scores[0].player_id.as_deref().ok_or("missing player")?;
    let detail = player(connection, &profile, id)?;
    assert_eq!(detail.peers.len(), 14);
    assert_eq!(
        detail
            .teammates
            .iter()
            .map(|p| p.with.match_count)
            .collect::<Vec<_>>(),
        [7, 6, 5, 4, 3]
    );
    assert_eq!(
        detail
            .opponents
            .iter()
            .map(|p| p.against.match_count)
            .collect::<Vec<_>>(),
        [7, 6, 5, 4, 3]
    );
    for peer in detail.teammates.iter().chain(&detail.opponents) {
        let full = &detail.peers[peer.position];
        assert_eq!(full.partner.id, peer.id);
        assert_eq!(
            u64::try_from(full.games.len())?,
            peer.with.match_count + peer.against.match_count
        );
    }
    Ok(())
}

#[test]
fn profile_uses_final_values_without_filling_unknowns_from_earlier_samples() -> TestResult {
    let directory = TemporaryDirectory::new("profile-final-values")?;
    let mut database = Database::open(directory.path())?;
    let connection = &mut database.connection;
    let (profile, _) = preferences::load(connection)?;
    let mut replay = game();
    let participant = &mut replay.players[0];
    participant.samples[0].values.distance_mm = Some(1_000);
    participant.samples[0].values.last_hits = Some(14);
    let expected = PlayerValues {
        distance_mm: Some(1_234_567),
        last_hits: None,
        objective_damage: Some(2_345),
        light_melee_hits: Some(23),
        heavy_melee_hits: Some(6),
        melee_parries: Some(2),
        incoming_melee_attacks: Some(18),
        times_parried: Some(0),
        bag_souls: Some(567),
        golden_statue_buffs: Some(12),
        bridge_buffs: Some(3),
        rejuvenators: Some(1),
        position: Some(OBSERVED_POSITION),
        is_alive: Some(false),
        ..participant.values
    };
    participant.values = expected;
    let saved = save(connection, &profile, &replay, 1)?;
    let scores = scoreboard(connection, &profile, &saved)?;
    let id = scores[0].player_id.as_deref().ok_or("missing player")?;
    let detail = player(connection, &profile, id)?;
    assert_eq!(detail.appearances.len(), 1);
    assert_eq!(detail.appearances[0].score.values, expected);
    Ok(())
}

#[test]
fn a_removed_final_sample_never_borrows_partial_values_or_another_games_name() -> TestResult {
    let directory = TemporaryDirectory::new("profile-no-final")?;
    let mut database = Database::open(directory.path())?;
    let connection = &mut database.connection;
    let (profile, _) = preferences::load(connection)?;
    let id = save(connection, &profile, &game(), 100)?;
    let scores = scoreboard(connection, &profile, &id)?;
    let player_id = scores[0].player_id.as_deref().ok_or("missing player")?;
    sql_query("UPDATE player_samples SET deleted_at = 200 WHERE is_final = 1")
        .execute(connection)?;
    let mut next = game();
    next.match_id = Some(MatchId(124));
    next.started_at = Some(match_start(1));
    next.players[0].names[0].name = "New name".to_owned();
    save(connection, &profile, &next, 300)?;
    let detail = player(connection, &profile, player_id)?;
    assert_eq!(detail.appearances.len(), 2);
    assert_eq!(
        detail.appearances[0].score.name.as_deref(),
        Some("New name")
    );
    let appearance = &detail.appearances[1];
    assert_eq!(appearance.score.name, None);
    assert_eq!(appearance.score.values, PlayerValues::default());
    assert_eq!(appearance.outcome, PlayerOutcome::Win);
    assert_eq!(detail.aliases, ["New name", "Player 0"]);
    Ok(())
}

#[test]
fn a_peers_identity_uses_their_most_played_hero_even_outside_shared_matches() -> TestResult {
    let directory = TemporaryDirectory::new("peer-identity")?;
    let mut database = Database::open(directory.path())?;
    let connection = &mut database.connection;
    let (profile, _) = preferences::load(connection)?;
    let mut game = game();
    let shared = save(connection, &profile, &game, 1)?;
    let scores = scoreboard(connection, &profile, &shared)?;
    let id = scores[0].player_id.as_deref().ok_or("missing player")?;
    game.players[0].steam_id = None;
    game.players[1].hero_id = Some(HeroId(9));
    for index in 1..=2 {
        game.match_id = Some(MatchId(index));
        game.started_at = Some(match_start(i64::try_from(index)?));
        save(connection, &profile, &game, 2)?;
    }
    let detail = player(connection, &profile, id)?;
    let teammate = &detail.teammates[0];
    assert_eq!(teammate.hero_id, Some(HeroId(9)));
    let peer = &detail.peers[teammate.position];
    assert_eq!(peer.partner.hero_id, teammate.hero_id);
    assert_eq!(peer.games.len(), 1);
    assert_eq!(peer.games[0].hero_id, Some(HeroId(2)));
    Ok(())
}
