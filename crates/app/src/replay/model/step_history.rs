use soular_analysis::GameTick;

#[derive(Clone)]
pub(in crate::replay) struct StepHistory<T> {
    pub(in crate::replay) samples: Vec<Sample<T>>,
}

impl<T: Copy + PartialEq> StepHistory<T> {
    pub(in crate::replay) const fn new() -> Self {
        Self {
            samples: Vec::new(),
        }
    }

    pub(in crate::replay) fn value_at(&self, tick: GameTick) -> Option<T> {
        value_at(&self.samples, tick)
    }

    pub(in crate::replay) fn record(&mut self, tick: GameTick, value: Option<T>) {
        if self
            .samples
            .last()
            .is_some_and(|sample| sample.tick == tick)
        {
            self.samples.pop();
        }
        if self
            .samples
            .last()
            .is_some_and(|sample| sample.value == value)
        {
            return;
        }
        self.samples.push(Sample { tick, value });
    }
}

impl StepHistory<u64> {
    pub(in crate::replay) fn increment(&mut self, tick: GameTick, amount: u32) {
        let last = self
            .samples
            .last()
            .and_then(|sample| sample.value)
            .unwrap_or_default();
        self.record(tick, Some(last + u64::from(amount)));
    }

    pub(in crate::replay) fn difference(
        left: Option<&Self>,
        right: Option<&Self>,
    ) -> StepHistory<i64> {
        Self::combine(
            left.map(|s| s.samples.as_slice()),
            right.map(|s| s.samples.as_slice()),
            u64::checked_signed_diff,
        )
    }
}

impl<V: Copy + Default> StepHistory<V> {
    pub(in crate::replay) fn combine<T: Copy + PartialEq>(
        left: Option<&[Sample<V>]>,
        right: Option<&[Sample<V>]>,
        operation: impl Fn(V, V) -> Option<T>,
    ) -> StepHistory<T> {
        let mut result = StepHistory::new();
        let (mut a, mut b) = (
            left.is_none().then(V::default),
            right.is_none().then(V::default),
        );
        let mut left = left.unwrap_or_default().iter().peekable();
        let mut right = right.unwrap_or_default().iter().peekable();
        while let Some(tick) = [left.peek(), right.peek()]
            .into_iter()
            .flatten()
            .map(|s| s.tick)
            .min()
        {
            if let Some(sample) = left.next_if(|s| s.tick == tick) {
                a = sample.value;
            }
            if let Some(sample) = right.next_if(|s| s.tick == tick) {
                b = sample.value;
            }
            result.record(tick, a.zip(b).and_then(|(a, b)| operation(a, b)));
        }
        result
    }
}

impl<T: Copy + PartialEq + std::iter::Sum> StepHistory<T> {
    pub(in crate::replay) fn sum<'a>(series: impl Iterator<Item = &'a Self>) -> Self
    where
        T: 'a,
    {
        let mut inputs = series
            .map(|series| (series.samples.iter().peekable(), None))
            .collect::<Vec<_>>();
        let mut result = Self::new();
        while let Some(tick) = inputs
            .iter_mut()
            .filter_map(|(samples, _)| samples.peek().map(|sample| sample.tick))
            .min()
        {
            for (samples, value) in &mut inputs {
                if let Some(sample) = samples.next_if(|sample| sample.tick == tick) {
                    *value = sample.value;
                }
            }
            result.record(tick, inputs.iter().map(|(_, value)| *value).sum());
        }
        result
    }
}

impl<T: Copy + PartialEq> Default for StepHistory<T> {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Clone, Copy)]
pub(in crate::replay) struct Sample<T> {
    pub(in crate::replay) tick: GameTick,
    pub(in crate::replay) value: Option<T>,
}

pub(in crate::replay) fn value_at<T: Copy>(samples: &[Sample<T>], tick: GameTick) -> Option<T> {
    let end = samples.partition_point(|sample| sample.tick <= tick);
    samples[..end].last()?.value
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn differences_wait_for_both_teams_and_apply_same_tick_changes_together() {
        let mut a = StepHistory::new();
        let mut b = StepHistory::new();
        for (tick, value) in [
            (1, Some(3)),
            (3, Some(7)),
            (4, None),
            (7, Some(9)),
            (8, Some(13)),
            (8, Some(9)),
        ] {
            a.record(GameTick(tick), value);
        }
        for (tick, value) in [(2, Some(5)), (3, Some(7)), (5, Some(11)), (9, Some(1))] {
            b.record(GameTick(tick), value);
        }
        let diff = StepHistory::difference(Some(&a), Some(&b));
        let sum = StepHistory::sum([&a, &b].into_iter());
        for (tick, difference, total) in [
            (1, None, None),
            (2, Some(-2), Some(8)),
            (3, Some(0), Some(14)),
            (4, None, None),
            (6, None, None),
            (7, Some(-2), Some(20)),
            (8, Some(-2), Some(20)),
            (9, Some(8), Some(10)),
        ] {
            assert_eq!(diff.value_at(GameTick(tick)), difference);
            assert_eq!(sum.value_at(GameTick(tick)), total);
        }
        assert!(
            diff.samples
                .windows(2)
                .all(|pair| pair[0].tick < pair[1].tick && pair[0].value != pair[1].value)
        );
    }

    #[test]
    fn a_one_sided_difference_keeps_gaps_and_uses_the_reference_sign() {
        let mut selected = StepHistory::new();
        selected.record(GameTick(3), Some(5));
        selected.record(GameTick(4), None);
        selected.record(GameTick(7), Some(0));
        let positive = StepHistory::difference(Some(&selected), None);
        let negative = StepHistory::difference(None, Some(&selected));
        for (tick, expected) in [(2, None), (3, Some(5)), (4, None), (7, Some(0))] {
            assert_eq!(positive.value_at(GameTick(tick)), expected);
            assert_eq!(negative.value_at(GameTick(tick)), expected.map(|v| -v));
        }
    }

    #[test]
    fn latest_published_value_does_not_anticipate_an_update_or_fill_a_gap() {
        let mut series = StepHistory::new();
        for (tick, value) in [
            (5, Some(19)),
            (10, Some(27)),
            (10, Some(28)),
            (20, None),
            (30, Some(0)),
        ] {
            series.record(GameTick(tick), value);
        }
        for (tick, value) in [
            (4, None),
            (9, Some(19)),
            (10, Some(28)),
            (22, None),
            (30, Some(0)),
        ] {
            assert_eq!(series.value_at(GameTick(tick)), value);
        }
    }
}
