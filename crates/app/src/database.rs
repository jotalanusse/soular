mod connection;
pub(crate) mod history;
mod migrations;
pub(crate) mod preferences;
pub(crate) mod replays;
#[cfg(test)]
pub(crate) mod tests;
pub(crate) mod timing;
pub(crate) mod usage;
pub(crate) mod watched;

use std::time::{SystemTime, UNIX_EPOCH};

use diesel::SqliteConnection;
use diesel::result::{DatabaseErrorKind, Error as QueryError};
use uuid::Uuid;

pub(crate) use self::connection::{Database, directory};

pub(crate) type Result<T> = std::result::Result<T, DatabaseError>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub(crate) enum DatabaseError {
    #[error("the local data directory is unavailable")]
    Directory,
    #[error("the library is open in another instance of Soular")]
    InUse,
    #[error("the database belongs to a different app or is damaged")]
    Unrecognized,
    #[error("this library requires a different version of Soular")]
    Unsupported,
    #[error("the database upgrade failed. The original library was preserved")]
    Migration,
    #[error("the backup could not be saved. Choose a new file and check available space")]
    Backup,
    #[error("the database contains invalid or inconsistent data")]
    InvalidData,
    #[error("the database could not be accessed. Check permissions and available space")]
    Query,
    #[error("the database worker is unavailable")]
    Disconnected,
    #[error("too many pending requests. Try again shortly")]
    Busy,
}

impl From<QueryError> for DatabaseError {
    fn from(error: QueryError) -> Self {
        if matches!(
            error,
            QueryError::DatabaseError(
                DatabaseErrorKind::UniqueViolation
                    | DatabaseErrorKind::ForeignKeyViolation
                    | DatabaseErrorKind::CheckViolation
                    | DatabaseErrorKind::NotNullViolation,
                _,
            ) | QueryError::NotFound
                | QueryError::DeserializationError(_)
        ) {
            Self::InvalidData
        } else {
            Self::Query
        }
    }
}

pub(crate) fn new_id() -> String {
    Uuid::new_v4().to_string()
}

pub(crate) fn now_ms() -> Result<i64> {
    let elapsed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| DatabaseError::InvalidData)?;
    i64::try_from(elapsed.as_millis()).map_err(|_| DatabaseError::InvalidData)
}

pub(crate) fn linked_player(
    connection: &mut SqliteConnection,
    profile_id: &str,
) -> Result<Option<String>> {
    use diesel::prelude::*;
    use diesel::sql_types::{Nullable, Text};

    #[derive(QueryableByName)]
    struct Link {
        #[diesel(sql_type = Nullable<Text>)]
        player_id: Option<String>,
    }
    Ok(
        diesel::sql_query("SELECT player_id FROM profiles WHERE id=? AND deleted_at IS NULL")
            .bind::<Text, _>(profile_id)
            .get_result::<Link>(timing::named(connection, "linked_player"))?
            .player_id,
    )
}

pub(crate) fn link_player(
    connection: &mut SqliteConnection,
    profile_id: &str,
    player_id: Option<&str>,
) -> Result<()> {
    use diesel::prelude::*;
    use diesel::sql_types::{BigInt, Nullable, Text};

    let changed = diesel::sql_query(
        "UPDATE profiles SET player_id=?1, updated_at=?2 WHERE id=?3 AND deleted_at IS NULL
         AND (?1 IS NULL OR EXISTS (
           SELECT 1 FROM players p JOIN match_players mp ON mp.player_id=p.id
           JOIN profile_matches pm ON pm.match_id=mp.match_id
           WHERE p.id=?1 AND pm.profile_id=?3 AND p.deleted_at IS NULL
           AND mp.deleted_at IS NULL AND pm.deleted_at IS NULL))",
    )
    .bind::<Nullable<Text>, _>(player_id)
    .bind::<BigInt, _>(now_ms()?)
    .bind::<Text, _>(profile_id)
    .execute(timing::named(connection, "link_player"))?;
    if changed == 1 {
        Ok(())
    } else {
        Err(DatabaseError::InvalidData)
    }
}
