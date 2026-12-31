use std::num::{NonZeroU32, NonZeroUsize};

use diesel::sql_types::{BigInt, Integer, Nullable, Text};
use diesel::sqlite::Sqlite;
use diesel::{QueryableByName, RunQueryDsl as _, SqliteConnection, sql_query};
use soular_analysis::{GameVersion, HeroId, MatchId, MatchTeam};
use soular_game_data::Gameplay;
use soular_ids::Team;

use crate::database::{DatabaseError, Result, timing};
use crate::library::model::ReplayMap;
use crate::library::records::{MatchColumn, MatchList, MatchSort, Page, SavedMatch, Score};

use super::samples::PlayerValuesRow;
use super::{Pagination, unsigned};

pub(super) const PROFILE_MATCHES: &str = "matches m WHERE m.deleted_at IS NULL
    AND EXISTS (SELECT 1 FROM profiles p WHERE p.id = ?1 AND p.deleted_at IS NULL)
    AND EXISTS (
        SELECT 1 FROM profile_matches pm WHERE pm.profile_id = ?1 AND pm.match_id = m.id
        AND pm.deleted_at IS NULL)";

pub(super) const MATCH_COLUMNS: &str =
    "m.id, m.valve_match_id, m.game_version, m.map_name, m.sample_interval_seconds,
        m.winner, m.duration_ms, m.victory_tick - m.first_tick + 1 AS tick_count,
        m.server_name, m.build_number, m.started_at, (SELECT MAX(v.opened_at) FROM replay_views v
            WHERE v.profile_id = ?1 AND v.match_id = m.id AND v.deleted_at IS NULL) AS last_opened_at,
        (SELECT COUNT(*) FROM replay_views v
            WHERE v.profile_id = ?1 AND v.match_id = m.id AND v.deleted_at IS NULL) AS view_count";

pub(super) const SCORE_COLUMNS: &str =
    "(SELECT n.name FROM player_names n WHERE n.match_player_id = s.match_player_id AND n.tick <= s.tick
        AND n.deleted_at IS NULL ORDER BY n.tick DESC LIMIT 1) AS name,
        s.kills, s.deaths, s.assists, s.hero_damage, s.hero_healing, s.objective_damage,
        s.last_hits, s.net_worth, s.distance_mm, s.light_melee_hits, s.heavy_melee_hits,
        s.melee_parries, s.incoming_melee_attacks, s.times_parried, s.bag_souls,
        s.current_health, s.max_health, s.golden_statue_buffs, s.bridge_buffs, s.rejuvenators,
        s.position_x_units, s.position_y_units, s.position_z_units, s.is_alive";

const MAP_LABEL: &str =
    "CASE WHEN m.map_name IN ('dl_midtown', 'start') THEN 'Midtown' ELSE m.map_name END";

#[derive(QueryableByName)]
pub(super) struct MatchRow {
    #[diesel(sql_type = Text)]
    id: String,
    #[diesel(sql_type = Text)]
    valve_match_id: String,
    #[diesel(sql_type = BigInt)]
    game_version: i64,
    #[diesel(sql_type = Nullable<Text>)]
    map_name: Option<String>,
    #[diesel(sql_type = Integer)]
    sample_interval_seconds: i32,
    #[diesel(sql_type = Nullable<Integer>)]
    winner: Option<i32>,
    #[diesel(sql_type = BigInt)]
    duration_ms: i64,
    #[diesel(sql_type = BigInt)]
    tick_count: i64,
    #[diesel(sql_type = Nullable<Text>)]
    server_name: Option<String>,
    #[diesel(sql_type = Nullable<Integer>)]
    build_number: Option<i32>,
    #[diesel(sql_type = Nullable<BigInt>)]
    started_at: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    last_opened_at: Option<i64>,
    #[diesel(sql_type = BigInt)]
    view_count: i64,
}

impl TryFrom<MatchRow> for SavedMatch {
    type Error = DatabaseError;

    fn try_from(row: MatchRow) -> Result<Self> {
        let game_version =
            u32::try_from(row.game_version).map_err(|_| DatabaseError::InvalidData)?;
        let match_id = row
            .valve_match_id
            .parse()
            .map_err(|_| DatabaseError::InvalidData)?;
        Ok(Self {
            id: row.id,
            match_id: MatchId(match_id),
            game_version: GameVersion(game_version),
            map: ReplayMap::from_name(row.map_name.as_deref()),
            sample_interval_seconds: u32::try_from(row.sample_interval_seconds)
                .ok()
                .and_then(NonZeroU32::new)
                .ok_or(DatabaseError::InvalidData)?,
            winner: row.winner.map(team).transpose()?,
            duration_ms: u32::try_from(row.duration_ms).map_err(|_| DatabaseError::InvalidData)?,
            tick_count: unsigned(row.tick_count)?,
            server_name: row.server_name,
            build_number: row.build_number,
            started_at: row.started_at,
            last_opened_at: row.last_opened_at,
            view_count: unsigned(row.view_count)?,
        })
    }
}

