mod dates;
mod events;
mod imports;
mod matches;
mod players;
mod samples;
mod saved;
#[cfg(test)]
pub(crate) mod tests;

#[cfg(test)]
use std::num::NonZeroUsize;

use super::{DatabaseError, Result};
use crate::library::records::Page;
#[cfg(test)]
use crate::library::records::{PlayerColumn, PlayerPage, PlayerSort};
#[cfg(test)]
use crate::table::Query;

pub(super) use dates::backfill;
pub(crate) use imports::record;
pub(super) use imports::store_match;
pub(crate) use matches::{match_page, saved_match};
#[cfg(test)]
pub(crate) use matches::{matches, sampled_scoreboard, scoreboard};
pub(crate) use players::{DirectoryCache, player_detail};
#[cfg(test)]
pub(crate) use players::{player, player_page, saved_player};
pub(crate) use saved::saved_history;
#[cfg(test)]
pub(crate) use tests::usage;

pub(super) const MATCH_DATA_REVISION: i64 = 2;

#[cfg(test)]
pub(super) const HISTORY_PAGES: Pagination = Pagination { page_size: 20 };

#[derive(Clone, Copy)]
pub(super) struct Pagination {
    page_size: usize,
}

impl Pagination {
    fn limit(self) -> Result<i64> {
        i64::try_from(self.page_size).map_err(|_| DatabaseError::InvalidData)
    }

    fn offset(self, page: usize) -> Result<i64> {
        page.checked_mul(self.page_size)
            .and_then(|index| i64::try_from(index).ok())
            .ok_or(DatabaseError::InvalidData)
    }

    fn page_of<T>(self, rows: Vec<T>, total: u64) -> Result<Page<T>> {
        let total = usize::try_from(total).map_err(|_| DatabaseError::InvalidData)?;
        Ok(Page {
            rows,
            page_count: total.div_ceil(self.page_size),
        })
    }
}

#[cfg(test)]
pub(crate) fn players(
    connection: &mut diesel::SqliteConnection,
    profile_id: &str,
    search: &str,
    page: usize,
    sort: PlayerSort,
) -> Result<PlayerPage> {
    players_with_page_size(
        connection,
        profile_id,
        search,
        page,
        sort,
        NonZeroUsize::new(HISTORY_PAGES.page_size).unwrap(),
    )
}

#[cfg(test)]
pub(crate) fn players_with_page_size(
    connection: &mut diesel::SqliteConnection,
    profile_id: &str,
    search: &str,
    page: usize,
    sort: PlayerSort,
    page_size: NonZeroUsize,
) -> Result<PlayerPage> {
    let query = Query::new(page, sort).search(search, &PlayerColumn::SEARCHABLE);
    player_page(connection, profile_id, &query, page_size)
}

fn unsigned(value: i64) -> Result<u64> {
    u64::try_from(value).map_err(|_| DatabaseError::InvalidData)
}

fn signed(value: u64) -> Result<i64> {
    i64::try_from(value).map_err(|_| DatabaseError::InvalidData)
}
