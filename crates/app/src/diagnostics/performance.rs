#[cfg(test)]
mod tests;

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use gpui_kit::{App, Context, Task, WeakEntity};

use super::gpu::AdapterUsage;
use super::process::ProcessMonitor;
use crate::replay::ReplayView;

const SAMPLE_INTERVAL: Duration = Duration::from_secs(1);
pub(crate) const HISTORY_RETENTION: Duration = Duration::from_mins(10);

#[derive(Clone, Copy, Default)]
pub(crate) struct Frames {
    pub(crate) fps: f64,
    pub(crate) p95_ms: f64,
}

#[derive(Clone, Copy)]
pub(crate) struct Sample {
    pub(crate) at: Instant,
    pub(crate) ram: Option<u64>,
    pub(crate) cpu: Option<f64>,
    pub(crate) frames: Option<Frames>,
    pub(crate) gpu: Option<f64>,
    pub(crate) is_segment_start: bool,
}

#[derive(Default)]
pub(crate) struct History {
    pub(crate) samples: VecDeque<Sample>,
    pub(crate) events: VecDeque<Instant>,
    pub(crate) peak_ram: Option<u64>,
}

impl History {
    fn first_index(&self, duration: Duration) -> usize {
        self.samples.back().map_or(0, |end| {
            self.samples
                .partition_point(|sample| end.at.duration_since(sample.at) > duration)
        })
    }

    pub(crate) fn samples_in(
        &self,
        duration: Duration,
    ) -> impl DoubleEndedIterator<Item = &Sample> {
        self.samples.range(self.first_index(duration)..)
    }

    pub(crate) fn events_in(&self, duration: Duration) -> impl Iterator<Item = Instant> {
        let end = self.samples.back().map(|s| s.at);
        self.events.iter().copied().filter(move |&at| {
            end.is_some_and(|end| at <= end && end.duration_since(at) <= duration)
        })
    }

    pub(crate) fn last_playback_sample(&self, duration: Duration) -> Option<&Sample> {
        self.samples_in(duration)
            .rev()
            .find(|sample| sample.frames.is_some())
    }

    pub(crate) fn sample_at_age(&self, age: Duration, duration: Duration) -> Option<Sample> {
        if age > duration {
            return None;
        }
        let at = self.samples.back()?.at.checked_sub(age)?;
        let right = self.samples.partition_point(|sample| sample.at < at);
        let next = self.samples.get(right)?;
        if right == self.first_index(duration) {
            return (next.at - at <= SAMPLE_INTERVAL / 2).then_some(*next);
        }
        let previous = self.samples.get(right.checked_sub(1)?)?;
        let before = at - previous.at;
        let after = next.at - at;
        if next.is_segment_start && before.min(after) > SAMPLE_INTERVAL / 2 {
            return None;
        }
        Some(if before < after { *previous } else { *next })
    }

    fn prune(&mut self, now: Instant) {
        while self
            .samples
            .front()
            .is_some_and(|s| now.duration_since(s.at) > HISTORY_RETENTION)
        {
            self.samples.pop_front();
        }
        while self
            .events
            .front()
            .is_some_and(|at| now.duration_since(*at) > HISTORY_RETENTION)
        {
            self.events.pop_front();
        }
    }

    #[cfg(test)]
    fn sample(end: Instant) -> Option<Self> {
        let mut history = Self::default();
        for second in 0..120_u32 {
            let step = f64::from(second % 10);
            history.record(Sample {
                at: end.checked_sub(Duration::from_secs(u64::from(119 - second)))?,
                ram: Some((640 + u64::from(second)) << 20),
                cpu: Some(4. + step),
                frames: (second >= 90).then_some(Frames {
                    fps: 60.,
                    p95_ms: 17.5,
                }),
                gpu: Some(10. + step / 2.),
                is_segment_start: false,
            });
        }
        history.events = [100, 92, 30]
            .into_iter()
            .map(|seconds| end.checked_sub(Duration::from_secs(seconds)))
            .collect::<Option<_>>()?;
        Some(history)
    }

    fn record(&mut self, mut sample: Sample) {
        self.prune(sample.at);
        sample.is_segment_start = self
            .samples
            .back()
            .is_none_or(|last| sample.at.duration_since(last.at) > SAMPLE_INTERVAL * 2);
        self.peak_ram = self.peak_ram.max(sample.ram);
        self.samples.push_back(sample);
    }
}

pub(crate) struct PerformanceSampler {
    pub(crate) history: History,
    pub(crate) adapters: Vec<AdapterUsage>,
    replay: WeakEntity<ReplayView>,
    worker: Task<()>,
}

impl PerformanceSampler {
    pub(crate) fn new(replay: WeakEntity<ReplayView>, cx: &mut Context<Self>) -> Self {
        Self {
            history: History::default(),
            adapters: Vec::new(),
            replay,
            worker: Self::start(cx),
        }
    }

    fn start(cx: &Context<Self>) -> Task<()> {
        let executor = cx.background_executor().clone();
        cx.spawn(async move |sampler, cx| {
            let mut process = executor.spawn(async { ProcessMonitor::new() }).await;
            loop {
                let (returned, sample, at) = executor
                    .spawn(async move {
                        let sample = process.sample();
                        (process, sample, Instant::now())
                    })
                    .await;
                process = returned;
                if sampler
                    .update(cx, |sampler, cx| {
                        let frames = sampler
                            .replay
                            .upgrade()
                            .and_then(|view| view.read(cx).live_frames(cx));
                        let gpu = sample
                            .adapters
                            .iter()
                            .filter_map(|row| row.percent)
                            .max_by(f64::total_cmp);
                        sampler.adapters = sample.adapters;
                        sampler.history.record(Sample {
                            at,
                            ram: sample.ram,
                            cpu: sample.cpu,
                            frames,
                            gpu,
                            is_segment_start: false,
                        });
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
                executor.timer(SAMPLE_INTERVAL).await;
            }
        })
    }

    #[cfg(test)]
    pub(crate) fn show_sample(&mut self, cx: &mut Context<Self>) {
        self.worker = Task::ready(());
        self.history = History::sample(Instant::now()).unwrap_or_default();
        self.adapters = vec![AdapterUsage {
            name: "Sample graphics card".into(),
            percent: Some(14.5),
        }];
        cx.notify();
    }

    pub(crate) fn is_collecting(&self) -> bool {
        !self.worker.is_ready()
    }

    pub(crate) fn mark(&mut self) {
        let now = Instant::now();
        self.history.prune(now);
        self.history.events.push_back(now);
    }

    pub(crate) fn memory(&self, cx: &App) -> Option<soular_analysis::MapIndexMemory> {
        self.replay.upgrade()?.read(cx).index_memory()
    }
}
