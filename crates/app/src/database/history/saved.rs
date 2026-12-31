#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::collections::hash_map::Entry;

use diesel::connection::DefaultLoadingMode;
use diesel::prelude::*;
use diesel::sql_query;
use diesel::sql_types::{BigInt, Integer, Nullable, Text};
use soular_analysis::{GameTick, LobbyPlayerSlot, MatchTeam};

use super::events;
use super::matches::{hero_id, team};
use super::samples::{PlayerValuesRow, player_samples};
use super::unsigned;
use crate::database::{DatabaseError, Result, timing};
use crate::library::model::{
    PlayerValues, RecordedName, Sample, SavedHistory, SavedParticipant, TeamValues,
};

const VISIBLE_TEAMS: &str = "FROM profile_matches pm
     JOIN profiles p ON p.id = pm.profile_id AND p.deleted_at IS NULL
     JOIN matches m ON m.id = pm.match_id AND m.deleted_at IS NULL
     JOIN match_teams t ON t.match_id = m.id AND t.deleted_at IS NULL
     WHERE pm.profile_id = ? AND pm.match_id = ? AND pm.deleted_at IS NULL";

#[derive(QueryableByName)]
struct ParticipantRow {
    #[diesel(sql_type = Text)]
    match_player_id: String,
    #[diesel(sql_type = Nullable<Text>)]
    player_id: Option<String>,
    #[diesel(sql_type = BigInt)]
    lobby_player_slot: i64,
    #[diesel(sql_type = Nullable<BigInt>)]
    hero_id: Option<i64>,
    #[diesel(sql_type = Integer)]
    team: i32,
    #[diesel(sql_type = Nullable<BigInt>)]
    tick: Option<i64>,
    #[diesel(sql_type = Nullable<Text>)]
    name: Option<String>,
}

#[derive(Queryable, Selectable)]
#[diesel(table_name = player_samples)]
struct PlayerSampleRow {
    match_player_id: String,
    tick: i64,
    elapsed_ms: i64,
    #[diesel(embed)]
    values: PlayerValuesRow,
}

impl TryFrom<PlayerSampleRow> for Sample<PlayerValues> {
    type Error = DatabaseError;

    fn try_from(row: PlayerSampleRow) -> Result<Self> {
        Ok(Self {
            tick: tick(row.tick)?,
            elapsed_ms: unsigned(row.elapsed_ms)?,
            values: row.values.try_into()?,
        })
    }
}

#[derive(QueryableByName)]
struct TeamSampleRow {
    #[diesel(sql_type = Integer)]
    team: i32,
    #[diesel(sql_type = BigInt)]
    tick: i64,
    #[diesel(sql_type = BigInt)]
    elapsed_ms: i64,
    #[diesel(sql_type = Nullable<BigInt>)]
    rifts_won: Option<i64>,
}

pub(crate) fn saved_history(
    db: &mut SqliteConnection,
    profile: &str,
    match_id: &str,
) -> Result<SavedHistory> {
    db.transaction(|db| {
        let mut players = participants(db, profile, match_id)?;
        load_samples(db, &mut players)?;
        let mut players = players.into_values().collect::<Vec<_>>();
        players.sort_unstable_by_key(|player| (player.team, player.slot.0));
        Ok(SavedHistory {
            players,
            teams: team_samples(db, profile, match_id)?,
            events: events::load(db, profile, match_id)?,
        })
    })
}

fn participants(
    db: &mut SqliteConnection,
    profile: &str,
    match_id: &str,
) -> Result<HashMap<String, SavedParticipant>> {
    let rows = sql_query(format!(
        "WITH visible AS (SELECT t.match_id, t.team {VISIBLE_TEAMS})
         SELECT mp.id AS match_player_id, p.id AS player_id, mp.lobby_player_slot,
                mp.hero_id, mp.team, n.tick, n.name
         FROM visible t
         JOIN match_players mp ON mp.match_id = t.match_id AND mp.team = t.team AND mp.deleted_at IS NULL
         LEFT JOIN players p ON p.id = mp.player_id AND p.deleted_at IS NULL
         LEFT JOIN player_names n ON n.match_player_id = mp.id AND n.deleted_at IS NULL
         ORDER BY mp.lobby_player_slot, n.tick"
    ))
    .bind::<Text, _>(profile)
    .bind::<Text, _>(match_id)
    .load_iter::<ParticipantRow, DefaultLoadingMode>(timing::named(db, "match_participants"))?;
    let mut players = HashMap::new();
    for row in rows {
        let row = row?;
        let player = match players.entry(row.match_player_id) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => entry.insert(SavedParticipant {
                player_id: row.player_id,
                slot: LobbyPlayerSlot(
                    u32::try_from(row.lobby_player_slot).map_err(|_| DatabaseError::InvalidData)?,
                ),
                hero_id: hero_id(row.hero_id)?,
                team: team(row.team)?,
                names: Vec::new(),
                samples: Vec::new(),
            }),
        };
        if let (Some(at), Some(name)) = (row.tick, row.name) {
            player.names.push(RecordedName {
                tick: tick(at)?,
                name,
            });
        }
    }
    Ok(players)
}

fn load_samples(
    db: &mut SqliteConnection,
    players: &mut HashMap<String, SavedParticipant>,
) -> Result<()> {
    use player_samples as samples;

    let ids = players.keys().cloned().collect::<Vec<_>>();
    let rows = samples::table
        .filter(samples::match_player_id.eq_any(ids))
        .filter(samples::deleted_at.is_null())
        .select(PlayerSampleRow::as_select())
        .order((
            samples::match_player_id,
            samples::elapsed_ms,
            samples::is_final,
        ))
        .load_iter::<PlayerSampleRow, DefaultLoadingMode>(timing::named(db, "player_samples"))?;
    for row in rows {
        let row = row?;
        let player = players
            .get_mut(&row.match_player_id)
            .ok_or(DatabaseError::InvalidData)?;
        player.samples.push(row.try_into()?);
    }
    Ok(())
}

fn team_samples(
    db: &mut SqliteConnection,
    profile: &str,
    match_id: &str,
) -> Result<[Vec<Sample<TeamValues>>; 2]> {
    let rows = sql_query(format!(
        "WITH visible AS (SELECT t.id, t.team {VISIBLE_TEAMS})
         SELECT t.team, s.tick, s.elapsed_ms, s.rifts_won
         FROM visible t JOIN team_samples s ON s.match_team_id = t.id AND s.deleted_at IS NULL
         ORDER BY t.team, s.elapsed_ms, s.is_final"
    ))
    .bind::<Text, _>(profile)
    .bind::<Text, _>(match_id)
    .load_iter::<TeamSampleRow, DefaultLoadingMode>(timing::named(db, "team_samples"))?;
    let mut teams = MatchTeam::ALL.map(|_| Vec::new());
    for row in rows {
        let row = row?;
        teams[team(row.team)?.index()].push(Sample {
            tick: tick(row.tick)?,
            elapsed_ms: unsigned(row.elapsed_ms)?,
            values: TeamValues {
                rifts_won: row.rifts_won.map(unsigned).transpose()?,
            },
        });
    }
    Ok(teams)
}

fn tick(value: i64) -> Result<GameTick> {
    u32::try_from(value)
        .map(GameTick)
        .map_err(|_| DatabaseError::InvalidData)
}
