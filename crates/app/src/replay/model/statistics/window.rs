use soular_analysis::{GameTick, MatchPause};

use super::super::MatchTime;
use super::super::step_history::StepHistory;

#[derive(Clone, Copy)]
pub(super) enum Average {
    Complete { scale: u32 },
    Available,
}

pub(in crate::replay::model) struct WindowClock {
    time: MatchTime,
    pauses: Vec<Pause>,
}

impl WindowClock {
    pub(in crate::replay::model) fn new(
        time: MatchTime,
        pauses: impl Iterator<Item = MatchPause>,
    ) -> Self {
        let mut elapsed_pause_ticks = 0;
        let pauses = pauses
            .take_while(|pause| pause.start <= time.victory)
            .map(|pause| {
                let start = pause.start.0;
                let resume = pause.resume.unwrap_or(time.victory).0;
                let active = start - elapsed_pause_ticks;
                elapsed_pause_ticks += resume - start;
                Pause {
                    start,
                    resume,
                    active,
                }
            })
            .collect();
        Self { time, pauses }
    }

    pub(super) fn window(&self, seconds: u16) -> RollingWindow<'_> {
        RollingWindow {
            time: self.time,
            ticks: self.time.ticks_for_seconds(u32::from(seconds)).max(1),
            pauses: &self.pauses,
        }
    }
}

pub(super) struct RollingWindow<'a> {
    time: MatchTime,
    ticks: u32,
    pauses: &'a [Pause],
}

impl RollingWindow<'_> {
    fn active(&self, tick: GameTick) -> u32 {
        let end = self.pauses.partition_point(|pause| pause.start <= tick.0);
        self.pauses[..end].last().map_or(tick.0, |pause| {
            pause.active + tick.0.saturating_sub(pause.resume)
        })
    }

    fn cutoff(&self, tick: GameTick) -> Option<GameTick> {
        let active = self.active(tick).checked_sub(self.ticks)?;
        if active < self.active(self.time.start) {
            return None;
        }
        let end = self.pauses.partition_point(|pause| pause.active <= active);
        Some(GameTick(
            self.pauses[..end]
                .last()
                .map_or(active, |pause| pause.resume + (active - pause.active)),
        ))
    }

    fn expiry(&self, tick: GameTick) -> Option<GameTick> {
        let active = self.active(tick).checked_add(self.ticks)?;
        let end = self.pauses.partition_point(|pause| pause.active < active);
        let tick = self.pauses[..end].last().map_or(Some(active), |pause| {
            pause.resume.checked_add(active - pause.active)
        })?;
        (tick <= self.time.victory.0).then_some(GameTick(tick))
    }

    pub(super) fn change_at<T: Copy + PartialEq>(
        &self,
        history: &StepHistory<T>,
        tick: GameTick,
        opening: Option<T>,
        operation: impl Fn(T, T) -> Option<i64>,
    ) -> Option<i64> {
        let before = match self.cutoff(tick) {
            Some(start) => history.value_at(start),
            None => opening,
        };
        operation(before?, history.value_at(tick)?)
    }

    pub(super) fn changes<T: Copy>(
        &self,
        history: &StepHistory<T>,
        opening: Option<T>,
        operation: impl Fn(T, T) -> Option<i64>,
    ) -> StepHistory<i64> {
        let mut entering = history
            .samples
            .iter()
            .take_while(|s| s.tick <= self.time.victory)
            .peekable();
        let mut leaving = history
            .samples
            .iter()
            .map_while(|sample| Some((self.expiry(sample.tick)?, sample.value)))
            .peekable();
        let mut output = StepHistory::new();
        let (mut before, mut now) = (opening, None);
        while let Some(tick) = [entering.peek().map(|s| s.tick), leaving.peek().map(|s| s.0)]
            .into_iter()
            .flatten()
            .min()
        {
            if let Some(sample) = entering.next_if(|s| s.tick == tick) {
                now = sample.value;
            }
            while let Some((_, value)) = leaving.next_if(|s| s.0 == tick) {
                before = value;
            }
            output.record(tick, before.zip(now).and_then(|(a, b)| operation(a, b)));
        }
        output
    }

    pub(super) fn average_at(
        &self,
        history: &StepHistory<u64>,
        tick: GameTick,
        average: Average,
    ) -> Option<i64> {
        let start = self.cutoff(tick).unwrap_or(self.time.start);
        let ticks = self.active(tick) - self.active(start);
        if ticks == 0 {
            return Integral::default().mean(ticks, history.value_at(tick), average);
        }
        let mut integral = Integral::default();
        let mut cursor = start;
        let first = history.samples.partition_point(|s| s.tick <= start);
        let mut value = history.samples[..first]
            .last()
            .and_then(|sample| sample.value);
        for sample in history.samples[first..]
            .iter()
            .take_while(|s| s.tick <= tick)
        {
            integral.add(value, self.active(sample.tick) - self.active(cursor));
            value = sample.value;
            cursor = sample.tick;
        }
        integral.add(value, self.active(tick) - self.active(cursor));
        integral.mean(ticks, value, average)
    }

    pub(super) fn averages(
        &self,
        history: &StepHistory<u64>,
        average: Average,
    ) -> StepHistory<i64> {
        let mut output = StepHistory::new();
        let mut entering = history.samples.iter().peekable();
        let mut leaving = history
            .samples
            .iter()
            .map_while(|s| Some((self.expiry(s.tick)?, s.value)))
            .peekable();
        let mut total = Integral::default();
        let (mut now, mut before) = (None, None);
        let start = self.active(self.time.start);
        let mut elapsed = 0;
        for index in self.time.start.0..=self.time.victory.0 {
            let tick = GameTick(index);
            let active = self.active(tick) - start;
            if active > elapsed {
                total.add(now, 1);
                if active > self.ticks {
                    total.remove(before);
                }
                elapsed = active;
            }
            if let Some(sample) = entering.next_if(|s| s.tick == tick) {
                now = sample.value;
            }
            while let Some((_, value)) = leaving.next_if(|s| s.0 == tick) {
                before = value;
            }
            let mean = total.mean(elapsed.min(self.ticks), now, average);
            output.record(tick, mean);
        }
        output
    }
}

