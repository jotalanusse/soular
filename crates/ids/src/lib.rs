macro_rules! display_as_number {
    ($($id:ty,)*) => {$(
        impl std::fmt::Display for $id {
            fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                self.0.fmt(formatter)
            }
        }
    )*};
}

macro_rules! serde_as_decimal_string {
    ($($id:ty,)*) => {$(
        impl serde::Serialize for $id {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.collect_str(self)
            }
        }

        impl<'de> serde::Deserialize<'de> for $id {
            fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                String::deserialize(deserializer)?
                    .parse()
                    .map_err(serde::de::Error::custom)
            }
        }
    )*};
}

macro_rules! position_id {
    ($($id:ty,)*) => {$(
        impl $id {
            /// The number of positions an id can name.
            pub const COUNT: usize = 1 << u32::BITS;

            /// `None` when the position is past `u32::MAX`.
            pub fn from_position(position: usize) -> Option<Self> {
                u32::try_from(position).ok().map(Self)
            }

            pub const fn as_usize(self) -> usize {
                self.0 as usize
            }
        }
    )*};
}

mod depot;
mod entity;
mod game;
mod message;
mod player;
mod sha256;
mod table;
mod tick;
mod token;

pub use depot::{AppId, DepotId, DepotManifestId, InvalidDepotId};
pub use entity::{ClassId, EntityHandle, EntityIndex, EntitySerial};
pub use game::{GameVersion, HeroId, Lane, MatchId};
pub use message::{LegacyEventId, MessageId};
pub use player::{AccountId, LobbyPlayerSlot, PlayerSlot, SteamId, Team, UserId};
pub use sha256::{Sha256, Sha256Hasher};
pub use table::{RowIndex, TableId};
pub use tick::{GameTick, Tick};
pub use token::StringToken;