#[derive(QueryableByName)]
pub(super) struct ScoreRow {
    #[diesel(sql_type = Nullable<Text>)]
    player_id: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    name: Option<String>,
    #[diesel(sql_type = Integer)]
    team: i32,
    #[diesel(sql_type = Nullable<BigInt>)]
    hero_id: Option<i64>,
    #[diesel(embed)]
    values: PlayerValuesRow,
}

impl TryFrom<ScoreRow> for Score {
    type Error = DatabaseError;

    fn try_from(row: ScoreRow) -> Result<Self> {
        Ok(Self {
            player_id: row.player_id,
            name: row.name,
            team: team(row.team)?,
            hero_id: hero_id(row.hero_id)?,
            values: row.values.try_into()?,
        })
    }
}

#[derive(QueryableByName)]
struct MatchCount {
    #[diesel(sql_type = BigInt)]
    total: i64,
}

pub(crate) fn saved_match(
    connection: &mut SqliteConnection,
    profile_id: &str,
    match_id: MatchId,
) -> Result<SavedMatch> {
    sql_query(format!(
        "SELECT {MATCH_COLUMNS} FROM {PROFILE_MATCHES} AND m.valve_match_id = ?2"
    ))
    .bind::<Text, _>(profile_id)
    .bind::<Text, _>(match_id.0.to_string())
    .get_result::<MatchRow>(timing::named(connection, "match_metadata"))?
    .try_into()
}

pub(crate) fn match_page(
    connection: &mut SqliteConnection,
    profile_id: &str,
    list: &MatchList,
    search: &str,
    page_size: NonZeroUsize,
) -> Result<Page<SavedMatch>> {
    let pages = Pagination {
        page_size: page_size.get(),
    };
    let term = search.trim().to_lowercase();
    let heroes = matching_heroes(&term);
    let search_clause = (!term.is_empty()).then(|| match_search_clause(&heroes));
    let source = if list.player.is_some() {
        "player_appearances a JOIN matches m ON m.id = a.match_id
         WHERE a.profile_id = ?1 AND a.player_id = ?2"
    } else {
        PROFILE_MATCHES
    };
    let filtered = |columns: &str| {
        let mut query = sql_query(format!("SELECT {columns} FROM {source}"))
            .bind::<Text, _>(profile_id)
            .into_boxed::<Sqlite>();
        if let Some(player) = &list.player {
            query = query.bind::<Text, _>(player);
        }
        if let Some(clause) = &search_clause {
            query = query
                .sql(clause)
                .bind::<Text, _>(&term)
                .bind::<Text, _>(&term);
            for id in &heroes {
                query = query.bind::<BigInt, _>(i64::from(id.0));
            }
        }
        query
    };
    let match_count = filtered("COUNT(*) AS total")
        .get_result::<MatchCount>(timing::named(connection, "match_count"))?;
    let (limit, offset) = if list.sort.column == MatchColumn::Size {
        (match_count.total, 0)
    } else {
        (pages.limit()?, pages.offset(list.first_row / page_size)?)
    };
    let order = match_order(list.sort);
    let matches = filtered(MATCH_COLUMNS)
        .sql(format!(" ORDER BY {order} LIMIT ? OFFSET ?"))
        .bind::<BigInt, _>(limit)
        .bind::<BigInt, _>(offset)
        .load::<MatchRow>(timing::named(connection, "match_page"))?;
    let games = matches
        .into_iter()
        .map(SavedMatch::try_from)
        .collect::<Result<_>>()?;
    pages.page_of(games, unsigned(match_count.total)?)
}

#[cfg(test)]
pub(crate) fn matches(
    connection: &mut SqliteConnection,
    profile_id: &str,
    player: Option<&str>,
    page: usize,
) -> Result<Page<SavedMatch>> {
    match_page(
        connection,
        profile_id,
        &MatchList {
            player: player.map(str::to_owned),
            first_row: page.saturating_mul(super::HISTORY_PAGES.page_size),
            ..MatchList::default()
        },
        "",
        NonZeroUsize::new(super::HISTORY_PAGES.page_size).unwrap(),
    )
}

