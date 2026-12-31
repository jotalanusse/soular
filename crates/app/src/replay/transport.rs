use std::time::Instant;

use soular_analysis::GameTick;

use super::model::{MatchTime, ReplayPosition};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SeekSurface {
    Trend,
    Difference,
    Timeline,
}

impl SeekSurface {
    pub(super) const fn index(self) -> usize {
        self as usize
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum PlaybackSpeed {
    Half,
    #[default]
    Normal,
    Double,
    Quadruple,
    Octuple,
}

impl PlaybackSpeed {
    pub(super) const ALL: [Self; 5] = [
        Self::Half,
        Self::Normal,
        Self::Double,
        Self::Quadruple,
        Self::Octuple,
    ];

    pub(super) const fn label(self) -> &'static str {
        match self {
            Self::Half => "0.5×",
            Self::Normal => "1×",
            Self::Double => "2×",
            Self::Quadruple => "4×",
            Self::Octuple => "8×",
        }
    }

    pub(super) const fn multiplier(self) -> f64 {
        match self {
            Self::Half => 0.5,
            Self::Normal => 1.,
            Self::Double => 2.,
            Self::Quadruple => 4.,
            Self::Octuple => 8.,
        }
    }
}

#[derive(Default)]
pub(super) struct Transport {
    committed: Option<ReplayPosition>,
    preview: Option<(SeekSurface, GameTick)>,
    playback: Option<Playback>,
    playback_start: Option<GameTick>,
    speed: PlaybackSpeed,
    is_frame_pending: bool,
}

impl Transport {
    pub(super) fn cursor(&self) -> Option<GameTick> {
        self.current().map(|position| position.tick)
    }

    pub(super) fn position(&self, time: MatchTime) -> ReplayPosition {
        self.current().unwrap_or_else(|| time.victory.into())
    }

    pub(super) fn tick(&self, time: MatchTime) -> GameTick {
        self.position(time).tick
    }

    pub(super) fn is_playing(&self) -> bool {
        self.playback.is_some()
    }

    pub(super) fn is_previewing(&self) -> bool {
        self.preview.is_some()
    }

    pub(super) fn is_advancing(&self) -> bool {
        self.is_playing() && !self.is_previewing()
    }

    pub(super) fn playback_start(&self) -> Option<GameTick> {
        self.playback_start.filter(|_| !self.is_previewing())
    }

    pub(super) fn preview(&mut self, surface: SeekSurface, tick: GameTick) -> bool {
        self.preview.replace((surface, tick)) != Some((surface, tick))
    }

    pub(super) fn leave(&mut self, surface: SeekSurface, now: Instant) -> bool {
        if self.preview.is_none_or(|(active, _)| active != surface) {
            return false;
        }
        self.clear_preview(now);
        true
    }

    pub(super) fn clear_preview(&mut self, now: Instant) {
        if self.preview.take().is_some() {
            self.reanchor(now);
        }
    }

    pub(super) fn scrub(&mut self, surface: SeekSurface, tick: GameTick) {
        self.preview(surface, tick);
        self.committed = Some(tick.into());
        self.playback_start = self.is_playing().then_some(tick);
    }

    pub(super) fn seek(&mut self, tick: GameTick, now: Instant) {
        self.preview = None;
        self.committed = Some(tick.into());
        self.playback_start = self.is_playing().then_some(tick);
        self.reanchor(now);
    }

    pub(super) fn toggle(&mut self, time: MatchTime, now: Instant) {
        if self.playback.take().is_none() {
            let origin = if let Some(position) = self
                .committed
                .filter(|position| position.tick != time.victory)
            {
                self.playback_start.get_or_insert(position.tick);
                position
            } else {
                self.playback_start = Some(time.start);
                time.start.into()
            };
            self.committed = Some(origin);
            self.playback = Some(Playback { origin, since: now });
        }
    }

    pub(super) fn adjacent_speed(&self, offset: isize) -> Option<PlaybackSpeed> {
        let index = PlaybackSpeed::ALL
            .iter()
            .position(|&speed| speed == self.speed)?;
        PlaybackSpeed::ALL
            .get(index.checked_add_signed(offset)?)
            .copied()
    }

    pub(super) fn set_speed(&mut self, speed: PlaybackSpeed, now: Instant) {
        if self.speed != speed {
            self.speed = speed;
            self.reanchor(now);
        }
    }

    pub(super) fn claim_frame(&mut self) -> bool {
        let should_queue = self.is_advancing() && !self.is_frame_pending;
        self.is_frame_pending |= should_queue;
        should_queue
    }

    pub(super) fn frame_delivered(&mut self) {
        self.is_frame_pending = false;
    }

    pub(super) fn advance(&mut self, time: MatchTime, now: Instant) -> bool {
        let Some(playback) = &self.playback else {
            return false;
        };
        if self.preview.is_some() {
            return false;
        }
        let elapsed = now
            .saturating_duration_since(playback.since)
            .mul_f64(self.speed.multiplier());
        let position = time.elapsed_position(playback.origin, elapsed);
        if position.tick == time.victory {
            self.playback = None;
        }
        self.committed.replace(position) != Some(position)
    }

