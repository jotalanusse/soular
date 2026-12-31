//! Valve's post-match summary of a demo (`CMsgMatchMetaDataContents` inside
//! `CCitadelUserMsg_PostMatchDetails`) and the victory before it, read for tests.
//!
//! The reader preserves Valve's values. Comparison helpers use only these raw
//! observations and share no code with the analysis being tested.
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

/// At victory the controller can have received part of the income between
/// the last periodic sample and the settled balance. The settled value also
/// rules out a duplicated Six Geese payout in the periodic sample.
pub fn victory_net_worth<'a>(
    players: impl IntoIterator<Item = &'a Player>,
) -> Result<std::ops::RangeInclusive<u64>, MatchSummaryError> {
    let mut lower = 0;
    let mut settled = 0;
    for player in players {
        let sample = player.stats.last().ok_or(MatchSummaryError::MissingField {
            field: "players.stats",
        })?;
        lower += u64::from(sample.net_worth.min(player.net_worth));
        settled += u64::from(player.net_worth);
    }
    Ok(lower..=settled)
}

/// Whether `seconds`, a time we compute, is Valve's whole second `valve_seconds` or at most
/// one second after it: the summary truncates its times to whole seconds.
pub fn is_within_the_second_after(seconds: f32, valve_seconds: u32) -> bool {
    let difference = f64::from(seconds) - f64::from(valve_seconds);
    (0.0..=1.0).contains(&difference)
}
