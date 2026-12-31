//! Valve's post-match summary of a demo (`CMsgMatchMetaDataContents` inside
//! `CCitadelUserMsg_PostMatchDetails`) and the victory before it, read for tests.
//!
//! The reader preserves Valve's values. Comparison helpers use only these raw
//! observations and share no code with the analysis being tested.
//! Only tests depend on this crate (`cargo xtask conventions check`).

mod error;
mod summary;

use soular_demo::ids::StringToken;

pub use error::MatchSummaryError;

pub use summary::{
    AccountKey, Death, MatchSummary, MidBoss, Objective, Pause, PeriodicStats, Player, Position,
    PowerUpBuff, Victory,
};

/// The entity team (`m_iTeamNum`) of the summary's team 0: `ECitadelLobbyTeam` counts from
/// the first playing team, which entities number 2.
pub const FIRST_ENTITY_TEAM: i32 = 2;

impl MatchSummary {
    /// The last sample describes victory. An unhatched Six Geese can add a
    /// team share before the balance settles. Hatching can instead duplicate
    /// a payout in the sample. Other teams keep the original exact target.
    pub fn victory_net_worth<'a>(
        &self,
        players: impl IntoIterator<Item = &'a Player>,
    ) -> Result<std::ops::RangeInclusive<u64>, MatchSummaryError> {
        const GEESE: StringToken = StringToken::from_name("upgrade_six_geese_a_laying");
        const HATCHED: StringToken = StringToken::from_name("upgrade_six_geese_a_laying_hatched");
        let (mut lower, mut upper) = (0, 0);
        for player in players {
            let owns = |item| {
                self.players
                    .iter()
                    .any(|other| other.team == player.team && other.unsold_items.contains(&item))
            };
            let sample = player.stats.last().ok_or(MatchSummaryError::MissingField {
                field: "players.stats",
            })?;
            let value = if owns(HATCHED) {
                sample.net_worth.min(player.net_worth)
            } else {
                sample.net_worth
            };
            lower += u64::from(value);
            upper += u64::from(if owns(GEESE) {
                value.max(player.net_worth)
            } else {
                value
            });
        }
        Ok(lower..=upper)
    }
}

/// Whether `seconds`, a time we compute, is Valve's whole second `valve_seconds` or at most
/// one second after it: the summary truncates its times to whole seconds.
pub fn is_within_the_second_after(seconds: f32, valve_seconds: u32) -> bool {
    let difference = f64::from(seconds) - f64::from(valve_seconds);
    (0.0..=1.0).contains(&difference)
}