    #[cfg(feature = "frame-bench")]
    pub(super) fn trial_position(&mut self, start: GameTick, position: ReplayPosition) {
        self.committed = Some(position);
        self.playback_start = Some(start);
    }

    fn current(&self) -> Option<ReplayPosition> {
        self.preview.map(|(_, tick)| tick.into()).or(self.committed)
    }

    fn reanchor(&mut self, now: Instant) {
        if let Some(playback) = &mut self.playback {
            if let Some(origin) = self.committed {
                *playback = Playback { origin, since: now };
            } else {
                self.playback = None;
            }
        }
    }
}

struct Playback {
    origin: ReplayPosition,
    since: Instant,
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn fractional_playback_freezes_and_preview_displays_exact_ticks() {
        let time = MatchTime::test_span(GameTick(1_000));
        let now = Instant::now();
        let half_tick = Duration::from_nanos(7_812_500);
        let mut transport = Transport::default();
        transport.toggle(time, now);
        assert!(transport.advance(time, now + half_tick));
        let position = transport.position(time);
        assert_eq!(position.tick, GameTick(0));
        assert_eq!(position.subtick.to_bits(), 0.5_f64.to_bits());
        transport.toggle(time, now + half_tick);
        assert_eq!(transport.playback_start(), Some(GameTick(0)));
        assert!(!transport.advance(time, now + Duration::from_secs(4)));
        assert_eq!(transport.position(time), position);
        assert!(transport.preview(SeekSurface::Trend, GameTick(741)));
        assert_eq!(transport.position(time), GameTick(741).into());
        assert_eq!(transport.playback_start(), None);
        let resume = now + Duration::from_secs(5);
        assert!(transport.leave(SeekSurface::Trend, resume));
        assert_eq!(transport.position(time), position);
        assert_eq!(transport.playback_start(), Some(GameTick(0)));
        transport.toggle(time, resume);
        assert!(transport.advance(time, resume + half_tick));
        assert_eq!(transport.position(time), GameTick(1).into());
    }

    #[test]
    fn preview_restores_the_tick_and_ignores_wall_time_until_exit() {
        let time = MatchTime::test_span(GameTick(1_000));
        let now = Instant::now();
        let at = |seconds| now + Duration::from_secs(seconds);
        let mut transport = Transport::default();
        transport.toggle(time, at(0));
        assert!(transport.advance(time, at(1)));
        assert_eq!(transport.position(time).tick, GameTick(64));
        assert!(transport.preview(SeekSurface::Trend, GameTick(741)));
        assert!(!transport.advance(time, at(4)));
        assert!(transport.preview(SeekSurface::Difference, GameTick(653)));
        assert!(!transport.leave(SeekSurface::Trend, at(5)));
        assert_eq!(transport.position(time).tick, GameTick(653));
        assert!(transport.leave(SeekSurface::Difference, at(6)));
        assert_eq!(transport.position(time).tick, GameTick(64));
        assert!(transport.advance(time, at(7)));
        assert_eq!(transport.position(time).tick, GameTick(128));
    }

    #[test]
    fn seeking_and_changing_speed_reanchor_playback_through_pause_and_resume() {
        let time = MatchTime::test_span(GameTick(2_000));
        let now = Instant::now();
        let at = |seconds| now + Duration::from_secs(seconds);
        let mut transport = Transport::default();
        assert_eq!(transport.position(time).tick, time.victory);
        transport.toggle(time, at(0));
        transport.scrub(SeekSurface::Timeline, GameTick(321));
        transport.scrub(SeekSurface::Timeline, GameTick(437));
        assert!(transport.leave(SeekSurface::Timeline, at(1)));
        assert_eq!(transport.position(time).tick, GameTick(437));
        assert_eq!(transport.playback_start(), Some(GameTick(437)));
        transport.set_speed(PlaybackSpeed::Double, at(1));
        assert_eq!(transport.playback_start(), Some(GameTick(437)));
        assert!(transport.advance(time, at(2)));
        assert_eq!(transport.position(time).tick, GameTick(565));
        transport.toggle(time, at(2));
        assert!(!transport.advance(time, at(5)));
        assert_eq!(transport.position(time).tick, GameTick(565));
        transport.toggle(time, at(5));
        assert!(transport.advance(time, at(6)));
        assert_eq!(transport.position(time).tick, GameTick(693));
        transport.set_speed(PlaybackSpeed::Octuple, at(6));
        assert_eq!(transport.position(time).tick, GameTick(693));
        assert!(transport.advance(time, at(7)));
        assert_eq!(transport.position(time).tick, GameTick(1_205));
        assert!(transport.advance(time, at(10)));
        assert_eq!(transport.position(time).tick, time.victory);
        assert!(!transport.is_playing());
        transport.seek(time.start, at(11));
        assert_eq!(transport.position(time).tick, time.start);
        assert_eq!(transport.playback_start(), None);
    }
}
