use std::collections::{HashMap, HashSet};
use std::num::NonZeroUsize;
use std::sync::Arc;

use soular_analysis::MatchId;

use super::model::SavedHistory;
use super::records::{
    MatchColumn, MatchList, Page, PlayerDetail, PlayerPage, PlayerSort, SavedMatch, SavedPlayer,
};
use crate::database::{
    Database, Result, history, linked_player,
    replays::{self, Recording},
};

#[derive(Clone)]
pub(super) enum ScoreOrigin {
    Matches(MatchList),
    Player(String),
}

#[derive(Clone)]
pub(super) enum Route {
    Matches(MatchList),
    Players(usize),
    Player(String),
    Score(MatchId, ScoreOrigin),
}

pub(super) struct LibraryQuery {
    pub(super) route: Route,
    pub(super) search: String,
    pub(super) sort: PlayerSort,
    pub(super) page_size: NonZeroUsize,
}

impl LibraryQuery {
    pub(super) fn operation(&self) -> &'static str {
        match self.route {
            Route::Matches(_) => "matches",
            Route::Players(_) => "players",
            Route::Player(_) => "player_profile",
            Route::Score(..) => "saved_match",
        }
    }

    pub(super) fn read(self, database: &mut Database, profile: &str) -> Result<Content> {
        let db = &mut database.connection;
        Ok(match self.route {
            Route::Matches(list) => {
                let games = history::match_page(db, profile, &list, &self.search, self.page_size)?;
                let files = replays::for_matches(db, profile, &games.rows)?;
                Content::Matches(MatchPage {
                    games,
                    list,
                    files,
                    search: self.search,
                })
            }
            Route::Players(page) => Content::Players {
                page: database.player_directory.get(db, profile)?.page(
                    &crate::table::Query::new(page, self.sort)
                        .search(&self.search, &super::records::PlayerColumn::SEARCHABLE),
                    self.page_size,
                )?,
                search: self.search,
            },
            Route::Player(id) => {
                let directory = database.player_directory.get(db, profile)?;
                let player = directory.player(&id)?.clone();
                let detail = history::player_detail(db, profile, directory, &id)?;
                Content::Player(player, Box::new(detail), linked_player(db, profile)?)
            }
            Route::Score(match_id, _) => {
                let game = history::saved_match(db, profile, match_id)?;
                let history = history::saved_history(db, profile, &game.id)?;
                let files = replays::for_match(db, profile, &game.id)?;
                Content::Score(game, Arc::new(history), files)
            }
        })
    }
}

pub(super) struct MatchPage {
    pub(super) games: Page<SavedMatch>,
    pub(super) list: MatchList,
    pub(super) search: String,
    pub(super) files: Vec<Recording>,
}

impl MatchPage {
    fn select_by_size(&mut self, page_size: NonZeroUsize) {
        let mut sizes = HashMap::new();
        for file in &self.files {
            sizes.entry(&file.match_id).or_insert(file.size_bytes);
        }
        let mut games = std::mem::take(&mut self.games.rows);
        let sort = self.list.sort;
        games.sort_by(|left, right| {
            sort.compare_optional(sizes.get(&left.id), sizes.get(&right.id))
        });
        self.games = Page::from_iter(
            games.into_iter(),
            self.list.first_row / page_size,
            page_size.get(),
        );
        let visible: HashSet<_> = self.games.rows.iter().map(|game| &game.id).collect();
        self.files.retain(|file| visible.contains(&file.match_id));
    }
}

pub(super) enum Content {
    Matches(MatchPage),
    Players { page: PlayerPage, search: String },
    Player(SavedPlayer, Box<PlayerDetail>, Option<String>),
    Score(SavedMatch, Arc<SavedHistory>, Vec<Recording>),
}

impl Content {
    pub(super) fn needs_file_check(&self) -> bool {
        !self.files().is_empty()
            || matches!(self, Self::Matches(page) if page.list.sort.column == MatchColumn::Size)
    }

    pub(super) fn check_files(&mut self, page_size: NonZeroUsize) -> HashSet<String> {
        match self {
            Self::Matches(page) => {
                page.files.retain(Recording::is_present);
                if page.list.sort.column == MatchColumn::Size {
                    page.select_by_size(page_size);
                }
            }
            Self::Score(.., files) => files.retain(Recording::is_present),
            Self::Players { .. } | Self::Player(..) => {}
        }
        self.files().iter().map(|file| file.id.clone()).collect()
    }

    pub(super) fn files(&self) -> &[Recording] {
        match self {
            Self::Matches(page) => &page.files,
            Self::Score(.., files) => files,
            Self::Players { .. } | Self::Player(..) => &[],
        }
    }
}
