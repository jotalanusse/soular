//! Valve's post-match summary of a demo (`CMsgMatchMetaDataContents` inside
//! `CCitadelUserMsg_PostMatchDetails`) and the victory before it, read for tests.
//!
//! The values are Valve's, unchanged and with nothing derived from them, so a test
//! can compare what soular computes with a source that shares none of its code.
//! Only tests depend on this crate (`cargo xtask conventions check`).

mod error;
mod summary;

pub use error::MatchSummaryError;

pub use summary::{
    AccountKey, Death, MatchSummary, MidBoss, Objective, Pause, PeriodicStats, Player, Position,
    PowerUpBuff, Victory,
};

/// The entity team (`m_iTeamNum`) of the summary's team 0: `ECitadelLobbyTeam` counts from
/// the first playing team, which entities number 2.
pub const FIRST_ENTITY_TEAM: i32 = 2;

/// Whether `seconds`, a time we compute, is Valve's whole second `valve_seconds` or at most
/// one second after it: the summary truncates its times to whole seconds.
pub fn is_within_the_second_after(seconds: f32, valve_seconds: u32) -> bool {
    let difference = f64::from(seconds) - f64::from(valve_seconds);
    (0.0..=1.0).contains(&difference)
}
