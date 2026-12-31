use std::io::{BufReader, Cursor, Read, Seek};
use std::sync::OnceLock;

use proptest::collection::vec;
use proptest::prelude::*;
use soular_demo::entities::{DecodeMode, EntityOptions, EntityReader};
use soular_demo::events::MessageSelection;
use soular_demo::frames::{
    CommandKind, CommandStatistics, ContainerError, ContainerLimits, DemoEnd, FrameReader,
    InputPart,
};
use soular_demo::ids::{GameTick, Tick};
use soular_demo::messages::{MessageReader, MessageSource};
use soular_demo::protos::{PACKET_ENTITIES_MESSAGE_ID, ProtoSet};
use soular_demo::tables::StringTableReader;
use soular_demo::{Demo, DemoError};

use soular_test_support::{FULL_PACKET_INTERVAL_TICKS, OneByteAtATime, TemporaryDirectory};

use crate::support::{
    TestResult, first_full_packets, frame_reader, packet_body, packet_entities_body, read_prefix,
    regression_demo, sequential_frames, synthetic_demo,
};

const BYTES_PER_MEBIBYTE: usize = 1 << 20;
const PREFIX_SIZE_BYTES: usize = 2 * BYTES_PER_MEBIBYTE;
const CORRUPTION_LIMITS: ContainerLimits = ContainerLimits {
    max_encoded_body_size_bytes: 4 * BYTES_PER_MEBIBYTE,
    max_decoded_body_size_bytes: 16 * BYTES_PER_MEBIBYTE,
};

struct ReadOnly<R>(R);

impl<R: Read> Read for ReadOnly<R> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        self.0.read(buffer)
    }
}

#[derive(Debug, PartialEq)]
enum StreamOutcome {
    Ended(Option<DemoEnd>),
    Failed(String),
}

fn real_prefix() -> Result<Option<&'static [u8]>, String> {
    static PREFIX: OnceLock<Result<Option<Vec<u8>>, String>> = OnceLock::new();
    PREFIX
        .get_or_init(|| {
            let Some(demo) =
                regression_demo().map_err(|error| format!("the corpus does not open: {error}"))?
            else {
                return Ok(None);
            };
            read_prefix(&demo.path, PREFIX_SIZE_BYTES as u64)
                .map(Some)
                .map_err(|error| format!("the fixed regression demo is unreadable: {error}"))
        })
        .as_ref()
        .map(Option::as_deref)
        .map_err(Clone::clone)
}

fn seek_targets() -> Result<&'static [GameTick], String> {
    static TARGETS: OnceLock<Result<Vec<GameTick>, String>> = OnceLock::new();
    TARGETS
        .get_or_init(|| {
            let Some(prefix) = real_prefix()? else {
                return Ok(Vec::new());
            };
            let mut frame_reader = FrameReader::new(Cursor::new(prefix))
                .map_err(|error| format!("the prefix does not open: {error}"))?;
            let positions = frame_reader
                .full_packet_index()
                .map_err(|error| format!("the prefix has no full packet index: {error}"))?
                .positions();
            Ok(positions
                .iter()
                .flat_map(|position| {
                    [
                        position.tick,
                        GameTick(position.tick.0 + FULL_PACKET_INTERVAL_TICKS / 2),
                    ]
                })
                .collect())
        })
        .as_deref()
        .map_err(Clone::clone)
}

fn seek_and_read_on<S: MessageSource>(reader: &mut S, tick: GameTick) -> Result<(), TestCaseError>
where
    S::Input: Seek,
{
    if reader.seek(tick).is_err() {
        prop_assert!(
            matches!(reader.next_header(), Err(DemoError::AfterError)),
            "a read after a failed seek to {tick}"
        );
        return Ok(());
    }
    while let Ok(Some(_)) = reader.next_header() {}
    Ok(())
}

fn corrupt(prefix: &[u8], corruptions: Vec<(prop::sample::Index, u8)>) -> Vec<u8> {
    let mut corrupted = prefix.to_vec();
    for (position, byte) in corruptions {
        let index = position.index(corrupted.len());
        corrupted[index] = byte;
    }
    corrupted
}

fn read_every_body<R: Read>(input: R) -> (Vec<(u64, Vec<u8>)>, StreamOutcome) {
    let mut reader = match FrameReader::new(input) {
        Ok(reader) => reader,
        Err(error) => return (Vec::new(), StreamOutcome::Failed(error.to_string())),
    };
    let mut bodies = Vec::new();
    loop {
        match reader.next_frame() {
            Ok(Some(frame)) => match reader.read_body() {
                Ok(body) => bodies.push((frame.offset_bytes, body.to_vec())),
                Err(error) => return (bodies, StreamOutcome::Failed(error.to_string())),
            },
            Ok(None) => return (bodies, StreamOutcome::Ended(reader.end())),
            Err(error) => return (bodies, StreamOutcome::Failed(error.to_string())),
        }
    }
}

