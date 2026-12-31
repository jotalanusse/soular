use std::fmt;

const SIGNON_TICK_RAW: u32 = u32::MAX;

/// Counted from the start of the map.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize)]
#[serde(transparent)]
pub struct GameTick(pub u32);

impl GameTick {
    pub fn from_signed(raw: i32) -> Option<Self> {
        u32::try_from(raw).ok().map(Self)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Tick {
    /// Stored as `0xFFFFFFFF` in the file.
    Signon,
    Game(GameTick),
}

impl Tick {
    pub fn from_raw(raw: u32) -> Self {
        if raw == SIGNON_TICK_RAW {
            Self::Signon
        } else {
            Self::Game(GameTick(raw))
        }
    }

    pub fn game_tick(self) -> Option<GameTick> {
        match self {
            Self::Signon => None,
            Self::Game(tick) => Some(tick),
        }
    }
}

impl From<GameTick> for Tick {
    fn from(tick: GameTick) -> Self {
        Self::Game(tick)
    }
}

impl fmt::Display for Tick {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Signon => formatter.write_str("signon"),
            Self::Game(tick) => tick.fmt(formatter),
        }
    }
}

display_as_number! {
    GameTick,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signon_is_all_bits_set_and_comes_before_every_game_tick() {
        assert_eq!(Tick::from_raw(u32::MAX), Tick::Signon);
        assert_eq!(Tick::from_raw(0), Tick::Game(GameTick(0)));
        assert_eq!(Tick::Signon.game_tick(), None);
        assert_eq!(Tick::Game(GameTick(7)).game_tick(), Some(GameTick(7)));
        assert!(Tick::Signon < Tick::Game(GameTick(0)));
    }
}
