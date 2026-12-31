use soular_ids::{GameTick, Tick};

use crate::{CommandKind, Frame};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FullPacketPosition {
    pub tick: GameTick,
    pub offset_bytes: u64,
}

/// The positions of a demo's full packets, in file order; Valve writes full packets
/// with ascending ticks.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FullPacketIndex {
    positions: Vec<FullPacketPosition>,
}

impl FullPacketIndex {
    pub fn positions(&self) -> &[FullPacketPosition] {
        &self.positions
    }

    /// The positions are in file order, which is tick order in a demo Valve wrote.
    /// `partition_point` leaves its result unspecified when ticks go back, so the
    /// last check keeps such a demo from resuming after `tick`.
    pub fn last_at_or_before(&self, tick: GameTick) -> Option<FullPacketPosition> {
        let count_at_or_before = self
            .positions
            .partition_point(|position| position.tick <= tick);
        self.positions[..count_at_or_before]
            .last()
            .copied()
            .filter(|position| position.tick <= tick)
    }

    /// Sorted ascending.
    pub fn distinct_tick_intervals(&self) -> Vec<u32> {
        let mut tick_intervals: Vec<u32> = self
            .positions
            .windows(2)
            .map(|pair| pair[1].tick.0.saturating_sub(pair[0].tick.0))
            .collect();
        tick_intervals.sort_unstable();
        tick_intervals.dedup();
        tick_intervals
    }

    pub(crate) fn record(&mut self, frame: &Frame) {
        if let (CommandKind::FullPacket, Tick::Game(tick)) = (frame.kind, frame.tick) {
            self.push(FullPacketPosition {
                tick,
                offset_bytes: frame.offset_bytes,
            });
        }
    }

    pub(crate) fn push(&mut self, position: FullPacketPosition) {
        self.positions.push(position);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn index_of_ticks(ticks: &[u32]) -> FullPacketIndex {
        let mut index = FullPacketIndex::default();
        for (position_number, tick) in (0_u64..).zip(ticks) {
            index.push(FullPacketPosition {
                tick: GameTick(*tick),
                offset_bytes: position_number * 100,
            });
        }
        index
    }

    #[test]
    fn the_full_packet_at_or_before_a_tick_is_found() {
        let index = index_of_ticks(&[1, 3841, 7681]);
        let found = |tick| {
            index
                .last_at_or_before(GameTick(tick))
                .map(|position| position.tick.0)
        };
        assert_eq!(found(0), None);
        assert_eq!(found(1), Some(1));
        assert_eq!(found(5000), Some(3841));
        assert_eq!(found(99999), Some(7681));
    }

    #[test]
    fn an_empty_index_has_no_full_packet_at_any_tick() {
        let index = FullPacketIndex::default();
        assert_eq!(index.last_at_or_before(GameTick(0)), None);
        assert_eq!(index.last_at_or_before(GameTick(u32::MAX)), None);
    }

    #[test]
    fn ticks_that_go_back_never_give_a_full_packet_after_the_tick() {
        let index = index_of_ticks(&[1, 7681, 3841, 9000, 2]);
        for tick in [0, 1, 2, 3000, 5000, 8000, 99999] {
            if let Some(position) = index.last_at_or_before(GameTick(tick)) {
                assert!(position.tick.0 <= tick, "{} after {tick}", position.tick.0);
            }
        }
    }

    #[test]
    fn distinct_tick_intervals_are_sorted_and_deduplicated() {
        assert_eq!(
            index_of_ticks(&[1, 3841, 7681, 9000]).distinct_tick_intervals(),
            vec![1319, 3840]
        );
    }
}