#[test]
fn a_demo_cut_at_a_frame_boundary_ends_as_truncated() -> TestResult {
    let Some(demo) = regression_demo()? else {
        return Ok(());
    };
    let [_, second] = first_full_packets(&demo.path)?;
    let cut_offset_bytes = second.offset_bytes;
    let directory = TemporaryDirectory::new("cut-at-boundary")?;
    let copy = directory.path().join("cut.dem");
    std::fs::write(&copy, read_prefix(&demo.path, cut_offset_bytes)?)?;

    let cut_statistics = CommandStatistics::collect(&mut frame_reader(&copy)?)?;
    assert_eq!(
        cut_statistics.end,
        DemoEnd::Truncated,
        "the frame reader shows the cut"
    );
    assert_eq!(
        cut_statistics.full_packets.positions().len(),
        1,
        "one full packet is left before the cut"
    );

    let opened = Demo::open(&copy)?;
    assert_eq!(
        Some(opened.info().proto_set),
        ProtoSet::from_game_version(opened.info().game_version),
        "the header is still readable"
    );
    assert_eq!(
        opened.info().playback,
        None,
        "file info lies beyond the cut"
    );

    let mut event_reader = opened.into_event_reader(MessageSelection::all());
    while event_reader.next_event()?.is_some() {}
    assert_eq!(
        event_reader.source().frame_reader().end(),
        Some(DemoEnd::Truncated),
        "the event reader shows the cut"
    );
    Ok(())
}

#[test]
fn a_demo_cut_inside_a_frame_fails_with_the_cut_position() -> TestResult {
    let Some(demo) = regression_demo()? else {
        return Ok(());
    };
    let [_, second] = first_full_packets(&demo.path)?;
    let cut_size_bytes = second.offset_bytes + 100;
    let directory = TemporaryDirectory::new("cut-inside-frame")?;
    let copy = directory.path().join("cut.dem");
    std::fs::write(&copy, read_prefix(&demo.path, cut_size_bytes)?)?;

    let error = CommandStatistics::collect(&mut frame_reader(&copy)?).unwrap_err();
    assert!(
        matches!(
            error,
            ContainerError::ReadPastEnd {
                part: InputPart::FrameBody,
                offset_bytes,
            } if offset_bytes == cut_size_bytes
        ),
        "{error}"
    );
    Ok(())
}

#[test]
fn every_read_after_a_message_reader_error_is_an_after_error() -> TestResult {
    let Some(demo) = regression_demo()? else {
        return Ok(());
    };
    let mut frame_reader = sequential_frames(&demo.path)?;
    let mut packet_offset_bytes = None;
    while let Some(frame) = frame_reader.next_frame()? {
        if frame.kind == CommandKind::Packet && frame.tick > Tick::Game(GameTick(1000)) {
            packet_offset_bytes = Some(frame.offset_bytes);
            break;
        }
    }
    drop(frame_reader);
    let packet_offset_bytes = packet_offset_bytes.ok_or("no packet after tick 1000")?;
    let bytes = read_prefix(&demo.path, packet_offset_bytes + 50)?;
    let mut reader = MessageReader::new(FrameReader::new(Cursor::new(bytes))?)?;
    let first_error = loop {
        match reader.next_header() {
            Ok(Some(_)) => {}
            Ok(None) => return Err("the cut demo ended without an error".into()),
            Err(error) => break error,
        }
    };
    assert!(
        !matches!(first_error, DemoError::AfterError),
        "the first error names the problem: {first_error}"
    );
    assert!(
        matches!(reader.next_header(), Err(DemoError::AfterError)),
        "next_header after the error"
    );
    assert!(
        matches!(reader.next_message(), Err(DemoError::AfterError)),
        "next_message after the error"
    );
    assert!(
        matches!(reader.read_body(), Err(DemoError::AfterError)),
        "read_body after the error"
    );
    Ok(())
}

#[test]
fn a_reader_without_seek_gives_the_same_statistics_as_a_file() -> TestResult {
    let Some(demo) = regression_demo()? else {
        return Ok(());
    };
    let from_file = CommandStatistics::collect(&mut frame_reader(&demo.path)?)?;
    let read_only = ReadOnly(BufReader::new(soular_replay_file::reader(&demo.path)?));
    let from_read_only = CommandStatistics::collect(&mut FrameReader::new(read_only)?)?;
    assert_eq!(
        from_read_only, from_file,
        "the statistics do not need seeking"
    );
    Ok(())
}

#[test]
fn one_byte_reads_give_the_same_frames_and_bodies() -> TestResult {
    let Some(prefix) = real_prefix()? else {
        return Ok(());
    };
    let from_cursor = read_every_body(Cursor::new(prefix.to_vec()));
    let from_one_byte_reads = read_every_body(OneByteAtATime(Cursor::new(prefix.to_vec())));
    assert!(!from_cursor.0.is_empty(), "the prefix has no frames");
    assert_eq!(
        from_one_byte_reads, from_cursor,
        "one-byte reads change nothing"
    );
    Ok(())
}

