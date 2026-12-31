use std::io::{Read, Seek};

use soular_container::{CommandKind, FrameReader, Preamble};
use soular_entities::{QuantizedFloatAlias, ServerSettings};
use soular_ids::{GameTick, GameVersion, Tick};
use soular_protos::{
    CDemoFileHeader, CDemoFileInfo, CsvcMsgServerInfo, ProtoSet, SERVER_INFO_MESSAGE_ID,
};

use crate::DemoError;
use crate::decode::{decode_frame, decode_message};
use crate::messages::PacketMessageReader;
use crate::messages::packet::packet_data_range;

#[derive(Debug, Clone, PartialEq)]
pub struct ServerInfo {
    pub tick_interval_seconds: Option<f32>,
    pub game_directory: Option<String>,
    /// Parsed from the server's game directory; `None` if missing or unparseable.
    pub game_version: Option<GameVersion>,
    pub map_name: Option<String>,
    pub server_name: Option<String>,
    /// `None` when missing or negative.
    pub max_classes: Option<usize>,
    /// `None` when missing or negative.
    pub max_clients: Option<usize>,
    pub is_source_tv: Option<bool>,
}

impl ServerInfo {
    /// `None` when the tick interval is missing or nonpositive.
    pub fn ticks_per_second(&self) -> Option<f64> {
        self.tick_interval_seconds
            .filter(|interval| *interval > 0.0)
            .map(|interval| 1.0 / f64::from(interval))
    }
}

/// Totals from the trailing file-info frame; each is `None` when the frame lacks it, and a
/// count is `None` when it is negative.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Playback {
    pub duration_seconds: Option<f32>,
    pub tick_count: Option<usize>,
    pub frame_count: Option<usize>,
}

