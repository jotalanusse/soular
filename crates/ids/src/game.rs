const GAME_DIRECTORY_PREFIX: &str = "citadel_v";

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
#[serde(transparent)]
pub struct GameVersion(pub u32);

impl GameVersion {
    /// Accepts both Unix and Windows path separators.
    pub fn from_game_directory(game_directory: &str) -> Option<Self> {
        game_directory
            .split(['/', '\\'])
            .filter_map(|component| component.strip_prefix(GAME_DIRECTORY_PREFIX))
            .find_map(|digits| digits.parse().ok())
            .map(Self)
    }
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
#[serde(transparent)]
pub struct MatchId(pub u64);

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
#[serde(transparent)]
pub struct HeroId(pub u32);

/// A lane of the map, as the replay and the map's game files number it (Valve's
/// `CMsgLaneColor`). Its name and colour are in the map's game files.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
#[serde(transparent)]
pub struct Lane(pub i16);

display_as_number! {
    GameVersion,
    HeroId,
    MatchId,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unix_and_windows_paths_are_parsed() {
        assert_eq!(
            GameVersion::from_game_directory("/opt/srcds/deadlock/citadel_v6821/citadel"),
            Some(GameVersion(6821))
        );
        assert_eq!(
            GameVersion::from_game_directory(r"C:\games\citadel_v6712\citadel"),
            Some(GameVersion(6712))
        );
    }

    #[test]
    fn missing_or_malformed_versions_are_none() {
        assert_eq!(
            GameVersion::from_game_directory("/opt/srcds/deadlock/citadel"),
            None
        );
        assert_eq!(
            GameVersion::from_game_directory("/games/citadel_vinvalid/citadel"),
            None
        );
        assert_eq!(GameVersion::from_game_directory(""), None);
    }
}
