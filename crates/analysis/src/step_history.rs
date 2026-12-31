use crate::GameTick;

#[derive(Debug, Clone)]
pub(crate) struct StepHistory<Value> {
    changes: Vec<(GameTick, Value)>,
}

impl<Value> StepHistory<Value> {
    pub(crate) fn changes(&self) -> &[(GameTick, Value)] {
        &self.changes
    }

    pub(crate) fn values_mut(&mut self) -> impl Iterator<Item = &mut Value> {
        self.changes.iter_mut().map(|(_, value)| value)
    }

    pub(crate) fn at(&self, tick: GameTick) -> Option<&Value> {
        let end = self.changes.partition_point(|(change, _)| *change <= tick);
        self.changes
            .get(end.checked_sub(1)?)
            .map(|(_, value)| value)
    }

    pub(crate) fn latest(&self) -> Option<&Value> {
        self.changes.last().map(|(_, value)| value)
    }
}

impl<Value: PartialEq> StepHistory<Value> {
    pub(crate) fn record(&mut self, tick: GameTick, value: Value) {
        if self.changes.last().is_some_and(|(last, _)| *last == tick) {
            self.changes.pop();
        }
        if self.latest() != Some(&value) {
            self.changes.push((tick, value));
        }
    }
}

impl<Value> Default for StepHistory<Value> {
    fn default() -> Self {
        Self {
            changes: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_write_that_restores_the_value_before_on_one_tick_leaves_no_change() {
        let mut history = StepHistory::default();
        history.record(GameTick(1), 'A');
        history.record(GameTick(2), 'B');
        history.record(GameTick(2), 'A');
        assert_eq!(history.changes(), [(GameTick(1), 'A')]);
        history.record(GameTick(3), 'B');
        history.record(GameTick(3), 'C');
        assert_eq!(history.changes(), [(GameTick(1), 'A'), (GameTick(3), 'C')]);
        assert_eq!(history.at(GameTick(0)), None);
        assert_eq!(history.at(GameTick(2)), Some(&'A'));
        assert_eq!(history.at(GameTick(4)), Some(&'C'));
    }
}
