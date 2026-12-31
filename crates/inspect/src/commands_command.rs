use schemars::JsonSchema;
use serde::Serialize;
use soular_demo::Demo;
use soular_demo::frames::{CommandKindStatistics, CommandStatistics};

use crate::cli::DemoArguments;
use crate::error::InspectError;
use crate::output::{TextTable, cell_or_dash};
use crate::subcommand::{SubcommandKind, SubcommandOutput, SubcommandReport};

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct CommandsOutput {
    frame_count: u64,
    signon_frame_count: u64,
    first_tick: Option<u32>,
    last_tick: Option<u32>,
    distinct_tick_count: u64,
    end: &'static str,
    command_kinds: Vec<KindOutput>,
    full_packets: FullPacketsOutput,
}

impl SubcommandOutput for CommandsOutput {
    const KIND: SubcommandKind = SubcommandKind::Commands;

    fn render_human(&self) -> String {
        let end = self.end;
        let mut lines = vec![
            format!(
                "{} frames: {} signon, game ticks {}..{} ({} distinct), end: {end}",
                self.frame_count,
                self.signon_frame_count,
                cell_or_dash(self.first_tick),
                cell_or_dash(self.last_tick),
                self.distinct_tick_count
            ),
            format!(
                "full packets: {} (intervals in ticks: {:?})",
                self.full_packets.full_packet_count, self.full_packets.distinct_tick_intervals
            ),
            String::new(),
        ];
        let mut table = TextTable::new(vec!["KIND", "ID", "FRAMES", "COMPRESSED", "ENCODED BYTES"]);
        for kind in &self.command_kinds {
            table.push_row(vec![
                kind.kind.to_owned(),
                kind.command_id.to_string(),
                kind.frame_count.to_string(),
                kind.compressed_frame_count.to_string(),
                kind.total_encoded_size_bytes.to_string(),
            ]);
        }
        lines.push(table.render());
        lines.join("\n")
    }
}

impl From<&CommandStatistics> for CommandsOutput {
    fn from(statistics: &CommandStatistics) -> Self {
        Self {
            frame_count: statistics.frame_count as u64,
            signon_frame_count: statistics.signon_frame_count as u64,
            first_tick: statistics.first_tick.map(|tick| tick.0),
            last_tick: statistics.last_tick.map(|tick| tick.0),
            distinct_tick_count: statistics.distinct_tick_count as u64,
            end: statistics.end.as_str(),
            command_kinds: statistics.kinds.iter().map(KindOutput::from).collect(),
            full_packets: FullPacketsOutput {
                full_packet_count: statistics.full_packets.positions().len(),
                distinct_tick_intervals: statistics.full_packets.distinct_tick_intervals(),
                positions: statistics
                    .full_packets
                    .positions()
                    .iter()
                    .map(|position| FullPacketPositionOutput {
                        tick: position.tick.0,
                        offset_bytes: position.offset_bytes,
                    })
                    .collect(),
            },
        }
    }
}

#[derive(Debug, Serialize, JsonSchema)]
struct KindOutput {
    kind: &'static str,
    command_id: u32,
    frame_count: u64,
    compressed_frame_count: u64,
    total_encoded_size_bytes: u64,
}

impl From<&CommandKindStatistics> for KindOutput {
    fn from(statistics: &CommandKindStatistics) -> Self {
        Self {
            kind: statistics.kind.as_str(),
            command_id: statistics.kind.id(),
            frame_count: statistics.frame_count as u64,
            compressed_frame_count: statistics.compressed_frame_count as u64,
            total_encoded_size_bytes: statistics.total_encoded_size_bytes,
        }
    }
}

#[derive(Debug, Serialize, JsonSchema)]
struct FullPacketsOutput {
    full_packet_count: usize,
    distinct_tick_intervals: Vec<u32>,
    positions: Vec<FullPacketPositionOutput>,
}

#[derive(Debug, Serialize, JsonSchema)]
struct FullPacketPositionOutput {
    tick: u32,
    offset_bytes: u64,
}

pub(crate) fn run(
    arguments: &DemoArguments,
) -> Result<SubcommandReport<CommandsOutput>, InspectError> {
    let demo = Demo::open(&arguments.path)?;
    let game_version = demo.info().game_version;
    let statistics = CommandStatistics::collect(&mut demo.into_frame_reader())?;
    Ok(SubcommandReport::success(
        Some(game_version),
        CommandsOutput::from(&statistics),
    ))
}
