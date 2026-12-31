use std::time::{Duration, Instant};

use crate::diagnostics::performance::Frames;

const SAMPLE_DURATION: Duration = Duration::from_secs(1);

#[derive(Default)]
pub(crate) struct PlaybackFrameRate {
    start: Option<Instant>,
    intervals: u32,
    fps: Option<f64>,
    previous: Option<Instant>,
    timings: Vec<Duration>,
    live: Option<Frames>,
}

impl PlaybackFrameRate {
    pub(crate) fn live(&self) -> Option<Frames> {
        self.live
    }

    pub(crate) fn record(&mut self, now: Instant) {
        if let Some(previous) = self.previous.replace(now) {
            self.timings.push(now.duration_since(previous));
        }
        let Some(start) = self.start else {
            self.start = Some(now);
            return;
        };
        self.intervals += 1;
        let elapsed = now.duration_since(start);
        if elapsed >= SAMPLE_DURATION {
            let fps = f64::from(self.intervals) / elapsed.as_secs_f64();
            self.fps = Some(fps);
            if !self.timings.is_empty() {
                let index = (self.timings.len() * 95).div_ceil(100) - 1;
                let (_, p95, _) = self.timings.select_nth_unstable(index);
                self.live = Some(Frames {
                    fps,
                    p95_ms: p95.as_secs_f64() * 1000.,
                });
                self.timings.clear();
            }
            self.start = Some(now);
            self.intervals = 0;
        }
    }

    pub(crate) fn interrupt(&mut self) {
        self.previous = None;
        self.timings.clear();
        self.live = None;
        self.start = None;
        self.intervals = 0;
    }

    pub(crate) fn last_fps(&self) -> Option<f64> {
        self.fps
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_percentile_reports_stalls_and_clears_when_playback_stops() {
        let mut meter = PlaybackFrameRate::default();
        let mut now = Instant::now();
        meter.record(now);
        for millis in [10; 90].into_iter().chain([100]) {
            now += Duration::from_millis(millis);
            meter.record(now);
        }
        let frames = meter.live().unwrap();
        assert_eq!(frames.fps, 91.);
        assert_eq!(frames.p95_ms, 10.);
        meter.interrupt();
        assert!(meter.live().is_none());
        let resumed = now + Duration::from_secs(15);
        meter.record(resumed);
        meter.record(resumed + Duration::from_secs(1));
        let frames = meter.live().unwrap();
        assert_eq!(frames.fps, 1.);
        assert_eq!(frames.p95_ms, 1000.);
    }

    #[test]
    fn samples_drawn_frames_and_excludes_time_away_from_playback() {
        let mut sample = PlaybackFrameRate::default();
        let start = Instant::now();
        sample.record(start);
        sample.record(start + Duration::from_millis(500));
        assert_eq!(sample.last_fps(), None);
        sample.interrupt();
        let resume = start + Duration::from_secs(10);
        for index in 0..=50 {
            sample.record(resume + Duration::from_millis(index * 20));
        }
        assert_eq!(sample.last_fps(), Some(50.));
        sample.interrupt();
        assert_eq!(sample.last_fps(), Some(50.));
    }
}
