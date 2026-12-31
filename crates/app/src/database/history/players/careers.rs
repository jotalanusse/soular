mod projection;

use std::cmp::Ordering;
use std::collections::HashMap;
use std::num::NonZeroUsize;

use diesel::sql_types::BigInt;
use diesel::{QueryableByName, RunQueryDsl as _, SqliteConnection, sql_query};

use crate::database::{DatabaseError, Result, timing};
use crate::library::records::{Page, PlayerColumn, PlayerPage, PlayerSort, SavedPlayer};
use crate::table::Query;

#[derive(Default)]
pub(crate) struct DirectoryCache {
    current: Option<(Revision, Directory)>,
}

impl DirectoryCache {
    pub(crate) fn get(
        &mut self,
        connection: &mut SqliteConnection,
        profile: &str,
    ) -> Result<&Directory> {
        let revision =
            sql_query("SELECT total_changes() AS writes, data_version FROM pragma_data_version")
                .get_result::<Revision>(timing::named(connection, "directory_revision"))?;
        if !self
            .current
            .as_ref()
            .is_some_and(|(loaded, directory)| *loaded == revision && directory.profile == profile)
        {
            let directory = Directory::load(connection, profile)?;
            self.current = Some((revision, directory));
        }
        self.current
            .as_ref()
            .map(|(_, directory)| directory)
            .ok_or(DatabaseError::InvalidData)
    }
}

pub(crate) struct Directory {
    profile: String,
    careers: HashMap<String, Career>,
}

impl Directory {
    fn career(&self, id: &str) -> Result<&Career> {
        self.careers.get(id).ok_or(DatabaseError::InvalidData)
    }

    pub(crate) fn player(&self, id: &str) -> Result<&SavedPlayer> {
        Ok(&self.career(id)?.player)
    }

    pub(super) fn aliases(&self, id: &str) -> Result<Vec<String>> {
        Ok(self
            .career(id)?
            .names
            .iter()
            .map(|entry| entry.name.clone())
            .collect())
    }

    pub(crate) fn page(
        &self,
        query: &Query<PlayerColumn>,
        page_size: NonZeroUsize,
    ) -> Result<PlayerPage> {
        let offset = query
            .page
            .checked_mul(page_size.get())
            .ok_or(DatabaseError::InvalidData)?;
        let search = PlayerSearch::new(query);
        let mut rows = self
            .careers
            .values()
            .filter_map(|career| search.find(career))
            .collect::<Vec<_>>();
        let total_count = u64::try_from(rows.len()).map_err(|_| DatabaseError::InvalidData)?;
        let compare = |a: &(&Career, Option<&str>), b: &(&Career, Option<&str>)| {
            query.sort.compare_players(a.0, b.0)
        };
        let page_count = rows.len().div_ceil(page_size.get());
        if offset > 0 && offset < rows.len() {
            rows.select_nth_unstable_by(offset, compare);
        }
        let page = rows.get_mut(offset..).unwrap_or_default();
        if page.len() > page_size.get() {
            page.select_nth_unstable_by(page_size.get(), compare);
        }
        let visible = page.len().min(page_size.get());
        page[..visible].sort_unstable_by(compare);
        let players = page[..visible]
            .iter()
            .map(|(career, alias)| {
                let mut player = career.player.clone();
                player.matched_name = alias.map(str::to_owned);
                player
            })
            .collect();
        Ok(PlayerPage {
            page_number: query.page,
            sort: query.sort,
            players: Page {
                rows: players,
                page_count,
            },
            total_count,
        })
    }
}

#[derive(PartialEq, Eq, QueryableByName)]
struct Revision {
    #[diesel(sql_type = BigInt)]
    writes: i64,
    #[diesel(sql_type = BigInt)]
    data_version: i64,
}

struct Career {
    player: SavedPlayer,
    names: Vec<RecordedName>,
}

struct RecordedName {
    name: String,
    folded: String,
}

struct PlayerSearch {
    term: String,
    number: Option<u64>,
    columns: &'static [PlayerColumn],
}

impl PlayerSearch {
    fn new(query: &Query<PlayerColumn>) -> Self {
        let term = query.search.trim().to_lowercase();
        let number = term.parse::<u64>().ok().filter(|id| id.to_string() == term);
        Self {
            term,
            number,
            columns: query.searchable,
        }
    }

    fn find<'a>(&self, career: &'a Career) -> Option<(&'a Career, Option<&'a str>)> {
        if self.term.is_empty() {
            return Some((career, None));
        }
        if self.columns.contains(&PlayerColumn::Name)
            && let Some(index) = career
                .names
                .iter()
                .position(|entry| entry.folded.contains(&self.term))
        {
            return Some((
                career,
                (index != 0).then(|| career.names[index].name.as_str()),
            ));
        }
        let number = self.number?;
        let steam = career.player.steam_id;
        let matches = (self.columns.contains(&PlayerColumn::SteamId) && steam.0 == number)
            || (self.columns.contains(&PlayerColumn::FriendCode)
                && u64::from(steam.account_id().0) == number);
        matches.then_some((career, None))
    }
}

impl PlayerSort {
    fn compare_players(self, a: &Career, b: &Career) -> Ordering {
        let left = &a.player;
        let right = &b.player;
        match self.column {
            PlayerColumn::Name => self.compare_optional(
                a.names.first().map(|entry| &entry.folded),
                b.names.first().map(|entry| &entry.folded),
            ),
            PlayerColumn::SteamId => self.compare(left.steam_id, right.steam_id),
            PlayerColumn::FriendCode => {
                self.compare(left.steam_id.account_id(), right.steam_id.account_id())
            }
            PlayerColumn::Matches => self.compare(left.match_count, right.match_count),
            PlayerColumn::Wins => self.compare(left.wins, right.wins),
            PlayerColumn::Losses => self.compare(left.losses, right.losses),
            PlayerColumn::WinRate => self.compare_ratio(
                (left.wins, left.wins + left.losses),
                (right.wins, right.wins + right.losses),
            ),
            PlayerColumn::Performance(metric) => {
                self.compare_optional(metric.player(left), metric.player(right))
            }
        }
        .then_with(|| right.match_count.cmp(&left.match_count))
        .then_with(|| left.id.cmp(&right.id))
    }
}
