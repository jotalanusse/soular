mod combat;
mod corpus;
mod hero_states;
mod player_counters;
mod spatial;
mod spectator_timers;
mod world;

use soular_analysis::ReplayAnalysis;
use soular_test_support::TestResult;

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a replay's tick count is positive and far below `u32::MAX`"
)]
fn ticks_in(replay: &ReplayAnalysis, seconds: u32) -> TestResult<u32> {
    let interval = replay.tick_interval_seconds().ok_or("no tick interval")?;
    Ok((f64::from(seconds) / f64::from(interval)).round() as u32)
}