impl Playback {
    /// An estimate from playback totals; [`DemoInfo::ticks_per_second`] uses the exact server interval.
    /// `None` without a tick count or a positive duration.
    #[expect(
        clippy::cast_precision_loss,
        reason = "a tick count of a demo is far below 2^52, so the float holds it exactly"
    )]
    pub fn estimated_ticks_per_second(&self) -> Option<f64> {
        let duration_seconds = self.duration_seconds.filter(|duration| *duration > 0.0)?;
        Some(self.tick_count? as f64 / f64::from(duration_seconds))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct DemoInfo {
    pub preamble: Preamble,
    pub game_version: GameVersion,
    pub proto_set: ProtoSet,
    pub game_directory: Option<String>,
    pub game_name: Option<String>,
    pub server_name: Option<String>,
    pub client_name: Option<String>,
    pub map_name: Option<String>,
    /// Engine build number, separate from the game version.
    pub build_number: Option<i32>,
    pub patch_version: Option<i32>,
    /// Absolute server tick when recording started; `None` when missing or out of range.
    pub server_start_tick: Option<GameTick>,
    pub demo_version_name: Option<String>,
    pub demo_version_guid: Option<String>,
    pub full_packets_version: Option<i32>,
    /// `None` when the trailing file-info frame is absent, as in incomplete demos.
    pub playback: Option<Playback>,
    pub server_info: Option<ServerInfo>,
}

impl DemoInfo {
    pub(crate) fn read<R: Read + Seek>(reader: &mut FrameReader<R>) -> Result<Self, DemoError> {
        let preamble = *reader.preamble();
        let header = read_file_header(reader)?;
        let (game_version, proto_set) = header_proto_set(&header)?;
        let server_info = read_signon_server_info(reader, proto_set)?;
        let playback = match preamble.file_info_offset_bytes {
            Some(offset_bytes) => read_file_info(reader, offset_bytes)?,
            None => None,
        };
        Ok(DemoInfo {
            preamble,
            game_version,
            proto_set,
            game_directory: header.game_directory,
            game_name: header.game,
            server_name: header.server_name,
            client_name: header.client_name,
            map_name: header.map_name,
            build_number: header.build_num,
            patch_version: header.patch_version,
            server_start_tick: header.server_start_tick.and_then(GameTick::from_signed),
            demo_version_name: header.demo_version_name,
            demo_version_guid: header.demo_version_guid,
            full_packets_version: header.fullpackets_version,
            playback,
            server_info,
        })
    }

    /// Uses the server's tick interval; `None` when missing or nonpositive.
    pub fn ticks_per_second(&self) -> Option<f64> {
        self.server_info
            .as_ref()
            .and_then(ServerInfo::ticks_per_second)
    }
}

/// `svc_ServerInfo` decoded into what the demo reports and what the entity schema needs.
#[derive(Debug, Clone, PartialEq)]
pub struct DecodedServerInfo {
    pub info: ServerInfo,
    pub settings: ServerSettings,
}

/// Decodes `svc_ServerInfo`.
pub fn decode_server_info(
    proto_set: ProtoSet,
    tick: Tick,
    body: &[u8],
) -> Result<DecodedServerInfo, DemoError> {
    let message: CsvcMsgServerInfo = decode_message(proto_set, SERVER_INFO_MESSAGE_ID, tick, body)?;
    let max_classes = count_from_signed(message.max_classes);
    let session_config = message.game_session_config.unwrap_or_default();
    let settings = ServerSettings {
        class_count: max_classes,
        max_coordinate_units: session_config
            .max_coord
            .unwrap_or_else(|| ServerSettings::default().max_coordinate_units),
        aliases: session_config
            .quantized_float_encoder_aliases
            .into_iter()
            .map(|alias| QuantizedFloatAlias {
                name: alias.name.unwrap_or_default(),
                width_bits: alias.bit_count,
                low: alias.min_value,
                high: alias.max_value,
                encode_flags: alias.encode_flags,
            })
            .collect(),
    };
    let info = ServerInfo {
        tick_interval_seconds: message.tick_interval,
        game_version: message
            .game_dir
            .as_deref()
            .and_then(GameVersion::from_game_directory),
        game_directory: message.game_dir,
        map_name: message.map_name,
        server_name: message.host_name,
        max_classes,
        max_clients: count_from_signed(message.max_clients),
        is_source_tv: message.is_hltv,
    };
    Ok(DecodedServerInfo { info, settings })
}

pub(crate) fn header_proto_set(
    header: &CDemoFileHeader,
) -> Result<(GameVersion, ProtoSet), DemoError> {
    let game_version = header
        .game_directory
        .as_deref()
        .and_then(GameVersion::from_game_directory)
        .ok_or(DemoError::MissingGameVersion)?;
    let proto_set = ProtoSet::from_game_version(game_version)
        .ok_or(DemoError::UnknownGameVersion { game_version })?;
    Ok((game_version, proto_set))
}

pub(crate) fn read_file_header<R: Read>(
    reader: &mut FrameReader<R>,
) -> Result<CDemoFileHeader, DemoError> {
    let frame = reader.next_frame()?.ok_or(DemoError::NoFrames)?;
    if frame.kind != CommandKind::FileHeader {
        return Err(DemoError::MissingFileHeader { kind: frame.kind });
    }
    decode_frame(CommandKind::FileHeader, frame.tick, reader.read_body()?)
}

fn read_signon_server_info<R: Read>(
    reader: &mut FrameReader<R>,
    proto_set: ProtoSet,
) -> Result<Option<ServerInfo>, DemoError> {
    while let Some(frame) = reader.next_frame()? {
        if frame.tick != Tick::Signon {
            return Ok(None);
        }
        if !matches!(frame.kind, CommandKind::Packet | CommandKind::SignonPacket) {
            continue;
        }
        let body = reader.read_body()?;
        let packet_data_range = packet_data_range(body).ok_or(DemoError::InvalidPacketFrame {
            kind: frame.kind,
            tick: frame.tick,
        })?;
        let mut packet_message_reader =
            PacketMessageReader::new(&body[packet_data_range], frame.tick);
        while let Some(message) = packet_message_reader.next_message()? {
            if message.message_id == SERVER_INFO_MESSAGE_ID {
                let decoded = decode_server_info(proto_set, frame.tick, message.body)?;
                return Ok(Some(decoded.info));
            }
        }
    }
    Ok(None)
}

fn read_file_info<R: Read + Seek>(
    reader: &mut FrameReader<R>,
    offset_bytes: u64,
) -> Result<Option<Playback>, DemoError> {
    reader.resume_at(offset_bytes)?;
    let Some(frame) = reader.next_frame()? else {
        return Ok(None);
    };
    if frame.kind != CommandKind::FileInfo {
        return Ok(None);
    }
    let file_info: CDemoFileInfo =
        decode_frame(CommandKind::FileInfo, frame.tick, reader.read_body()?)?;
    Ok(Some(Playback {
        duration_seconds: file_info.playback_time,
        tick_count: count_from_signed(file_info.playback_ticks),
        frame_count: count_from_signed(file_info.playback_frames),
    }))
}

fn count_from_signed(value: Option<i32>) -> Option<usize> {
    value.and_then(|value| usize::try_from(value).ok())
}

#[cfg(test)]
mod tests {
    use prost::Message;
    use soular_test_support::{DemoWriter, TestResult};

    use super::*;

    fn demo_with_first_frame(command_id: Option<u32>) -> std::io::Cursor<Vec<u8>> {
        let mut writer = DemoWriter::new();
        if let Some(command_id) = command_id {
            writer.frame(command_id, 1, &[]);
        }
        std::io::Cursor::new(writer.into_bytes())
    }

    #[test]
    fn a_demo_without_a_file_header_first_is_rejected() -> TestResult {
        let mut reader = FrameReader::new(demo_with_first_frame(Some(7)))?;
        assert!(matches!(
            DemoInfo::read(&mut reader),
            Err(DemoError::MissingFileHeader {
                kind: CommandKind::Packet
            })
        ));
        Ok(())
    }

    #[test]
    fn a_demo_with_only_a_preamble_has_no_frames() -> TestResult {
        let mut reader = FrameReader::new(demo_with_first_frame(None))?;
        assert!(matches!(
            DemoInfo::read(&mut reader),
            Err(DemoError::NoFrames)
        ));
        Ok(())
    }

    #[test]
    fn a_file_header_that_is_not_valid_protobuf_is_a_decode_error() -> TestResult {
        let mut writer = DemoWriter::new();
        writer.frame(1, u32::MAX, &[0xff, 0xff]);
        let mut reader = FrameReader::new(std::io::Cursor::new(writer.into_bytes()))?;
        assert!(matches!(
            DemoInfo::read(&mut reader),
            Err(DemoError::Decode {
                kind: CommandKind::FileHeader,
                ..
            })
        ));
        Ok(())
    }

    fn demo_with_file_header(
        header: &CDemoFileHeader,
    ) -> TestResult<FrameReader<std::io::Cursor<Vec<u8>>>> {
        let mut writer = DemoWriter::new();
        writer.frame(
            CommandKind::FileHeader.id(),
            u32::MAX,
            &header.encode_to_vec(),
        );
        Ok(FrameReader::new(std::io::Cursor::new(writer.into_bytes()))?)
    }

    #[test]
    fn a_signon_packet_that_is_not_valid_protobuf_is_an_invalid_packet_frame() -> TestResult {
        let game_version = ProtoSet::ALL[0].game_versions()[0];
        let header = CDemoFileHeader {
            game_directory: Some(format!("/game/citadel_v{game_version}")),
            ..CDemoFileHeader::default()
        };
        let mut writer = DemoWriter::new();
        writer.frame(
            CommandKind::FileHeader.id(),
            u32::MAX,
            &header.encode_to_vec(),
        );
        writer.frame(CommandKind::SignonPacket.id(), u32::MAX, &[0xff, 0xff]);
        let mut reader = FrameReader::new(std::io::Cursor::new(writer.into_bytes()))?;
        assert!(matches!(
            DemoInfo::read(&mut reader),
            Err(DemoError::InvalidPacketFrame {
                kind: CommandKind::SignonPacket,
                tick: Tick::Signon
            })
        ));
        Ok(())
    }

    #[test]
    fn an_alias_parameter_the_server_info_leaves_out_stays_missing() -> TestResult {
        let mut message = CsvcMsgServerInfo::default();
        let config = message.game_session_config.get_or_insert_default();
        config
            .quantized_float_encoder_aliases
            .resize_with(1, Default::default);
        let body = message.encode_to_vec();
        let decoded = decode_server_info(ProtoSet::ALL[0], Tick::Signon, &body)?;
        assert_eq!(decoded.settings.aliases[0].high, None);
        Ok(())
    }

    #[test]
    fn a_missing_or_negative_class_count_is_none() -> TestResult {
        for (max_classes, class_count) in [(None, None), (Some(-1), None), (Some(30), Some(30))] {
            let body = CsvcMsgServerInfo {
                max_classes,
                ..CsvcMsgServerInfo::default()
            }
            .encode_to_vec();
            let decoded = decode_server_info(ProtoSet::ALL[0], Tick::Signon, &body)?;
            assert_eq!(decoded.settings.class_count, class_count, "{max_classes:?}");
            assert_eq!(decoded.info.max_classes, class_count, "{max_classes:?}");
        }
        Ok(())
    }

    #[test]
    fn a_file_header_without_a_game_directory_has_no_game_version() -> TestResult {
        let mut reader = demo_with_file_header(&CDemoFileHeader::default())?;
        assert!(matches!(
            DemoInfo::read(&mut reader),
            Err(DemoError::MissingGameVersion)
        ));
        Ok(())
    }

    #[test]
    fn a_game_version_without_a_proto_set_is_unknown() -> TestResult {
        let game_version = (0..=u32::MAX)
            .map(GameVersion)
            .find(|game_version| ProtoSet::from_game_version(*game_version).is_none())
            .ok_or("every game version has a proto set")?;
        let mut reader = demo_with_file_header(&CDemoFileHeader {
            game_directory: Some(format!("/game/citadel_v{}", game_version.0)),
            ..CDemoFileHeader::default()
        })?;
        assert!(matches!(
            DemoInfo::read(&mut reader),
            Err(DemoError::UnknownGameVersion { game_version: unknown }) if unknown == game_version
        ));
        Ok(())
    }

    fn demo_with_file_info(
        file_info: &CDemoFileInfo,
    ) -> TestResult<FrameReader<std::io::Cursor<Vec<u8>>>> {
        let game_version = ProtoSet::LATEST
            .game_versions()
            .first()
            .ok_or("the latest proto set has no game version")?;
        let header = CDemoFileHeader {
            game_directory: Some(format!("/game/citadel_v{game_version}")),
            ..CDemoFileHeader::default()
        };
        let mut writer = DemoWriter::new();
        writer.frame(
            CommandKind::FileHeader.id(),
            u32::MAX,
            &header.encode_to_vec(),
        );
        let file_info_offset_bytes = u32::try_from(writer.size_bytes())?;
        writer.set_offsets(file_info_offset_bytes, 0);
        writer.frame(CommandKind::FileInfo.id(), 0, &file_info.encode_to_vec());
        Ok(FrameReader::new(std::io::Cursor::new(writer.into_bytes()))?)
    }

    #[test]
    fn playback_totals_the_file_info_lacks_or_gives_negative_are_none() -> TestResult {
        let mut reader = demo_with_file_info(&CDemoFileInfo {
            playback_time: Some(2.0),
            playback_ticks: None,
            playback_frames: Some(-1),
            ..CDemoFileInfo::default()
        })?;
        let playback = DemoInfo::read(&mut reader)?
            .playback
            .ok_or("no file info")?;
        assert_eq!(
            playback,
            Playback {
                duration_seconds: Some(2.0),
                tick_count: None,
                frame_count: None,
            }
        );
        let mut reader = demo_with_file_info(&CDemoFileInfo::default())?;
        let playback = DemoInfo::read(&mut reader)?
            .playback
            .ok_or("no file info")?;
        assert_eq!(playback.duration_seconds, None);
        Ok(())
    }

    #[test]
    fn the_estimated_tick_rate_needs_a_duration() {
        let complete = Playback {
            duration_seconds: Some(2.0),
            tick_count: Some(128),
            frame_count: Some(128),
        };
        assert_eq!(complete.estimated_ticks_per_second(), Some(64.0));
        let empty = Playback {
            duration_seconds: Some(0.0),
            tick_count: Some(0),
            frame_count: Some(0),
        };
        assert_eq!(empty.estimated_ticks_per_second(), None);
        let without_duration = Playback {
            duration_seconds: None,
            ..complete
        };
        assert_eq!(without_duration.estimated_ticks_per_second(), None);
        let without_ticks = Playback {
            tick_count: None,
            ..complete
        };
        assert_eq!(without_ticks.estimated_ticks_per_second(), None);
    }
}
