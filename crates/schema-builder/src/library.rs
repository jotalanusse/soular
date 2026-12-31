use std::fmt;
use std::path::PathBuf;

pub const STEAM_LIBRARY_NAMES: [&str; 2] = ["steam_api64.dll", "steamnetworkingsockets.dll"];

pub(crate) const STEAM_NAME_PART: &str = "steam";

#[cfg(windows)]
pub(crate) const STEAM_CLIENT_LIBRARY_NAMES: [&str; 2] = ["steamclient64.dll", "steamclient.dll"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum GameLibrary {
    Tier0,
    SchemaSystem,
    /// `game/bin/win64/animationsystem.dll`, for the animation types entity fields
    /// use (such as `HSequence`).
    AnimationSystem,
    NetworkSystem,
    Server,
    Engine,
}

impl GameLibrary {
    /// Archived inputs, including the engine used for static message bindings.
    pub const ALL: [Self; 6] = [
        Self::Tier0,
        Self::SchemaSystem,
        Self::AnimationSystem,
        Self::NetworkSystem,
        Self::Server,
        Self::Engine,
    ];

    /// Libraries loaded by the isolated schema builder, in load order.
    pub const SCHEMA: [Self; 5] = [
        Self::Tier0,
        Self::SchemaSystem,
        Self::AnimationSystem,
        Self::NetworkSystem,
        Self::Server,
    ];

    pub fn file_name(self) -> &'static str {
        match self {
            Self::Tier0 => "tier0.dll",
            Self::SchemaSystem => "schemasystem.dll",
            Self::AnimationSystem => "animationsystem.dll",
            Self::NetworkSystem => "networksystem.dll",
            Self::Server => "server.dll",
            Self::Engine => "engine2.dll",
        }
    }

    pub fn directories(self) -> &'static [&'static str] {
        match self {
            Self::Tier0
            | Self::SchemaSystem
            | Self::AnimationSystem
            | Self::NetworkSystem
            | Self::Engine => &["game", "bin", "win64"],
            Self::Server => &["game", "citadel", "bin", "win64"],
        }
    }

    pub fn relative_path(self) -> PathBuf {
        let mut path: PathBuf = self.directories().iter().collect();
        path.push(self.file_name());
        path
    }
}

impl fmt::Display for GameLibrary {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.file_name())
    }
}
