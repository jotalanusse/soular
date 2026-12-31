use std::collections::{BTreeMap, HashSet};
use std::io::Read;

use soular_ids::{GameTick, Tick};

use crate::{CommandKind, ContainerError, DemoEnd, FrameReader, FullPacketIndex};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommandKindStatistics {
    pub kind: CommandKind,
    pub frame_count: usize,
    pub compressed_frame_count: usize,
    pub total_encoded_size_bytes: u64,
}

/// Collects headers without reading bodies.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandStatistics {
    /// In command-id order.
    pub kinds: Vec<CommandKindStatistics>,
    pub frame_count: usize,
    pub signon_frame_count: usize,
    pub first_tick: Option<GameTick>,
    pub last_tick: Option<GameTick>,
    pub distinct_tick_count: usize,
    pub end: DemoEnd,
    pub full_packets: FullPacketIndex,
}

impl CommandStatistics {
    /// Consumes every remaining frame header, skipping bodies.
    pub fn collect<R: Read>(reader: &mut FrameReader<R>) -> Result<Self, ContainerError> {
        let mut kinds: BTreeMap<CommandKind, CommandKindStatistics> = BTreeMap::new();
        let mut full_packets = FullPacketIndex::default();
        let mut frame_count = 0;
        let mut signon_frame_count = 0;
        let mut first_tick: Option<GameTick> = None;
        let mut last_tick: Option<GameTick> = None;
        let mut game_ticks = HashSet::new();

        let end = loop {
            if let Some(end) = reader.end() {
                break end;
            }
            let Some(frame) = reader.next_frame()? else {
                continue;
            };
            frame_count += 1;
            let kind_statistics = kinds.entry(frame.kind).or_insert(CommandKindStatistics {
                kind: frame.kind,
                frame_count: 0,
                compressed_frame_count: 0,
                total_encoded_size_bytes: 0,
            });
            kind_statistics.frame_count += 1;
            kind_statistics.compressed_frame_count += usize::from(frame.is_compressed);
            kind_statistics.total_encoded_size_bytes += frame.encoded_size_bytes as u64;

            match frame.tick {
                Tick::Signon => signon_frame_count += 1,
                Tick::Game(tick) => {
                    game_ticks.insert(tick);
                    first_tick = Some(first_tick.map_or(tick, |first| first.min(tick)));
                    last_tick = Some(last_tick.map_or(tick, |last| last.max(tick)));
                }
            }
            full_packets.record(&frame);
        };

        Ok(Self {
            kinds: kinds.into_values().collect(),
            frame_count,
            signon_frame_count,
            first_tick,
            last_tick,
            distinct_tick_count: game_ticks.len(),
            end,
            full_packets,
        })
    }

    pub fn get(&self, kind: CommandKind) -> Option<&CommandKindStatistics> {
        self.kinds.iter().find(|statistics| statistics.kind == kind)
    }
}
