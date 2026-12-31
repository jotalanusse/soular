mod careers;
mod partners;

use std::cmp::Reverse;
use std::collections::HashMap;
#[cfg(test)]
use std::num::NonZeroUsize;

use diesel::sql_types::Text;
use diesel::{QueryableByName, RunQueryDsl as _, SqliteConnection, sql_query};

use super::matches::{MATCH_COLUMNS, MatchRow, SCORE_COLUMNS, ScoreRow};
use crate::database::{DatabaseError, Result, timing};
use crate::library::records::{
    Appearance, HeroRecord, Outcomes, PerformanceColumn, PlayerDetail, PlayerOutcome, SavedMatch,
    Score,
};

#[cfg(test)]
use crate::library::records::{PlayerColumn, PlayerPage, SavedPlayer};
#[cfg(test)]
use crate::table::Query;
pub(crate) use careers::{Directory, DirectoryCache};

const FINAL_SAMPLES: &str = "LEFT JOIN player_samples s ON s.match_player_id = a.match_player_id
        AND s.is_final = 1 AND s.deleted_at IS NULL";

#[derive(QueryableByName)]
struct AppearanceRow {
    #[diesel(embed)]
    game: MatchRow,
    #[diesel(embed)]
    score: ScoreRow,
}

#[cfg(test)]
pub(crate) fn player_page(
    connection: &mut SqliteConnection,
    profile: &str,
    query: &Query<PlayerColumn>,
    size: NonZeroUsize,
) -> Result<PlayerPage> {
    Directory::load(connection, profile)?.page(query, size)
}

#[cfg(test)]
pub(crate) fn saved_player(
    connection: &mut SqliteConnection,
    profile: &str,
    id: &str,
) -> Result<SavedPlayer> {
    Directory::load(connection, profile)?.player(id).cloned()
}

#[cfg(test)]
pub(crate) fn player(
    connection: &mut SqliteConnection,
    profile: &str,
    id: &str,
) -> Result<PlayerDetail> {
    let directory = Directory::load(connection, profile)?;
    player_detail(connection, profile, &directory, id)
}

pub(crate) fn player_detail(
    connection: &mut SqliteConnection,
    profile_id: &str,
    directory: &Directory,
    player_id: &str,
) -> Result<PlayerDetail> {
    let aliases = directory.aliases(player_id)?;
    let appearances = appearances(connection, profile_id, player_id)?;
    let peers = partners::peers(connection, profile_id, player_id, directory, &appearances)?;
    Ok(PlayerDetail {
        aliases,
        heroes: heroes(&appearances)?,
        appearances,
        history_order: Vec::new(),
        teammates: partners::leaders(&peers, |entry| entry.with),
        opponents: partners::leaders(&peers, |entry| entry.against),
        peers,
    })
}

fn appearances(
    connection: &mut SqliteConnection,
    profile_id: &str,
    player_id: &str,
) -> Result<Vec<Appearance>> {
    let rows = sql_query(format!(
        "SELECT {MATCH_COLUMNS}, a.player_id, a.team, a.hero_id, {SCORE_COLUMNS}
         FROM player_appearances a
         JOIN matches m ON m.id = a.match_id
         {FINAL_SAMPLES}
         WHERE a.profile_id = ?1 AND a.player_id = ?2
         ORDER BY a.started_at DESC NULLS LAST, a.match_id"
    ))
    .bind::<Text, _>(profile_id)
    .bind::<Text, _>(player_id)
    .load::<AppearanceRow>(timing::named(connection, "player_appearances"))?;
    let mut games = Vec::with_capacity(rows.len());
    for row in rows {
        let game = SavedMatch::try_from(row.game)?;
        let score = Score::try_from(row.score)?;
        let outcome = match game.winner {
            Some(team) if team == score.team => PlayerOutcome::Win,
            Some(_) => PlayerOutcome::Loss,
            None => PlayerOutcome::Unknown,
        };
        games.push(Appearance {
            game,
            score,
            outcome,
        });
    }
    Ok(games)
}

fn heroes(appearances: &[Appearance]) -> Result<Vec<HeroRecord>> {
    let mut positions = HashMap::new();
    let mut heroes = Vec::new();
    for appearance in appearances {
        let hero_id = appearance.score.hero_id;
        let index = *positions.entry(hero_id).or_insert_with(|| {
            heroes.push(HeroRecord {
                hero_id,
                record: Outcomes::default(),
                totals: [Some(0); PerformanceColumn::ALL.len()],
            });
            heroes.len() - 1
        });
        let hero = &mut heroes[index];
        hero.record.record(appearance.outcome);
        for (total, column) in hero.totals.iter_mut().zip(PerformanceColumn::ALL) {
            add_reading(total, column.score(&appearance.score))?;
        }
    }
    heroes.sort_by_key(|hero| Reverse(hero.record.match_count));
    Ok(heroes)
}

fn add_reading(total: &mut Option<u64>, value: Option<impl TryInto<u64>>) -> Result<()> {
    *total = match (*total, value) {
        (Some(sum), Some(next)) => Some(
            sum.checked_add(next.try_into().map_err(|_| DatabaseError::InvalidData)?)
                .ok_or(DatabaseError::InvalidData)?,
        ),
        _ => None,
    };
    Ok(())
}
