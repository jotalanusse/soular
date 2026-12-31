use std::env::consts::OS;
use std::path::Path;

use diesel::prelude::*;
use diesel::sql_types::{BigInt, Text};

use soular_analysis::MatchStart;

use super::Result;
use crate::database::timing;
use crate::library::model::match_start_ms;

#[derive(QueryableByName)]
struct Source {
    #[diesel(sql_type = Text)]
    id: String,
    #[diesel(sql_type = Text)]
    valve_match_id: String,
    #[diesel(sql_type = BigInt)]
    game_version: i64,
    #[diesel(sql_type = Text)]
    path: String,
}

impl Source {
    fn verified_start(&self) -> Option<i64> {
        let path = soular_replay_file::resolve(Path::new(&self.path));
        if !path.is_file() {
            return None;
        }
        let start = MatchStart::open(path).ok()??;
        (self.valve_match_id == start.match_id.0.to_string()
            && self.game_version == i64::from(start.game_version.0))
        .then(|| match_start_ms(start.start_time))
    }
}

pub(in crate::database) fn backfill(connection: &mut SqliteConnection) -> Result<()> {
    let sources = diesel::sql_query(
        "SELECT m.id, m.valve_match_id, m.game_version, r.path
         FROM matches m JOIN recent_replays r ON r.match_id = m.id
         JOIN profile_matches pm ON pm.match_id = m.id AND pm.profile_id = r.profile_id
         WHERE m.started_at IS NULL AND m.deleted_at IS NULL AND pm.deleted_at IS NULL
           AND r.deleted_at IS NULL AND r.platform = ?
         ORDER BY m.id, r.last_opened_at DESC",
    )
    .bind::<Text, _>(OS)
    .load::<Source>(timing::named(connection, "undated_matches"))?;
    for group in sources.chunk_by(|a, b| a.id == b.id) {
        if let Some(started_at) = group.iter().find_map(Source::verified_start) {
            diesel::sql_query(
                "UPDATE matches SET started_at = ? WHERE id = ? AND started_at IS NULL",
            )
            .bind::<BigInt, _>(started_at)
            .bind::<Text, _>(&group[0].id)
            .execute(timing::named(connection, "backfill_match_time"))?;
        }
    }
    Ok(())
}
