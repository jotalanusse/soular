use std::io::{self, Write as _};
use std::num::NonZeroUsize;
use std::time::{Duration, Instant};

use diesel::connection::SimpleConnection as _;
use diesel::sql_types::Text;
use diesel::{QueryableByName, RunQueryDsl as _, SqliteConnection, sql_query};

use soular_analysis::{GameTick, HeroId, LobbyPlayerSlot, MatchId, MatchTeam};
use soular_ids::SteamId;
use soular_test_support::{TemporaryDirectory, TestResult};

use crate::database::history::{
    match_page, matches, player_detail,
    players::{Directory, DirectoryCache},
    sampled_scoreboard, saved_history, saved_match, scoreboard, usage,
};
use crate::database::{Database, Result, preferences, replays};
use crate::library::model::{
    HISTORY_INTERVAL_SECONDS, MatchRecord, PlayerRecord, PlayerValues, RecordedName, Sample,
    TeamRecord, TeamValues,
};
use crate::library::records::{MatchList, PerformanceColumn, PlayerColumn, PlayerSort};
use crate::table::Query;

use super::{OBSERVED_POSITION, game, quantity, save};

const HOUR_SECONDS: u32 = 3600;
const MATCHES: u32 = 2000;
const OPENED_AT: i64 = 1_797_897_600_000;

#[derive(QueryableByName)]
struct Plan {
    #[diesel(sql_type = Text)]
    detail: String,
}

fn values(seconds: u32) -> PlayerValues {
    let elapsed = u64::from(seconds);
    PlayerValues {
        kills: Some(elapsed / 210),
        deaths: Some(elapsed / 300),
        assists: Some(elapsed / 93),
        hero_damage: Some(elapsed * 15),
        hero_healing: Some(elapsed * 7),
        objective_damage: Some(elapsed * 4),
        last_hits: Some(elapsed / 9),
        net_worth: Some(elapsed * 21),
        distance_mm: Some(elapsed * 5700),
        light_melee_hits: Some(elapsed / 41),
        heavy_melee_hits: Some(elapsed / 77),
        melee_parries: Some(elapsed / 190),
        incoming_melee_attacks: Some(elapsed / 49),
        times_parried: Some(elapsed / 144),
        bag_souls: Some(elapsed * 2),
        current_health: Some(480 + elapsed / 2),
        max_health: Some(540 + elapsed),
        golden_statue_buffs: Some(elapsed / 131),
        bridge_buffs: Some(elapsed / 470),
        rejuvenators: Some(elapsed / 1600),
        position: Some(OBSERVED_POSITION),
        is_alive: Some(true),
    }
}

fn team_values(seconds: u32) -> TeamValues {
    TeamValues {
        rifts_won: Some(u64::from(seconds) / 1200),
    }
}

fn samples<T>(seconds: u32, project: fn(u32) -> T) -> Vec<Sample<T>> {
    (0..seconds / HISTORY_INTERVAL_SECONDS)
        .map(|sample| {
            let elapsed = sample * HISTORY_INTERVAL_SECONDS;
            Sample {
                tick: GameTick(elapsed * 64),
                elapsed_ms: u64::from(elapsed) * 1000,
                values: project(elapsed),
            }
        })
        .collect()
}

fn simulation(seconds: u32) -> MatchRecord {
    let players = (0..12)
        .map(|slot| PlayerRecord {
            lobby_player_slot: LobbyPlayerSlot(slot),
            team: if slot < 6 {
                MatchTeam::Amber
            } else {
                MatchTeam::Sapphire
            },
            steam_id: None,
            hero_id: Some(HeroId(slot + 1)),
            original_lane: None,
            names: Vec::new(),
            values: values(seconds),
            samples: samples(seconds, values),
        })
        .collect();
    MatchRecord {
        replay_tick_count: Some(usize::try_from(seconds * 64).unwrap() + 1),
        first_tick: GameTick(0),
        victory_tick: GameTick(seconds * 64),
        duration_ms: u64::from(seconds) * 1000,
        players,
        teams: MatchTeam::ALL.map(|team| TeamRecord {
            team,
            values: team_values(seconds),
            samples: samples(seconds, team_values),
        }),
        ..game()
    }
}

fn assign_roster(record: &mut MatchRecord, index: u32) {
    record.match_id = Some(MatchId(u64::from(index) + 1));
    record.started_at = Some(super::match_start(i64::from(index)));
    for participant in &mut record.players {
        let slot = participant.lobby_player_slot.0;
        let account = match slot {
            0 => 0,
            1 => 1 + index % 8,
            _ => 9 + (index * 10 + slot - 2) % 6000,
        };
        participant.steam_id = Some(SteamId(76_561_197_960_265_729 + u64::from(account)));
        participant.names = vec![RecordedName {
            tick: GameTick(0),
            name: format!("Player {account}"),
        }];
    }
}

