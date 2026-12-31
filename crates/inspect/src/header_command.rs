use schemars::JsonSchema;
use serde::Serialize;
use soular_demo::{Demo, DemoInfo};

use crate::cli::DemoArguments;
use crate::error::InspectError;
use crate::output::{TextTable, cell_or_dash};
use crate::subcommand::{SubcommandKind, SubcommandOutput, SubcommandReport};

#[derive(Debug, Serialize, JsonSchema)]
pub(crate) struct HeaderOutput {
    game_version: u32,
    proto_set: &'static str,
    proto_set_sha256: String,
    game_directory: Option<String>,
    game_name: Option<String>,
    server_name: Option<String>,
    client_name: Option<String>,
    map_name: Option<String>,
    engine_build_number: Option<i32>,
    patch_version: Option<i32>,
    server_start_tick: Option<u32>,
    demo_version_name: Option<String>,
    demo_version_guid: Option<String>,
    full_packets_version: Option<i32>,
    file_info_offset_bytes: Option<u64>,
    spawn_groups_offset_bytes: Option<u64>,
    playback_duration_seconds: Option<f32>,
    playback_tick_count: Option<usize>,
    playback_frame_count: Option<usize>,
    estimated_ticks_per_second: Option<f64>,
    tick_interval_seconds: Option<f32>,
    ticks_per_second: Option<f64>,
    server_info_game_version: Option<u32>,
}

impl SubcommandOutput for HeaderOutput {
    const KIND: SubcommandKind = SubcommandKind::Header;

    fn render_human(&self) -> String {
        let mut table = TextTable::new(vec!["FIELD", "VALUE"]);
        let rows: [(&str, String); 23] = [
            ("game version", self.game_version.to_string()),
            ("proto set", self.proto_set.to_owned()),
            ("proto set sha256", self.proto_set_sha256.clone()),
            ("game directory", cell_or_dash(self.game_directory.as_ref())),
            ("game name", cell_or_dash(self.game_name.as_ref())),
            ("server name", cell_or_dash(self.server_name.as_ref())),
            ("client name", cell_or_dash(self.client_name.as_ref())),
            ("map name", cell_or_dash(self.map_name.as_ref())),
            (
                "engine build number",
                cell_or_dash(self.engine_build_number),
            ),
            ("patch version", cell_or_dash(self.patch_version)),
            ("server start tick", cell_or_dash(self.server_start_tick)),
            (
                "demo version name",
                cell_or_dash(self.demo_version_name.as_ref()),
            ),
            (
                "demo version guid",
                cell_or_dash(self.demo_version_guid.as_ref()),
            ),
            (
                "full packets version",
                cell_or_dash(self.full_packets_version),
            ),
            (
                "file info offset bytes",
                cell_or_dash(self.file_info_offset_bytes),
            ),
            (
                "spawn groups offset bytes",
                cell_or_dash(self.spawn_groups_offset_bytes),
            ),
            (
                "playback duration seconds",
                cell_or_dash(self.playback_duration_seconds),
            ),
            (
                "playback tick count",
                cell_or_dash(self.playback_tick_count),
            ),
            (
                "playback frame count",
                cell_or_dash(self.playback_frame_count),
            ),
            (
                "estimated ticks per second",
                cell_or_dash(self.estimated_ticks_per_second),
            ),
            (
                "tick interval seconds",
                cell_or_dash(self.tick_interval_seconds),
            ),
            ("ticks per second", cell_or_dash(self.ticks_per_second)),
            (
                "server info game version",
                cell_or_dash(self.server_info_game_version),
            ),
        ];
        for (field, value) in rows {
            table.push_row(vec![field.to_owned(), value]);
        }
        table.render()
    }
}

impl From<&DemoInfo> for HeaderOutput {
    fn from(info: &DemoInfo) -> Self {
        let ticks_per_second = info.ticks_per_second();
        let tick_interval_seconds = info
            .server_info
            .as_ref()
            .and_then(|server_info| server_info.tick_interval_seconds);
        let server_info_game_version = info
            .server_info
            .as_ref()
            .and_then(|server_info| server_info.game_version)
            .map(|version| version.0);
        Self {
            game_version: info.game_version.0,
            proto_set: info.proto_set.name(),
            proto_set_sha256: info.proto_set.sha256().to_string(),
            game_directory: info.game_directory.clone(),
            game_name: info.game_name.clone(),
            server_name: info.server_name.clone(),
            client_name: info.client_name.clone(),
            map_name: info.map_name.clone(),
            engine_build_number: info.build_number,
            patch_version: info.patch_version,
            server_start_tick: info.server_start_tick.map(|tick| tick.0),
            demo_version_name: info.demo_version_name.clone(),
            demo_version_guid: info.demo_version_guid.clone(),
            full_packets_version: info.full_packets_version,
            file_info_offset_bytes: info.preamble.file_info_offset_bytes,
            spawn_groups_offset_bytes: info.preamble.spawn_groups_offset_bytes,
            playback_duration_seconds: info.playback.and_then(|playback| playback.duration_seconds),
            playback_tick_count: info.playback.and_then(|playback| playback.tick_count),
            playback_frame_count: info.playback.and_then(|playback| playback.frame_count),
            estimated_ticks_per_second: info
                .playback
                .and_then(|playback| playback.estimated_ticks_per_second()),
            ticks_per_second,
            tick_interval_seconds,
            server_info_game_version,
        }
    }
}

pub(crate) fn run(
    arguments: &DemoArguments,
) -> Result<SubcommandReport<HeaderOutput>, InspectError> {
    let demo = Demo::open(&arguments.path)?;
    Ok(SubcommandReport::success(
        Some(demo.info().game_version),
        HeaderOutput::from(demo.info()),
    ))
}
