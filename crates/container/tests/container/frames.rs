use std::fs::File;
use std::io::BufReader;
use std::path::Path;

use soular_container::{CommandKind, CommandStatistics, DemoEnd, FrameReader, PREAMBLE_SIZE_BYTES};
use soular_corpus::{Corpus, CorpusDemo, DemoSelection, try_in_parallel};
use soular_ids::{GameTick, Tick};
use soular_test_support::{FULL_PACKET_INTERVAL_TICKS, TestResult};

fn demos(selection: DemoSelection) -> TestResult<Vec<CorpusDemo>> {
    Ok(Corpus::open_workspace()?.present_demos(selection)?)
}

fn frame_reader(path: &Path) -> TestResult<FrameReader<BufReader<File>>> {
    let file = soular_replay_file::open(path)?;
    Ok(FrameReader::new(BufReader::new(file))?)
}

#[test]
fn preamble_offsets_point_at_the_trailing_frames() -> TestResult {
    try_in_parallel(&demos(DemoSelection::All)?, |demo| -> TestResult {
        let name = demo.file_name();
        let mut reader = frame_reader(&demo.path)?;
        let preamble = *reader.preamble();
        let file_info_offset_bytes = preamble.file_info_offset_bytes.unwrap();
        let spawn_groups_offset_bytes = preamble.spawn_groups_offset_bytes.unwrap();

        reader.resume_at(spawn_groups_offset_bytes)?;
        let spawn_groups = reader.next_frame()?.unwrap();
        assert_eq!(
            spawn_groups.kind,
            CommandKind::SpawnGroups,
            "{name}: the spawn groups frame is at its preamble offset"
        );

        let file_info = reader.next_frame()?.unwrap();
        assert_eq!(
            file_info.kind,
            CommandKind::FileInfo,
            "{name}: the frame after spawn groups is file info"
        );
        assert_eq!(
            file_info.offset_bytes, file_info_offset_bytes,
            "{name}: file info is at its preamble offset"
        );
        assert!(
            reader.next_frame()?.is_none(),
            "{name}: FileInfo is not last"
        );
        Ok(())
    })?;
    Ok(())
}

#[test]
fn frame_stream_has_the_expected_shape() -> TestResult {
    try_in_parallel(&demos(DemoSelection::All)?, |demo| -> TestResult {
        let name = demo.file_name();
        let mut reader = frame_reader(&demo.path)?;
        let mut has_game_started = false;
        let mut signon_frame_count = 0;
        let mut last_signon_kind = None;
        let mut previous_packet_tick: Option<u32> = None;
        while let Some(frame) = reader.next_frame()? {
            match frame.tick {
                Tick::Signon => {
                    assert!(!has_game_started, "{name}: signon frame after game start");
                    signon_frame_count += 1;
                    last_signon_kind = Some(frame.kind);
                }
                Tick::Game(GameTick(tick)) => {
                    has_game_started = true;
                    if frame.kind == CommandKind::Packet {
                        let expected_tick = previous_packet_tick.map_or(1, |previous| previous + 1);
                        assert_eq!(
                            tick, expected_tick,
                            "{name}: packets must cover every tick once"
                        );
                        previous_packet_tick = Some(tick);
                    }
                }
            }
        }

        assert_eq!(
            last_signon_kind,
            Some(CommandKind::SyncTick),
            "{name}: the signon ends with a sync tick"
        );

        reader.resume_at(PREAMBLE_SIZE_BYTES)?;
        let statistics = CommandStatistics::collect(&mut reader)?;
        assert_eq!(
            statistics.end,
            DemoEnd::Stopped,
            "{name}: the demo ends with a stop frame"
        );
        assert_eq!(
            statistics.signon_frame_count, signon_frame_count,
            "{name}: the statistics count every signon frame"
        );
        assert_eq!(
            statistics.first_tick,
            Some(GameTick(1)),
            "{name}: the first tick is 1"
        );
        let packet_count = statistics.get(CommandKind::Packet).unwrap().frame_count;
        assert_eq!(
            Some(packet_count),
            statistics.last_tick.map(|tick| tick.0 as usize),
            "{name}: there is one packet per tick"
        );
        assert_eq!(
            statistics.distinct_tick_count, packet_count,
            "{name}: every packet has its own tick"
        );
        assert!(
            statistics
                .kinds
                .iter()
                .all(|kind| !matches!(kind.kind, CommandKind::Unknown(_))),
            "{name}: unknown command kinds"
        );

        let full_packets = statistics.full_packets.positions();
        assert_eq!(
            full_packets.first().map(|position| position.tick),
            Some(GameTick(1)),
            "{name}: the first full packet is at tick 1"
        );
        assert_eq!(
            statistics.full_packets.distinct_tick_intervals(),
            vec![FULL_PACKET_INTERVAL_TICKS],
            "{name}: full packets are one interval apart"
        );
        Ok(())
    })?;
    Ok(())
}

#[test]
fn resuming_at_an_indexed_full_packet_reads_that_full_packet() -> TestResult {
    try_in_parallel(&demos(DemoSelection::Tracked)?, |demo| -> TestResult {
        let name = demo.file_name();
        let mut reader = frame_reader(&demo.path)?;
        let positions = reader.full_packet_index()?.positions().to_vec();
        let middle = positions[positions.len() / 2];
        reader.resume_at(middle.offset_bytes)?;
        let frame = reader.next_frame()?.unwrap();
        assert_eq!(
            frame.kind,
            CommandKind::FullPacket,
            "{name}: the frame at the position is a full packet"
        );
        assert_eq!(
            frame.tick,
            Tick::Game(middle.tick),
            "{name}: the full packet has the indexed tick"
        );
        assert!(
            !reader.read_body()?.is_empty(),
            "{name}: the full packet has a body"
        );
        Ok(())
    })?;
    Ok(())
}

#[test]
fn the_full_packet_index_matches_the_statistics_and_keeps_the_position() -> TestResult {
    try_in_parallel(&demos(DemoSelection::Tracked)?, |demo| -> TestResult {
        let name = demo.file_name();
        let mut reader = frame_reader(&demo.path)?;
        let statistics = CommandStatistics::collect(&mut reader)?;
        reader.resume_at(PREAMBLE_SIZE_BYTES)?;
        let first = reader.next_frame()?.unwrap();
        let indexed = reader.full_packet_index()?.positions().to_vec();
        assert_eq!(
            indexed,
            statistics.full_packets.positions(),
            "{name}: the index has the same positions as the statistics"
        );
        let second = reader.next_frame()?.unwrap();
        assert!(
            second.offset_bytes > first.offset_bytes,
            "{name}: the reader keeps its position"
        );
        assert_eq!(
            CommandStatistics::collect(&mut reader)?.frame_count + 2,
            statistics.frame_count,
            "{name}: the index moved the reader"
        );
        Ok(())
    })?;
    Ok(())
}

#[test]
fn every_compressed_body_decompresses_within_limits() -> TestResult {
    try_in_parallel(&demos(DemoSelection::Tracked)?, |demo| -> TestResult {
        let name = demo.file_name();
        let mut reader = FrameReader::new(BufReader::new(soular_replay_file::reader(&demo.path)?))?;
        let mut compressed_frame_count = 0_u64;
        while let Some(frame) = reader.next_frame()? {
            let body = reader.read_body()?;
            if frame.is_compressed {
                compressed_frame_count += 1;
                assert!(
                    !body.is_empty(),
                    "{name}: a compressed body decompresses to bytes"
                );
            }
        }
        assert!(compressed_frame_count > 0, "{name}: no compressed frames");
        Ok(())
    })?;
    Ok(())
}