struct Pause {
    start: u32,
    resume: u32,
    active: u32,
}

#[derive(Default)]
struct Integral {
    amount: i128,
    missing: u32,
}

impl Integral {
    fn add(&mut self, value: Option<u64>, ticks: u32) {
        if let Some(value) = value {
            self.amount += i128::from(value) * i128::from(ticks);
        } else {
            self.missing += ticks;
        }
    }

    fn remove(&mut self, value: Option<u64>) {
        if let Some(value) = value {
            self.amount -= i128::from(value);
        } else {
            self.missing -= 1;
        }
    }

    fn mean(&self, ticks: u32, now: Option<u64>, average: Average) -> Option<i64> {
        let scale = match average {
            Average::Complete { scale } if self.missing == 0 => scale,
            Average::Available if now.is_some() => 1,
            Average::Available | Average::Complete { .. } => return None,
        };
        let known = ticks.checked_sub(self.missing)?;
        if known == 0 {
            return scaled(now?, scale);
        }
        let ticks = i128::from(known);
        i64::try_from((self.amount * i128::from(scale) + ticks / 2) / ticks).ok()
    }
}

fn scaled(value: u64, scale: u32) -> Option<i64> {
    i64::try_from(value.checked_mul(u64::from(scale))?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paused_clock() -> WindowClock {
        WindowClock::new(
            MatchTime::test_span(GameTick(1200)),
            [MatchPause {
                start: GameTick(400),
                resume: Some(GameTick(500)),
            }]
            .into_iter(),
        )
    }

    #[test]
    fn a_short_match_uses_only_the_time_played_and_keeps_the_opening_events() {
        let clock = paused_clock();
        let window = clock.window(300);
        let mut counts = StepHistory::new();
        counts.record(GameTick(0), Some(2_u64));
        counts.record(GameTick(120), Some(5));
        let delta = |start, end: u64| end.checked_signed_diff(start);
        let totals = window.changes(&counts, Some(0), delta);
        let wealth = window.changes(&counts, Some(2), delta);
        let averages = window.averages(&counts, Average::Complete { scale: 1_000 });
        for (index, count, mean) in [
            (0, 2, 2_000),
            (120, 5, 2_000),
            (240, 5, 3_500),
            (400, 5, 4_100),
            (500, 5, 4_100),
            (820, 5, 4_500),
        ] {
            let tick = GameTick(index);
            assert_eq!(totals.value_at(tick), Some(count));
            assert_eq!(wealth.value_at(tick), Some(count - 2));
            assert_eq!(
                window.change_at(&counts, tick, Some(2), delta),
                Some(count - 2)
            );
            assert_eq!(averages.value_at(tick), Some(mean));
            assert_eq!(
                window.average_at(&counts, tick, Average::Complete { scale: 1_000 }),
                Some(mean)
            );
        }
    }

    #[test]
    fn a_pause_delays_the_first_expiration_even_when_a_new_event_arrives_at_that_tick() {
        let clock = paused_clock();
        let window = clock.window(10);
        let mut counts = StepHistory::new();
        counts.record(GameTick(0), Some(1_u64));
        counts.record(GameTick(740), Some(3));
        let delta = |start, end: u64| end.checked_signed_diff(start);
        let totals = window.changes(&counts, Some(0), delta);
        for (index, expected) in [(0, 1), (640, 1), (739, 1), (740, 2), (741, 2)] {
            let tick = GameTick(index);
            assert_eq!(totals.value_at(tick), Some(expected));
            assert_eq!(
                window.change_at(&counts, tick, Some(0), delta),
                Some(expected)
            );
        }
    }

    #[test]
    fn changes_enter_at_their_tick_and_expire_in_active_time_even_without_new_input() {
        let clock = paused_clock();
        let window = clock.window(5);
        let mut history = StepHistory::new();
        for (tick, amount) in [(0, 0_u64), (80, 1), (110, 3), (400, 7), (430, 8), (900, 6)] {
            history.record(GameTick(tick), Some(amount));
        }
        let totals = window.changes(&history, Some(0), |start, end| {
            end.checked_signed_diff(start)
        });
        for (tick, expected) in [
            (0, Some(0)),
            (79, Some(0)),
            (80, Some(1)),
            (319, Some(3)),
            (320, Some(3)),
            (399, Some(3)),
            (400, Some(6)),
            (430, Some(7)),
            (500, Some(7)),
            (529, Some(7)),
            (530, Some(5)),
            (819, Some(5)),
            (820, Some(0)),
            (900, Some(-2)),
        ] {
            assert_eq!(totals.value_at(GameTick(tick)), expected, "tick {tick}");
        }
        assert_eq!(window.cutoff(GameTick(820)), Some(GameTick(500)));
    }

    #[test]
    fn available_time_excludes_gaps_and_pauses_and_requires_a_current_group() {
        let clock = paused_clock();
        let window = clock.window(5);
        let mut scores = StepHistory::new();
        scores.record(GameTick(200), Some(20));
        scores.record(GameTick(300), None);
        scores.record(GameTick(500), Some(80));
        let means = window.averages(&scores, Average::Available);
        for (index, expected) in [
            (199, None),
            (200, Some(20)),
            (300, None),
            (499, None),
            (500, Some(20)),
            (600, Some(50)),
            (720, Some(80)),
        ] {
            assert_eq!(means.value_at(GameTick(index)), expected);
        }
        for index in 0..=1200 {
            let tick = GameTick(index);
            assert_eq!(
                means.value_at(tick),
                window.average_at(&scores, tick, Average::Available),
                "tick {index}"
            );
        }
    }

    #[test]
    fn averages_weight_active_ticks_and_recover_when_a_gap_expires() {
        let clock = paused_clock();
        let window = clock.window(5);
        let mut history = StepHistory::new();
        for (tick, value) in [
            (0, Some(100)),
            (240, Some(20)),
            (400, Some(40)),
            (430, Some(80)),
            (600, None),
            (610, Some(0)),
        ] {
            history.record(GameTick(tick), value);
        }
        let averages = window.averages(&history, Average::Complete { scale: 1_000 });
        for (tick, expected) in [
            (0, Some(100_000)),
            (240, Some(100_000)),
            (319, Some(80_188)),
            (320, Some(80_000)),
            (400, Some(60_000)),
            (499, Some(60_000)),
            (500, Some(60_000)),
            (501, Some(59_938)),
            (600, Some(53_750)),
            (601, None),
            (929, None),
            (930, Some(0)),
        ] {
            let tick = GameTick(tick);
            assert_eq!(averages.value_at(tick), expected, "tick {tick}");
            let direct = window.average_at(&history, tick, Average::Complete { scale: 1_000 });
            assert_eq!(direct, expected, "at {tick}");
        }
    }
}
