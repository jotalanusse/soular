const ACCOUNT_ID_MASK: u64 = 0xffff_ffff;

/// The slot used by the post-match roster and the controller's lobby slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize)]
#[serde(transparent)]
pub struct LobbyPlayerSlot(pub u32);

/// The controller entity index is the slot plus one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize)]
#[serde(transparent)]
pub struct PlayerSlot(pub u32);

impl PlayerSlot {
    /// Negative values mean no player.
    pub fn from_signed(raw: i32) -> Option<Self> {
        u32::try_from(raw).ok().map(Self)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize)]
#[serde(transparent)]
pub struct SteamId(pub u64);

impl SteamId {
    pub fn account_id(self) -> AccountId {
        AccountId((self.0 & ACCOUNT_ID_MASK) as u32)
    }
}

/// The low 32 bits of a [`SteamId`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize)]
#[serde(transparent)]
pub struct AccountId(pub u32);

/// Server-assigned client id used by game events (Valve's `userid`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize)]
#[serde(transparent)]
pub struct UserId(pub i32);

/// Numeric meanings come from versioned game data.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize)]
#[serde(transparent)]
pub struct Team(pub u32);

impl Team {
    pub fn from_signed(raw: i32) -> Option<Self> {
        u32::try_from(raw).ok().map(Self)
    }
}

display_as_number! {
    AccountId,
    LobbyPlayerSlot,
    PlayerSlot,
    SteamId,
    Team,
    UserId,
}

position_id! {
    PlayerSlot,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn negative_slots_are_no_player() {
        assert_eq!(PlayerSlot::from_signed(-1), None);
        assert_eq!(PlayerSlot::from_signed(3), Some(PlayerSlot(3)));
    }

    #[test]
    fn the_account_id_is_the_low_half_of_the_steam_id() {
        assert_eq!(
            SteamId(0x1234_5678_9abc_def0).account_id(),
            AccountId(0x9abc_def0)
        );
    }
}