fn database_size(connection: &mut SqliteConnection) -> Result<i64> {
    quantity(
        connection,
        "SELECT page_count * page_size AS value FROM pragma_page_count, pragma_page_size",
    )
}

fn measure<T>(label: &str, mut query: impl FnMut() -> Result<T>) -> TestResult {
    let mut durations = [Duration::ZERO; 11];
    for duration in &mut durations {
        let start = Instant::now();
        let result = query()?;
        *duration = start.elapsed();
        std::hint::black_box(result);
    }
    let first = durations[0];
    durations[1..].sort_unstable();
    writeln!(
        io::stdout().lock(),
        "{label}: first {first:?}, warm median {:?}, max {:?}",
        (durations[5] + durations[6]) / 2,
        durations[10]
    )?;
    Ok(())
}

fn explain(connection: &mut SqliteConnection) -> TestResult {
    let projection = Directory::projection();
    for step in sql_query(format!("EXPLAIN QUERY PLAN {projection}"))
        .bind::<Text, _>("profile")
        .load::<Plan>(connection)?
    {
        writeln!(io::stdout().lock(), "{}", step.detail)?;
    }
    let recordings = format!(
        "{} AND r.match_id IN ('game') ORDER BY r.match_id, r.last_opened_at DESC, r.updated_at DESC, r.id",
        replays::RECORDINGS
    );
    for step in sql_query(format!("EXPLAIN QUERY PLAN {recordings}"))
        .bind::<Text, _>("profile")
        .bind::<Text, _>(std::env::consts::OS)
        .load::<Plan>(connection)?
    {
        writeln!(io::stdout().lock(), "{}", step.detail)?;
    }
    let source = matches::PROFILE_MATCHES;
    let date =
        format!("SELECT m.id FROM {source} ORDER BY m.started_at DESC NULLS LAST, m.id LIMIT 20");
    for step in sql_query(format!("EXPLAIN QUERY PLAN {date}"))
        .bind::<Text, _>("profile")
        .load::<Plan>(connection)?
    {
        writeln!(io::stdout().lock(), "{}", step.detail)?;
    }
    for query in [
        "SELECT s.kills FROM player_appearances a JOIN player_samples s ON s.match_player_id = a.match_player_id
         AND s.is_final = 1 AND s.deleted_at IS NULL WHERE a.profile_id = 'profile' AND a.player_id = 'player'",
        "SELECT kills FROM player_samples WHERE match_player_id = 'participant' AND elapsed_ms <= 600000
         AND deleted_at IS NULL ORDER BY elapsed_ms DESC, is_final DESC LIMIT 1",
        "SELECT 1 FROM match_players WHERE match_id = 'game' AND hero_id IN (1, 2) AND deleted_at IS NULL",
        "SELECT kind FROM match_events WHERE match_id = 'game' AND deleted_at IS NULL ORDER BY tick, ordinal",
    ] {
        for step in sql_query(format!("EXPLAIN QUERY PLAN {query}")).load::<Plan>(connection)? {
            writeln!(io::stdout().lock(), "{}", step.detail)?;
        }
    }
    Ok(())
}

#[test]
#[ignore = "file-backed storage benchmark"]
fn one_hour() -> TestResult {
    let _logging = crate::logging::benchmark();
    let directory = TemporaryDirectory::new("history-hour")?;
    let mut database = Database::open(directory.path())?;
    let connection = &mut database.connection;
    let (profile, _) = preferences::load(connection)?;
    let baseline = database_size(connection)?;
    let mut game = simulation(HOUR_SECONDS);
    assign_roster(&mut game, 0);
    let start = Instant::now();
    let id = save(connection, &profile, &game, OPENED_AT)?;
    let elapsed = start.elapsed();
    let size = database_size(connection)?;
    let rows = quantity(
        connection,
        "SELECT (SELECT COUNT(*) FROM player_samples) + (SELECT COUNT(*) FROM team_samples) AS value",
    )?;
    assert_eq!(
        rows,
        i64::from(HOUR_SECONDS / HISTORY_INTERVAL_SECONDS + 1) * 14
    );
    assert_eq!(scoreboard(connection, &profile, &id)?.len(), 12);
    writeln!(
        io::stdout().lock(),
        "{} s interval: {rows} samples, {baseline} baseline bytes, {size} total bytes, {} added bytes, {elapsed:?} write",
        HISTORY_INTERVAL_SECONDS,
        size - baseline
    )?;
    Ok(())
}

