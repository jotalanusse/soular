use std::env::consts::OS;

use diesel::prelude::*;
use diesel::sql_types::{BigInt, Binary, Text};
use diesel::sqlite::Sqlite;

use super::{Result, timing};
use crate::library::records::SavedMatch;

pub(super) const RECORDINGS: &str =
    "SELECT r.id, r.path, r.path_key, r.sha256, r.size_bytes, r.modified_ns, r.match_id
     FROM replays r
     JOIN profiles p ON p.id = r.profile_id AND p.deleted_at IS NULL
     JOIN matches m ON m.id = r.match_id AND m.deleted_at IS NULL
     JOIN profile_matches pm ON pm.profile_id = r.profile_id AND pm.match_id = m.id AND pm.deleted_at IS NULL
     WHERE r.profile_id = ? AND r.platform = ? AND r.deleted_at IS NULL
         AND r.path IS NOT NULL AND r.sha256 IS NOT NULL";

#[derive(Clone, PartialEq, Eq, QueryableByName)]
pub(crate) struct Recording {
    #[diesel(sql_type = Text)]
    pub(crate) id: String,
    #[diesel(sql_type = Text)]
    pub(crate) path: String,
    #[diesel(sql_type = Binary)]
    pub(crate) path_key: Vec<u8>,
    #[diesel(sql_type = Binary)]
    pub(crate) sha256: Vec<u8>,
    #[diesel(sql_type = BigInt)]
    pub(crate) size_bytes: i64,
    #[diesel(sql_type = BigInt)]
    pub(crate) modified_ns: i64,
    #[diesel(sql_type = Text)]
    pub(crate) match_id: String,
}

pub(crate) fn for_matches(
    db: &mut SqliteConnection,
    profile: &str,
    games: &[SavedMatch],
) -> Result<Vec<Recording>> {
    const GAMES_PER_BATCH: usize = 500;
    let mut files = Vec::new();
    for batch in games.chunks(GAMES_PER_BATCH) {
        files.extend(recordings(
            db,
            profile,
            batch.iter().map(|game| game.id.as_str()),
        )?);
    }
    Ok(files)
}

pub(crate) fn for_match(
    db: &mut SqliteConnection,
    profile: &str,
    game: &str,
) -> Result<Vec<Recording>> {
    recordings(db, profile, std::iter::once(game))
}

pub(crate) fn is_current(
    db: &mut SqliteConnection,
    profile: &str,
    file: &Recording,
) -> Result<bool> {
    Ok(diesel::sql_query(format!("{RECORDINGS} AND r.id = ?"))
        .bind::<Text, _>(profile)
        .bind::<Text, _>(OS)
        .bind::<Text, _>(&file.id)
        .get_result::<Recording>(timing::named(db, "current_replay"))
        .optional()?
        .as_ref()
        == Some(file))
}

fn recordings<'a>(
    db: &mut SqliteConnection,
    profile: &str,
    ids: impl ExactSizeIterator<Item = &'a str>,
) -> Result<Vec<Recording>> {
    if ids.len() == 0 {
        return Ok(Vec::new());
    }
    let markers = vec!["?"; ids.len()].join(", ");
    let mut query = diesel::sql_query(format!(
        "{RECORDINGS} AND r.match_id IN ({markers})
         ORDER BY r.match_id, r.last_opened_at DESC, r.updated_at DESC, r.id"
    ))
    .bind::<Text, _>(profile)
    .bind::<Text, _>(OS)
    .into_boxed::<Sqlite>();
    for id in ids {
        query = query.bind::<Text, _>(id);
    }
    Ok(query.load(timing::named(db, "match_replays"))?)
}
