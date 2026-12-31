use std::path::PathBuf;

use soular_analysis::{
    BridgeBuffKind, GameTick, GameVersion, HeroId, Lane, LobbyPlayerSlot, MatchId, MatchTeam,
    WorldPosition,
};
use soular_ids::SteamId;

pub(crate) use soular_analysis::PlayerName as RecordedName;

pub(crate) const HISTORY_INTERVAL_SECONDS: u32 = 10;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ReplayFile {
    pub(crate) path: PathBuf,
    pub(crate) path_key: Vec<u8>,
    pub(crate) sha256: Option<[u8; 32]>,
    pub(crate) size_bytes: i64,
    pub(crate) modified_ns: i64,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) enum ReplayMap {
    Midtown,
    Start,
    Unknown(String),
    Missing,
}

impl ReplayMap {
    pub(crate) fn from_name(name: Option<&str>) -> Self {
        match name {
            Some("dl_midtown") => Self::Midtown,
            Some("start") => Self::Start,
            Some(other) => Self::Unknown(other.to_owned()),
            None => Self::Missing,
        }
    }

    pub(crate) fn name(&self) -> Option<&str> {
        match self {
            Self::Midtown => Some("dl_midtown"),
            Self::Start => Some("start"),
            Self::Unknown(name) => Some(name),
            Self::Missing => None,
        }
    }
}

#[derive(PartialEq)]
pub(crate) struct MatchRecord {
    pub(crate) started_at: Option<i64>,
    pub(crate) match_id: Option<MatchId>,
    pub(crate) game_version: GameVersion,
    pub(crate) map: ReplayMap,
    pub(crate) server_name: Option<String>,
    pub(crate) build_number: Option<i32>,
    pub(crate) patch_version: Option<i32>,
    pub(crate) demo_version: Option<String>,
    pub(crate) replay_tick_count: Option<usize>,
    pub(crate) first_tick: GameTick,
    pub(crate) victory_tick: GameTick,
    pub(crate) winner: Option<MatchTeam>,
    pub(crate) tick_interval_seconds: f32,
    pub(crate) duration_ms: u64,
    pub(crate) events: Vec<SavedEvent>,
    pub(crate) players: Vec<PlayerRecord>,
    pub(crate) teams: [TeamRecord; 2],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StructureKind {
    Guardian,
    Walker,
    Shrine,
    BaseGuardian,
    PatronPhaseOne,
    PatronPhaseTwo,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SavedEventKind {
    Structure {
        owner: MatchTeam,
        kind: StructureKind,
        lane: Option<Lane>,
    },
    MidBossArrived,
    BridgeBuffArrived(BridgeBuffKind),
    BridgeBuffCollected {
        buff: BridgeBuffKind,
        slot: LobbyPlayerSlot,
    },
    RejuvenatorDescending,
    RiftOpened,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SavedEvent {
    pub(crate) tick: GameTick,
    pub(crate) elapsed_ms: u64,
    pub(crate) kind: SavedEventKind,
}

#[derive(Default, PartialEq)]
pub(crate) struct SavedHistory {
    pub(crate) events: Vec<SavedEvent>,
    pub(crate) players: Vec<SavedParticipant>,
    pub(crate) teams: [Vec<Sample<TeamValues>>; 2],
}

#[derive(PartialEq)]
pub(crate) struct SavedParticipant {
    pub(crate) player_id: Option<String>,
    pub(crate) slot: LobbyPlayerSlot,
    pub(crate) hero_id: Option<HeroId>,
    pub(crate) team: MatchTeam,
    pub(crate) names: Vec<RecordedName>,
    pub(crate) samples: Vec<Sample<PlayerValues>>,
}

impl SavedParticipant {
    pub(crate) fn sample_at(&self, elapsed_ms: u64) -> Option<&Sample<PlayerValues>> {
        let end = self
            .samples
            .partition_point(|sample| sample.elapsed_ms <= elapsed_ms);
        self.samples[..end].last()
    }
}

#[derive(PartialEq)]
pub(crate) struct PlayerRecord {
    pub(crate) lobby_player_slot: LobbyPlayerSlot,
    pub(crate) team: MatchTeam,
    pub(crate) steam_id: Option<SteamId>,
    pub(crate) hero_id: Option<HeroId>,
    pub(crate) original_lane: Option<Lane>,
    pub(crate) names: Vec<RecordedName>,
    pub(crate) values: PlayerValues,
    pub(crate) samples: Vec<Sample<PlayerValues>>,
}

#[derive(PartialEq, Eq)]
pub(crate) struct TeamRecord {
    pub(crate) team: MatchTeam,
    pub(crate) values: TeamValues,
    pub(crate) samples: Vec<Sample<TeamValues>>,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Sample<T> {
    pub(crate) tick: GameTick,
    pub(crate) elapsed_ms: u64,
    pub(crate) values: T,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct TeamValues {
    pub(crate) rifts_won: Option<u64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct PlayerValues {
    pub(crate) kills: Option<u64>,
    pub(crate) deaths: Option<u64>,
    pub(crate) assists: Option<u64>,
    pub(crate) hero_damage: Option<u64>,
    pub(crate) hero_healing: Option<u64>,
    pub(crate) objective_damage: Option<u64>,
    pub(crate) last_hits: Option<u64>,
    pub(crate) net_worth: Option<u64>,
    pub(crate) distance_mm: Option<u64>,
    pub(crate) light_melee_hits: Option<u64>,
    pub(crate) heavy_melee_hits: Option<u64>,
    pub(crate) melee_parries: Option<u64>,
    pub(crate) incoming_melee_attacks: Option<u64>,
    pub(crate) times_parried: Option<u64>,
    pub(crate) bag_souls: Option<u64>,
    pub(crate) current_health: Option<u64>,
    pub(crate) max_health: Option<u64>,
    pub(crate) golden_statue_buffs: Option<u64>,
    pub(crate) bridge_buffs: Option<u64>,
    pub(crate) rejuvenators: Option<u64>,
    pub(crate) position: Option<WorldPosition>,
    pub(crate) is_alive: Option<bool>,
}

pub(crate) fn match_start_ms(unix_seconds: u32) -> i64 {
    i64::from(unix_seconds) * 1_000
}

pub(crate) fn server_region(server: &str) -> Option<&str> {
    let (region, _host) = server
        .strip_prefix("Valve Deadlock ")?
        .strip_suffix(')')?
        .split_once(" Server (")?;
    (!region.is_empty()
        && region
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || matches!(byte, b'_' | b'-')))
    .then_some(region)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_maps_keep_their_original_name_and_do_not_become_midtown() {
        assert!(matches!(ReplayMap::from_name(None), ReplayMap::Missing));
        for name in ["start", "dl_midtown", "dl_future"] {
            assert_eq!(ReplayMap::from_name(Some(name)).name(), Some(name));
        }
        assert!(matches!(
            ReplayMap::from_name(Some("dl_future")),
            ReplayMap::Unknown(_)
        ));
    }

    #[test]
    fn only_explicit_server_regions_are_preserved() {
        assert_eq!(
            server_region("Valve Deadlock us_west Server (host)"),
            Some("us_west")
        );
        assert_eq!(
            server_region("Valve Deadlock dpkt-london Server (host)"),
            Some("dpkt-london")
        );
        assert_eq!(server_region("custom server (host)"), None);
        assert_eq!(server_region("Valve Deadlock  Server (host)"), None);
    }
}