#[test]
#[ignore = "file-backed benchmark with 2,000 matches"]
fn large_library() -> TestResult {
    let _logging = crate::logging::benchmark();
    let directory = TemporaryDirectory::new("history-scale")?;
    let mut database = Database::open(directory.path())?;
    let connection = &mut database.connection;
    let (profile, _) = preferences::load(connection)?;
    let mut game = simulation(HOUR_SECONDS / 2);
    let start = Instant::now();
    for index in 0..MATCHES {
        assign_roster(&mut game, index);
        save(connection, &profile, &game, OPENED_AT + i64::from(index))?;
        if (index + 1).is_multiple_of(250) {
            writeln!(
                io::stdout().lock(),
                "{} games, {} bytes, {:?} elapsed",
                index + 1,
                database_size(connection)?,
                start.elapsed()
            )?;
        }
    }
    writeln!(
        io::stdout().lock(),
        "{MATCHES} half-hour matches at {} s: {:?} build, {} bytes",
        HISTORY_INTERVAL_SECONDS,
        start.elapsed(),
        database_size(connection)?
    )?;
    add_recordings(connection, &profile)?;
    measure_library(&mut database, &profile)?;
    let start = Instant::now();
    database
        .connection
        .batch_execute("PRAGMA optimize=0x10002")?;
    writeln!(
        io::stdout().lock(),
        "Planner maintenance {:?}",
        start.elapsed()
    )?;
    measure_library(&mut database, &profile)
}

fn add_recordings(connection: &mut SqliteConnection, profile: &str) -> TestResult {
    let start = Instant::now();
    let count = sql_query(
        "INSERT INTO replays(id, profile_id, platform, path, path_key, sha256, size_bytes,
                modified_ns, match_id, created_at, updated_at)
         SELECT id, ?1, ?2, id || '.dem', randomblob(32), randomblob(32), 512, 100, id, 100, 100
         FROM matches",
    )
    .bind::<Text, _>(profile)
    .bind::<Text, _>(std::env::consts::OS)
    .execute(connection)?;
    assert_eq!(count, usize::try_from(MATCHES)?);
    writeln!(
        io::stdout().lock(),
        "{count} recordings: {:?} write, {} total bytes",
        start.elapsed(),
        database_size(connection)?
    )?;
    Ok(())
}

fn measure_library(database: &mut Database, profile: &str) -> TestResult {
    let connection = &mut database.connection;
    let page_size = NonZeroUsize::new(super::super::HISTORY_PAGES.page_size).unwrap();
    let page = matches(connection, profile, None, 0)?;
    let first = &page.rows[0];
    assert_eq!(
        replays::for_matches(connection, profile, &page.rows)?.len(),
        page.rows.len()
    );
    measure("single recording", || {
        replays::for_match(connection, profile, &first.id)
    })?;
    measure("page recordings", || {
        replays::for_matches(connection, profile, &page.rows)
    })?;
    measure("last match page", || {
        matches(connection, profile, None, page.page_count - 1)
    })?;
    measure("hero search", || {
        match_page(
            connection,
            profile,
            &MatchList::default(),
            "Abrams",
            page_size,
        )
    })?;
    measure("directory rebuild", || {
        DirectoryCache::default()
            .get(connection, profile)
            .map(|_| ())
    })?;
    let scores = scoreboard(connection, profile, &first.id)?;
    let account = scores[0].player_id.as_deref().ok_or("missing player")?;
    assert_eq!(usage(connection, profile)?.match_count, u64::from(MATCHES));
    measure("usage", || usage(connection, profile))?;
    measure("matches", || matches(connection, profile, None, 0))?;
    measure("player matches", || {
        matches(connection, profile, Some(account), 0)
    })?;
    let visitor = scores[2].player_id.as_deref().ok_or("missing visitor")?;
    measure("visitor matches", || {
        matches(connection, profile, Some(visitor), 0)
    })?;
    measure("match metadata", || {
        saved_match(connection, profile, first.match_id)
    })?;
    measure("saved history", || {
        saved_history(connection, profile, &first.id)
    })?;
    measure("scoreboard", || scoreboard(connection, profile, &first.id))?;
    measure("scoreboard at 10min", || {
        sampled_scoreboard(connection, profile, &first.id, 600_000)
    })?;
    let directory = &mut database.player_directory;
    let mut page = |name: &str, sort: PlayerSort| {
        let query = Query::new(0, sort).search(name, &PlayerColumn::SEARCHABLE);
        directory.get(connection, profile)?.page(&query, page_size)
    };
    measure("players", || page("", PlayerSort::default()))?;
    assert_eq!(page("", PlayerSort::default())?.total_count, 6009);
    for (label, column, is_descending) in [
        ("players by name", PlayerColumn::Name, false),
        (
            "players by damage",
            PlayerColumn::Performance(PerformanceColumn::Damage),
            true,
        ),
    ] {
        let sort = PlayerSort {
            column,
            is_descending,
        };
        measure(label, || page("", sort))?;
    }
    measure("search", || page("Player 42", PlayerSort::default()))?;
    measure("account totals", || {
        directory.get(connection, profile)?.player(account).cloned()
    })?;
    assert_eq!(
        directory
            .get(connection, profile)?
            .player(account)?
            .match_count,
        u64::from(MATCHES)
    );
    measure("relationships", || {
        let records = directory.get(connection, profile)?;
        player_detail(connection, profile, records, account)
    })?;
    explain(connection)?;
    Ok(())
}
