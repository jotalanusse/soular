use crate::step_history::StepHistory;
use crate::{AnalysisError, GameTick, MatchBounds};

/// An interval of paused server time. The resume tick is `None` if the pause continued through victory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MatchPause {
    pub start: GameTick,
    pub resume: Option<GameTick>,
}

/// A conversion from replay ticks to the match clock and the server time used by ability deadlines.
#[derive(Debug, Clone)]
pub struct MatchClock {
    bounds: MatchBounds,
    server_start: GameTick,
    interval_seconds: f32,
    changes: StepHistory<ClockState>,
}

impl MatchClock {
    /// The server tick interval, finite and above zero.
    pub fn interval_seconds(&self) -> f32 {
        self.interval_seconds
    }

    /// The match clock at `tick`, clamped to the match bounds: the game time less the game
    /// start, in unrounded seconds.
    pub fn seconds_at(&self, tick: GameTick) -> f32 {
        let tick = self.clamp(tick);
        let state = self.state_at(tick);
        self.game_time(tick, state) - state.game_start_seconds
    }

    /// Pause-adjusted server seconds in the same time domain as `GameTime_t` fields, unrounded.
    /// It is exact, the `f64` product of running ticks and the interval, while the interval
    /// is a power of two and server ticks stay below 2²⁴, about 72 hours at 64 ticks a
    /// second: then each `f32` product and the difference are exact. The corpus test checks
    /// both on every demo.
    pub fn game_time_at(&self, tick: GameTick) -> f32 {
        let tick = self.clamp(tick);
        self.game_time(tick, self.state_at(tick))
    }

    #[expect(
        clippy::cast_precision_loss,
        reason = "the match clock uses the server's float32 arithmetic"
    )]
    fn game_time(&self, tick: GameTick, state: ClockState) -> f32 {
        let server_tick = u64::from(self.server_start.0) + u64::from(tick.0);
        let running_tick = state
            .paused_at
            .map_or(server_tick, |pause| server_tick.min(u64::from(pause)));
        running_tick as f32 * self.interval_seconds
            - state.completed_pause_ticks as f32 * self.interval_seconds
    }

    /// Whether the server clock was paused at this tick, clamped to the match bounds.
    pub fn is_paused_at(&self, tick: GameTick) -> bool {
        self.state_at(self.clamp(tick)).paused_at.is_some()
    }

    /// The pauses observed during live play, in tick order.
    pub fn pauses(&self) -> impl Iterator<Item = MatchPause> + '_ {
        let mut active = None;
        let mut changes = self.changes.changes().iter();
        std::iter::from_fn(move || {
            for (tick, state) in changes.by_ref() {
                match (active, state.paused_at) {
                    (None, Some(server_tick)) => {
                        let start = GameTick(server_tick.saturating_sub(self.server_start.0));
                        active = Some(self.clamp(start));
                    }
                    (Some(start), None) => {
                        active = None;
                        return Some(MatchPause {
                            start,
                            resume: Some(*tick),
                        });
                    }
                    _ => {}
                }
            }
            active.take().map(|start| MatchPause {
                start,
                resume: None,
            })
        })
    }

    fn clamp(&self, tick: GameTick) -> GameTick {
        tick.clamp(self.bounds.first_tick, self.bounds.victory_tick)
    }

    fn state_at(&self, tick: GameTick) -> ClockState {
        self.changes.at(tick).copied().unwrap_or_default()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(super) struct ClockState {
    pub(super) game_start_seconds: f32,
    pub(super) completed_pause_ticks: i32,
    pub(super) paused_at: Option<u32>,
}

#[derive(Default)]
pub(super) struct MatchClockCollector {
    changes: StepHistory<ClockState>,
}

impl MatchClockCollector {
    pub(super) fn record(&mut self, tick: GameTick, state: ClockState) {
        self.changes.record(tick, state);
    }

    pub(super) fn finish(
        self,
        bounds: MatchBounds,
        server_start: Option<GameTick>,
        interval_seconds: Option<f32>,
    ) -> Result<MatchClock, AnalysisError> {
        let Some(server_start) = server_start else {
            return Err(AnalysisError::MissingServerStartTick);
        };
        let interval_seconds = interval_seconds.ok_or(AnalysisError::MissingTickInterval)?;
        let changes = self.changes.changes();
        if changes.first().map(|(tick, _)| *tick) != Some(bounds.first_tick)
            || changes.iter().any(|(_, state)| {
                !state.game_start_seconds.is_finite() || state.completed_pause_ticks < 0
            })
        {
            return Err(AnalysisError::MissingMatchClock);
        }
        Ok(MatchClock {
            bounds,
            server_start,
            interval_seconds,
            changes: self.changes,
        })
    }
}
