use std::io::{Cursor, Read};

use proptest::collection::vec;
use proptest::prelude::*;
use soular_container::{
    COMPRESSED_FLAG, CommandKind, ContainerError, ContainerLimits, DemoEnd, FrameReader,
    SOURCE_2_MAGIC,
};
use soular_ids::Tick;
use soular_test_support::{DemoWriter, OneByteAtATime};

const STOP_COMMAND_ID: u32 = 0;

#[derive(Debug, Clone)]
struct GeneratedFrame {
    command_id: u32,
    raw_tick: u32,
    body: Vec<u8>,
    is_compressed: bool,
    should_read_body: bool,
}

#[derive(Debug, PartialEq)]
struct ReadFrame {
    kind: CommandKind,
    tick: Tick,
    is_compressed: bool,
    body: Option<Vec<u8>>,
}

#[derive(Debug)]
struct ReadBack {
    frames: Vec<ReadFrame>,
    is_at_end: bool,
    end: Option<DemoEnd>,
}

fn encode_demo(frames: &[GeneratedFrame]) -> Vec<u8> {
    let mut writer = DemoWriter::new();
    for frame in frames {
        let stored_body = if frame.is_compressed {
            snap::raw::Encoder::new()
                .compress_vec(&frame.body)
                .unwrap_or_default()
        } else {
            frame.body.clone()
        };
        let raw_command_id = frame.command_id
            | if frame.is_compressed {
                COMPRESSED_FLAG
            } else {
                0
            };
        writer.frame(raw_command_id, frame.raw_tick, &stored_body);
    }
    writer.into_bytes()
}

fn generated_frame() -> impl Strategy<Value = GeneratedFrame> {
    (
        prop_oneof![0_u32..19, 19_u32..63],
        prop_oneof![Just(u32::MAX), 0_u32..200_000],
        vec(any::<u8>(), 0..300),
        any::<bool>(),
        any::<bool>(),
    )
        .prop_map(
            |(command_id, raw_tick, body, is_compressed, should_read_body)| GeneratedFrame {
                command_id,
                raw_tick,
                body,
                is_compressed,
                should_read_body,
            },
        )
}

fn read_back<R: Read>(reader: R, frames: &[GeneratedFrame]) -> Result<ReadBack, ContainerError> {
    let mut frame_reader = FrameReader::new(reader)?;
    let mut read_frames = Vec::new();
    for expected in frames {
        let Some(frame) = frame_reader.next_frame()? else {
            break;
        };
        let body = if expected.should_read_body {
            Some(frame_reader.read_body()?.to_vec())
        } else {
            None
        };
        read_frames.push(ReadFrame {
            kind: frame.kind,
            tick: frame.tick,
            is_compressed: frame.is_compressed,
            body,
        });
    }
    let is_at_end = frame_reader.next_frame()?.is_none();
    Ok(ReadBack {
        frames: read_frames,
        is_at_end,
        end: frame_reader.end(),
    })
}

fn is_unexpected_end(error: &ContainerError) -> bool {
    matches!(error, ContainerError::ReadPastEnd { .. })
}

fn drain_without_panicking<R: Read>(reader: R, limits: ContainerLimits) {
    let Ok(mut frame_reader) = FrameReader::with_limits(reader, limits) else {
        return;
    };
    loop {
        match frame_reader.next_frame() {
            Ok(Some(_)) => {
                if frame_reader.read_body().is_err() {
                    return;
                }
            }
            Ok(None) | Err(_) => return,
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    #[test]
    fn generated_frame_streams_read_back_exactly(frames in vec(generated_frame(), 0..40)) {
        let bytes = encode_demo(&frames);
        let expected_end = if frames.iter().any(|frame| frame.command_id == STOP_COMMAND_ID) {
            DemoEnd::Stopped
        } else {
            DemoEnd::Truncated
        };
        let expected: Vec<_> = frames
            .iter()
            .map(|frame| ReadFrame {
                kind: CommandKind::from_id(frame.command_id),
                tick: Tick::from_raw(frame.raw_tick),
                is_compressed: frame.is_compressed,
                body: frame.should_read_body.then(|| frame.body.clone()),
            })
            .collect();

        let from_cursor = read_back(Cursor::new(bytes.clone()), &frames).unwrap();
        prop_assert_eq!(&from_cursor.frames, &expected);
        prop_assert!(from_cursor.is_at_end);
        prop_assert_eq!(from_cursor.end, Some(expected_end));

        let from_one_byte_reads = read_back(OneByteAtATime(Cursor::new(bytes)), &frames).unwrap();
        prop_assert_eq!(&from_one_byte_reads.frames, &expected);
        prop_assert!(from_one_byte_reads.is_at_end);
        prop_assert_eq!(from_one_byte_reads.end, Some(expected_end));
    }

    #[test]
    fn random_bytes_after_the_magic_never_panic(tail in vec(any::<u8>(), 0..4096)) {
        let mut bytes = SOURCE_2_MAGIC.to_vec();
        bytes.extend_from_slice(&tail);
        let limits = ContainerLimits {
            max_encoded_body_size_bytes: 1 << 16,
            max_decoded_body_size_bytes: 1 << 18,
        };
        drain_without_panicking(Cursor::new(bytes), limits);
    }

    #[test]
    fn cutting_a_stream_anywhere_ends_cleanly_or_with_an_error(
        frames in vec(generated_frame(), 1..20),
        cut in any::<prop::sample::Index>(),
    ) {
        let bytes = encode_demo(&frames);
        let cut_size_bytes = cut.index(bytes.len() + 1);
        let mut frame_reader = match FrameReader::new(Cursor::new(bytes[..cut_size_bytes].to_vec())) {
            Ok(frame_reader) => frame_reader,
            Err(error) => {
                prop_assert!(is_unexpected_end(&error), "cut at byte {cut_size_bytes}: {error}");
                return Ok(());
            }
        };
        loop {
            match frame_reader.next_frame() {
                Ok(Some(_)) => {
                    if let Err(error) = frame_reader.read_body() {
                        prop_assert!(is_unexpected_end(&error), "cut at byte {cut_size_bytes}: {error}");
                        break;
                    }
                }
                Ok(None) => {
                    prop_assert!(frame_reader.end().is_some());
                    break;
                }
                Err(error) => {
                    prop_assert!(is_unexpected_end(&error), "cut at byte {cut_size_bytes}: {error}");
                    break;
                }
            }
        }
    }
}
