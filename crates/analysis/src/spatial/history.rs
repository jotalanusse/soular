use std::collections::BTreeMap;

use crate::{EntityIndex, GameTick};

const CHECKPOINT_CHANGE_COUNT: usize = 512;

#[derive(Debug)]
pub(crate) struct History<Value> {
    changes: Vec<Change<Value>>,
    checkpoints: Vec<Checkpoint<Value>>,
}

impl<Value: Clone> History<Value> {
    pub(crate) fn changes_after(
        &self,
        tick: GameTick,
    ) -> impl Iterator<Item = (GameTick, EntityIndex, Option<&Value>)> {
        let first = self.changes.partition_point(|change| change.tick <= tick);
        self.changes[first..]
            .iter()
            .map(|change| (change.tick, change.index, change.value.as_ref()))
    }

    pub(crate) fn frame_at(&self, tick: GameTick) -> Vec<Value> {
        let checkpoint_index = self
            .checkpoints
            .partition_point(|checkpoint| checkpoint.tick <= tick);
        let mut state = BTreeMap::new();
        let mut start = 0;
        if let Some(checkpoint) = checkpoint_index
            .checked_sub(1)
            .and_then(|index| self.checkpoints.get(index))
        {
            state.extend(checkpoint.state.iter().cloned());
            start = checkpoint.change_count;
        }
        for change in self.changes[start..]
            .iter()
            .take_while(|change| change.tick <= tick)
        {
            apply(&mut state, change.index, change.value.clone());
        }
        state.into_values().collect()
    }

    pub(crate) fn size_bytes(&self) -> usize {
        self.changes.capacity() * size_of::<Change<Value>>()
            + self.checkpoints.capacity() * size_of::<Checkpoint<Value>>()
            + self
                .checkpoints
                .iter()
                .map(|entry| entry.state.len() * size_of::<(EntityIndex, Value)>())
                .sum::<usize>()
    }

    pub(crate) fn additional_size_bytes(&self, mut size: impl FnMut(&Value) -> usize) -> usize {
        self.changes
            .iter()
            .filter_map(|change| change.value.as_ref())
            .map(&mut size)
            .sum::<usize>()
            + self
                .checkpoints
                .iter()
                .flat_map(|entry| &entry.state)
                .map(|(_, value)| size(value))
                .sum::<usize>()
    }
}

pub(crate) struct Recorder<Value> {
    state: Vec<Option<Value>>,
    pending: Vec<(EntityIndex, Option<Value>)>,
    history: History<Value>,
}

impl<Value: Clone + PartialEq> Recorder<Value> {
    pub(crate) fn new() -> Self {
        Self {
            state: Vec::new(),
            pending: Vec::new(),
            history: History {
                changes: Vec::new(),
                checkpoints: Vec::new(),
            },
        }
    }

    pub(crate) fn current(&self, index: EntityIndex) -> Option<&Value> {
        self.state.get(index.as_usize())?.as_ref()
    }

    pub(crate) fn record(&mut self, index: EntityIndex, value: Option<Value>) {
        self.pending.push((index, value));
    }

    pub(crate) fn record_if_changed(&mut self, index: EntityIndex, value: Option<Value>) {
        if self.current(index) != value.as_ref()
            || self.pending.iter().any(|(pending, _)| *pending == index)
        {
            self.record(index, value);
        }
    }

    pub(crate) fn flush(&mut self, tick: GameTick) {
        self.pending.sort_by_key(|(index, _)| *index);
        let mut pending = self.pending.drain(..).peekable();
        while let Some((index, value)) = pending.next() {
            if pending.peek().is_some_and(|(next, _)| *next == index) {
                continue;
            }
            let position = index.as_usize();
            if position >= self.state.len() {
                self.state.resize_with(position + 1, || None);
            }
            if self.state[position] != value {
                self.state[position].clone_from(&value);
                self.history.changes.push(Change { tick, index, value });
            }
        }
        let change_count = self.history.changes.len();
        let previous = self
            .history
            .checkpoints
            .last()
            .map_or(0, |checkpoint| checkpoint.change_count);
        if change_count - previous >= CHECKPOINT_CHANGE_COUNT {
            self.history.checkpoints.push(Checkpoint {
                tick,
                change_count,
                state: self
                    .state
                    .iter()
                    .enumerate()
                    .filter_map(|(position, value)| {
                        Some((EntityIndex::from_position(position)?, value.clone()?))
                    })
                    .collect(),
            });
        }
    }

    pub(crate) fn finish(mut self) -> History<Value> {
        self.history.changes.shrink_to_fit();
        self.history
    }
}

#[derive(Debug)]
struct Change<Value> {
    tick: GameTick,
    index: EntityIndex,
    value: Option<Value>,
}

#[derive(Debug)]
struct Checkpoint<Value> {
    tick: GameTick,
    change_count: usize,
    state: Box<[(EntityIndex, Value)]>,
}

fn apply<Value>(
    state: &mut BTreeMap<EntityIndex, Value>,
    index: EntityIndex,
    value: Option<Value>,
) {
    if let Some(value) = value {
        state.insert(index, value);
    } else {
        state.remove(&index);
    }
}

#[cfg(test)]
mod tests {
    use soular_test_support::TestResult;

    use super::*;

    #[test]
    fn sparse_updates_can_be_retracted_within_the_same_tick() -> TestResult {
        let index = EntityIndex::new(1).ok_or("invalid test index")?;
        let mut recorder = Recorder::new();
        recorder.record_if_changed(index, None);
        recorder.record_if_changed(index, Some(42));
        recorder.record_if_changed(index, None);
        recorder.flush(GameTick(1));
        recorder.record_if_changed(index, Some(23));
        recorder.flush(GameTick(2));
        recorder.record_if_changed(index, None);
        recorder.record_if_changed(index, Some(23));
        recorder.flush(GameTick(3));
        recorder.record_if_changed(index, None);
        recorder.flush(GameTick(4));
        let history = recorder.finish();
        assert_eq!(history.changes.len(), 2);
        assert_eq!(history.frame_at(GameTick(1)), Vec::<i32>::new());
        assert_eq!(history.frame_at(GameTick(3)), [23]);
        assert_eq!(history.frame_at(GameTick(4)), Vec::<i32>::new());
        Ok(())
    }

    #[test]
    fn a_tick_records_only_the_completed_state_and_seeks_across_removals() -> TestResult {
        let index = EntityIndex::from_signed(1).ok_or("invalid test index")?;
        let mut recorder = Recorder::new();
        recorder.record(index, Some(40));
        recorder.flush(GameTick(1));
        recorder.record(index, Some(80));
        recorder.record(index, Some(40));
        recorder.flush(GameTick(2));
        recorder.record(index, None);
        recorder.flush(GameTick(3));
        recorder.record(index, Some(11));
        recorder.flush(GameTick(4));
        let history = recorder.finish();
        assert_eq!(history.changes.len(), 3);
        assert_eq!(history.frame_at(GameTick(4)), [11]);
        assert_eq!(history.frame_at(GameTick(3)), [] as [i32; 0]);
        assert_eq!(history.frame_at(GameTick(2)), [40]);
        assert_eq!(history.frame_at(GameTick(1)), [40]);
        assert_eq!(history.frame_at(GameTick(0)), [] as [i32; 0]);
        Ok(())
    }
}