#[cfg(test)]
pub(crate) fn scoreboard(
    connection: &mut SqliteConnection,
    profile_id: &str,
    match_id: &str,
) -> Result<Vec<Score>> {
    scores_at(connection, profile_id, match_id, i64::MAX)
}

#[cfg(test)]
pub(crate) fn sampled_scoreboard(
    connection: &mut SqliteConnection,
    profile_id: &str,
    match_id: &str,
    elapsed_ms: u64,
) -> Result<Vec<Score>> {
    scores_at(connection, profile_id, match_id, super::signed(elapsed_ms)?)
}

pub(super) fn hero_id(value: Option<i64>) -> Result<Option<HeroId>> {
    value
        .map(u32::try_from)
        .transpose()
        .map(|id| id.map(HeroId))
        .map_err(|_| DatabaseError::InvalidData)
}

pub(super) fn team(value: i32) -> Result<MatchTeam> {
    let id = u32::try_from(value).map_err(|_| DatabaseError::InvalidData)?;
    MatchTeam::from_team(Team(id)).ok_or(DatabaseError::InvalidData)
}

fn match_search_clause(heroes: &[HeroId]) -> String {
    let by_hero = if heroes.is_empty() {
        String::new()
    } else {
        let placeholders = vec!["?"; heroes.len()].join(", ");
        format!(
            " OR EXISTS (SELECT 1 FROM match_players mp WHERE mp.match_id = m.id
                 AND mp.deleted_at IS NULL AND mp.hero_id IN ({placeholders}))"
        )
    };
    format!(" AND (instr(m.valve_match_id, ?) OR instr(lower({MAP_LABEL}), ?){by_hero})")
}

fn matching_heroes(term: &str) -> Vec<HeroId> {
    if term.is_empty() {
        return Vec::new();
    }
    Gameplay::game_versions()
        .last()
        .and_then(Gameplay::from_game_version)
        .into_iter()
        .flat_map(Gameplay::heroes)
        .filter(|hero| {
            hero.name_english()
                .is_some_and(|name| name.to_lowercase().contains(term))
        })
        .map(soular_game_data::Hero::id)
        .collect()
}

fn match_order(sort: MatchSort) -> String {
    let key = match sort.column {
        MatchColumn::Match => "printf('%20s', m.valve_match_id)",
        MatchColumn::Map => MAP_LABEL,
        MatchColumn::Version => "m.game_version",
        MatchColumn::Duration => "m.duration_ms",
        MatchColumn::Winner => "m.winner",
        MatchColumn::Size => return "m.id".to_owned(),
        MatchColumn::Played | MatchColumn::Actions => "m.started_at",
    };
    let direction = if sort.is_descending { "DESC" } else { "ASC" };
    let collation = if sort.column == MatchColumn::Map {
        " COLLATE NOCASE"
    } else {
        ""
    };
    format!("{key}{collation} {direction} NULLS LAST, m.id")
}

#[cfg(test)]
fn scores_at(
    connection: &mut SqliteConnection,
    profile_id: &str,
    match_id: &str,
    elapsed_ms: i64,
) -> Result<Vec<Score>> {
    let rows = sql_query(format!(
        "SELECT p.id AS player_id, mp.team, mp.hero_id, {SCORE_COLUMNS}
         FROM profile_matches pm
         JOIN matches m ON m.id = pm.match_id AND m.deleted_at IS NULL
         JOIN match_teams t ON t.match_id = m.id AND t.deleted_at IS NULL
         JOIN match_players mp ON mp.match_id = t.match_id AND mp.team = t.team AND mp.deleted_at IS NULL
         LEFT JOIN players p ON p.id = mp.player_id AND p.deleted_at IS NULL
         LEFT JOIN player_samples s ON s.rowid = (
            SELECT sample.rowid FROM player_samples sample WHERE sample.match_player_id = mp.id
                AND sample.elapsed_ms <= ?3 AND sample.deleted_at IS NULL
            ORDER BY sample.elapsed_ms DESC, sample.is_final DESC LIMIT 1)
         WHERE pm.profile_id = ?1 AND pm.match_id = ?2 AND pm.deleted_at IS NULL
         ORDER BY mp.team, mp.lobby_player_slot"
    ))
    .bind::<Text, _>(profile_id)
    .bind::<Text, _>(match_id)
    .bind::<BigInt, _>(elapsed_ms)
    .load::<ScoreRow>(timing::named(connection, "scoreboard"))?;
    rows.into_iter().map(Score::try_from).collect()
}
