use std::num::NonZeroU32;

use soular_analysis::{GameVersion, HeroId, MatchId, MatchTeam};
use soular_ids::SteamId;

use super::model::{PlayerValues, ReplayMap};

pub(crate) use crate::table::Page;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MatchColumn {
    Match,
    Played,
    Map,
    Version,
    Duration,
    Winner,
    Size,
    Actions,
}

pub(crate) type MatchSort = crate::table::Sort<MatchColumn>;

impl Default for MatchSort {
    fn default() -> Self {
        Self {
            column: MatchColumn::Played,
            is_descending: true,
        }
    }
}

#[derive(Clone, Default, PartialEq, Eq)]
pub(crate) struct MatchList {
    pub(crate) sort: MatchSort,
    pub(crate) first_row: usize,
    pub(crate) player: Option<String>,
}

#[derive(Clone)]
pub(crate) struct SavedMatch {
    pub(crate) id: String,
    pub(crate) match_id: MatchId,
    pub(crate) game_version: GameVersion,
    pub(crate) map: ReplayMap,
    pub(crate) sample_interval_seconds: NonZeroU32,
    pub(crate) winner: Option<MatchTeam>,
    pub(crate) duration_ms: u32,
    pub(crate) tick_count: u64,
    pub(crate) server_name: Option<String>,
    pub(crate) build_number: Option<i32>,
    pub(crate) started_at: Option<i64>,
    pub(crate) last_opened_at: Option<i64>,
    pub(crate) view_count: u64,
}

impl SavedMatch {
    pub(super) fn same_dashboard(&self, other: &Self) -> bool {
        self.id == other.id
            && self.duration_ms == other.duration_ms
            && self.winner == other.winner
            && self.game_version == other.game_version
            && self.map == other.map
    }

    pub(crate) fn duration_seconds(&self) -> u64 {
        u64::from(self.duration_ms / 1000)
    }
}

#[derive(Clone)]
pub(crate) struct Score {
    pub(crate) player_id: Option<String>,
    pub(crate) name: Option<String>,
    pub(crate) team: MatchTeam,
    pub(crate) hero_id: Option<HeroId>,
    pub(crate) values: PlayerValues,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PlayerColumn {
    Name,
    SteamId,
    FriendCode,
    Matches,
    Wins,
    Losses,
    WinRate,
    Performance(PerformanceColumn),
}

impl PlayerColumn {
    pub(crate) const SEARCHABLE: [Self; 3] = [Self::Name, Self::SteamId, Self::FriendCode];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PerformanceColumn {
    Kills,
    Deaths,
    Assists,
    Healing,
    Damage,
    NetWorth,
}

impl PerformanceColumn {
    pub(crate) const ALL: [Self; 6] = [
        Self::Kills,
        Self::Deaths,
        Self::Assists,
        Self::Healing,
        Self::Damage,
        Self::NetWorth,
    ];

    pub(super) const fn label(self) -> &'static str {
        match self {
            Self::Kills => "Kills",
            Self::Deaths => "Deaths",
            Self::Assists => "Assists",
            Self::Healing => "Healing",
            Self::Damage => "Damage",
            Self::NetWorth => "Net worth",
        }
    }

    pub(super) const fn key(self) -> &'static str {
        match self {
            Self::Kills => "kills",
            Self::Deaths => "deaths",
            Self::Assists => "assists",
            Self::Healing => "healing",
            Self::Damage => "damage",
            Self::NetWorth => "net-worth",
        }
    }

    pub(crate) fn score(self, score: &Score) -> Option<u64> {
        match self {
            Self::Kills => score.values.kills,
            Self::Deaths => score.values.deaths,
            Self::Assists => score.values.assists,
            Self::Healing => score.values.hero_healing,
            Self::Damage => score.values.hero_damage,
            Self::NetWorth => score.values.net_worth,
        }
    }

    pub(crate) fn player(self, player: &SavedPlayer) -> Option<u64> {
        match self {
            Self::Kills => player.kills,
            Self::Deaths => player.deaths,
            Self::Assists => player.assists,
            Self::Healing => player.hero_healing,
            Self::Damage => player.hero_damage,
            Self::NetWorth => player.net_worth,
        }
    }
}

pub(crate) type PlayerSort = crate::table::Sort<PlayerColumn>;

impl Default for PlayerSort {
    fn default() -> Self {
        Self {
            column: PlayerColumn::Matches,
            is_descending: true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PlayerOutcome {
    Win,
    Loss,
    Unknown,
}

pub(crate) struct PlayerPage {
    pub(crate) page_number: usize,
    pub(crate) sort: PlayerSort,
    pub(crate) players: Page<SavedPlayer>,
    pub(crate) total_count: u64,
}

#[derive(Clone)]
pub(crate) struct SavedPlayer {
    pub(crate) id: String,
    pub(crate) steam_id: SteamId,
    pub(crate) name: Option<String>,
    pub(crate) matched_name: Option<String>,
    pub(crate) hero_id: Option<HeroId>,
    pub(crate) match_count: u64,
    pub(crate) wins: u64,
    pub(crate) losses: u64,
    pub(crate) kills: Option<u64>,
    pub(crate) deaths: Option<u64>,
    pub(crate) assists: Option<u64>,
    pub(crate) hero_damage: Option<u64>,
    pub(crate) hero_healing: Option<u64>,
    pub(crate) net_worth: Option<u64>,
}

pub(crate) struct PlayerDetail {
    pub(crate) aliases: Vec<String>,
    pub(crate) appearances: Vec<Appearance>,
    pub(crate) heroes: Vec<HeroRecord>,
    pub(crate) teammates: Vec<Partner>,
    pub(crate) opponents: Vec<Partner>,
    pub(crate) peers: Vec<Peer>,
    pub(crate) history_order: Vec<usize>,
}

#[derive(Clone)]
pub(crate) struct Appearance {
    pub(crate) game: SavedMatch,
    pub(crate) score: Score,
    pub(crate) outcome: PlayerOutcome,
}

pub(crate) struct HeroRecord {
    pub(crate) hero_id: Option<HeroId>,
    pub(crate) record: Outcomes,
    pub(crate) totals: [Option<u64>; PerformanceColumn::ALL.len()],
}

#[derive(Clone)]
pub(crate) struct Partner {
    pub(crate) id: String,
    pub(crate) name: Option<String>,
    pub(crate) hero_id: Option<HeroId>,
    pub(crate) position: usize,
    pub(crate) with: Outcomes,
    pub(crate) against: Outcomes,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Outcomes {
    pub(crate) match_count: u64,
    pub(crate) wins: u64,
    pub(crate) losses: u64,
}

pub(crate) struct Peer {
    pub(crate) partner: Partner,
    pub(crate) games: Vec<SharedGame>,
}

pub(crate) struct SharedGame {
    pub(crate) appearance: usize,
    pub(crate) hero_id: Option<HeroId>,
    pub(crate) is_teammate: bool,
}