#[test]
fn a_packet_frame_whose_data_is_not_bytes_is_invalid() -> TestResult {
    let tick = Tick::Game(GameTick(1));
    let bytes = synthetic_demo(&[(CommandKind::Packet, tick, vec![0x18, 0x00])])?;
    let mut reader = MessageReader::new(FrameReader::new(Cursor::new(bytes))?)?;
    let error = reader.next_header().unwrap_err();
    assert!(
        matches!(
            error,
            DemoError::InvalidPacketFrame {
                kind: CommandKind::Packet,
                tick: error_tick,
            } if error_tick == tick
        ),
        "{error}"
    );
    assert!(
        matches!(reader.next_header(), Err(DemoError::AfterError)),
        "next_header after the error"
    );
    Ok(())
}

#[test]
fn entity_data_before_the_schema_is_an_error() -> TestResult {
    let tick = Tick::Game(GameTick(1));
    let entities = packet_body(&[(
        PACKET_ENTITIES_MESSAGE_ID,
        packet_entities_body(0, &[], &[])?,
    )])?;
    let bytes = synthetic_demo(&[(CommandKind::Packet, tick, entities)])?;
    let mut reader = EntityReader::with_options(
        FrameReader::new(Cursor::new(bytes))?,
        EntityOptions::default(),
    )?;
    let error = reader.next_header().unwrap_err();
    assert!(
        matches!(error, DemoError::MissingSchema { tick: error_tick } if error_tick == tick),
        "{error}"
    );
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    #[test]
    fn corrupted_real_demos_never_panic(
        corruptions in vec((any::<prop::sample::Index>(), any::<u8>()), 1..16)
    ) {
        let Some(prefix) = real_prefix().map_err(TestCaseError::fail)? else { return Ok(()) };
        let corrupted = corrupt(prefix, corruptions);
        let Ok(mut reader) = FrameReader::with_limits(Cursor::new(corrupted), CORRUPTION_LIMITS)
        else {
            return Ok(());
        };
        while let Ok(Some(_)) = reader.next_frame() {
            if reader.read_body().is_err() {
                break;
            }
        }
    }

    #[test]
    fn corrupted_real_demos_never_panic_in_any_reader(
        corruptions in vec((any::<prop::sample::Index>(), any::<u8>()), 1..16),
        is_lenient in any::<bool>(),
    ) {
        let Some(prefix) = real_prefix().map_err(TestCaseError::fail)? else { return Ok(()) };
        let corrupted = corrupt(prefix, corruptions);
        let open_frame_reader = || FrameReader::with_limits(Cursor::new(corrupted.clone()), CORRUPTION_LIMITS).ok();
        if let Some(Ok(mut message_reader)) = open_frame_reader().map(MessageReader::new) {
            while let Ok(Some(_)) = message_reader.next_message() {}
        }
        if let Some(Ok(string_table_reader)) = open_frame_reader().map(StringTableReader::new) {
            let mut event_reader = string_table_reader.with_events(MessageSelection::all());
            while let Ok(Some(_)) = event_reader.next_event() {}
        }
        let options = EntityOptions { mode: if is_lenient { DecodeMode::Lenient } else { DecodeMode::Strict }, ..EntityOptions::default() };
        if let Some(Ok(mut entity_reader)) = open_frame_reader().map(|frame_reader| EntityReader::with_options(frame_reader, options.clone())) {
            while let Ok(Some(_)) = entity_reader.next_header() {}
        }
        if let Ok(demo) = Demo::with_limits(Cursor::new(corrupted.clone()), CORRUPTION_LIMITS) {
            let mut entity_reader = demo.into_entity_reader(EntityOptions::default());
            while let Ok(Some(_)) = entity_reader.next_message() {}
        }
    }

    #[test]
    fn corrupted_real_demos_never_panic_when_seeking(
        corruptions in vec((any::<prop::sample::Index>(), any::<u8>()), 1..16),
        is_lenient in any::<bool>(),
    ) {
        let Some(prefix) = real_prefix().map_err(TestCaseError::fail)? else { return Ok(()) };
        let targets = seek_targets().map_err(TestCaseError::fail)?;
        prop_assert!(!targets.is_empty(), "the prefix has a full packet to seek to");
        let corrupted = corrupt(prefix, corruptions);
        let open_frame_reader = || FrameReader::with_limits(Cursor::new(corrupted.clone()), CORRUPTION_LIMITS).ok();
        let options = EntityOptions { mode: if is_lenient { DecodeMode::Lenient } else { DecodeMode::Strict }, ..EntityOptions::default() };
        for &target in targets {
            if let Some(Ok(mut message_reader)) = open_frame_reader().map(MessageReader::new) {
                seek_and_read_on(&mut message_reader, target)?;
            }
            if let Some(Ok(mut string_table_reader)) = open_frame_reader().map(StringTableReader::new) {
                seek_and_read_on(&mut string_table_reader, target)?;
            }
            if let Some(Ok(mut entity_reader)) = open_frame_reader().map(|frame_reader| EntityReader::with_options(frame_reader, options.clone())) {
                seek_and_read_on(&mut entity_reader, target)?;
            }
        }
    }

}
