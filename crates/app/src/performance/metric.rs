use std::time::Duration;

use crate::diagnostics::performance::{History, Sample};
use crate::format::{FramesPerSecond, MIB, Milliseconds, memory_size, usage_percent};

#[derive(Clone, Copy)]
pub(super) enum Metric {
    Memory,
    Cpu,
    Gpu,
    Fps,
    FrameTime,
}

impl Metric {
    pub(super) const fn id(self) -> &'static str {
        match self {
            Self::Memory => "performance-memory",
            Self::Cpu => "performance-cpu",
            Self::Gpu => "performance-gpu",
            Self::Fps => "performance-fps",
            Self::FrameTime => "performance-frame-time",
        }
    }

    pub(super) const fn label(self) -> &'static str {
        match self {
            Self::Memory => "Resident memory",
            Self::Cpu => "CPU usage",
            Self::Gpu => "GPU usage",
            Self::Fps => "Playback frame rate",
            Self::FrameTime => "Frame interval · p95",
        }
    }

    pub(super) const fn empty_message(self) -> &'static str {
        match self {
            Self::Memory | Self::Cpu => "No samples yet",
            Self::Gpu => "No GPU readings",
            Self::Fps | Self::FrameTime => "Play a replay to record frames",
        }
    }

    pub(super) fn latest(self, history: &History, duration: Duration) -> Option<String> {
        let sample = match self {
            Self::Fps | Self::FrameTime => history.last_playback_sample(duration),
            Self::Memory | Self::Cpu | Self::Gpu => history.samples.back(),
        };
        self.format(sample?)
    }

    pub(super) fn format(self, sample: &Sample) -> Option<String> {
        Some(match self {
            Self::Memory => memory_size(sample.ram?).to_string(),
            Self::Cpu | Self::Gpu => usage_percent(self.value(sample)?).to_string(),
            Self::Fps => FramesPerSecond(sample.frames?.fps).to_string(),
            Self::FrameTime => Milliseconds(sample.frames?.p95_ms).to_string(),
        })
    }

    pub(super) fn value(self, sample: &Sample) -> Option<f64> {
        match self {
            Self::Memory => sample.ram.map(display_bytes),
            Self::Cpu => sample.cpu,
            Self::Gpu => sample.gpu,
            Self::Fps => sample.frames.map(|f| f.fps),
            Self::FrameTime => sample.frames.map(|f| f.p95_ms),
        }
    }

    pub(super) fn scale(self, history: &History, duration: Duration) -> (f64, [String; 3]) {
        match self {
            Self::Cpu | Self::Gpu => (100., ["100%".into(), "50%".into(), "0".into()]),
            Self::Memory => {
                let peak = history
                    .samples_in(duration)
                    .filter_map(|s| s.ram)
                    .max()
                    .unwrap_or(0);
                let limit = crate::chart::padded_limit(peak.div_ceil(MIB)).saturating_mul(MIB);
                (
                    display_bytes(limit),
                    [
                        memory_size(limit).to_string(),
                        memory_size(limit / 2).to_string(),
                        "0".into(),
                    ],
                )
            }
            Self::Fps | Self::FrameTime => {
                const STEP: f64 = 5.;
                const HEADROOM: f64 = 1.1;
                let peak = history
                    .samples_in(duration)
                    .filter_map(|s| self.value(s))
                    .fold(0., f64::max);
                let limit = (peak * HEADROOM / STEP).ceil().max(1.) * STEP;
                let label = |value| {
                    if matches!(self, Self::Fps) {
                        FramesPerSecond(value).to_string()
                    } else {
                        Milliseconds(value).to_string()
                    }
                };
                (limit, [label(limit), label(limit / 2.), "0".into()])
            }
        }
    }
}

#[expect(
    clippy::cast_precision_loss,
    reason = "chart geometry needs only display precision"
)]
fn display_bytes(bytes: u64) -> f64 {
    bytes as f64
}
