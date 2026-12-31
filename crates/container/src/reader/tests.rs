use std::io::Cursor;

use soular_ids::GameTick;
use soular_test_support::{DemoWriter, TestResult, push_uvarint};

use super::*;
use crate::{DecompressionError, FullPacketPosition};

const GIBIBYTE_SNAPPY_HEADER: [u8; 6] = [0x80, 0x80, 0x80, 0x80, 0x04, 0x00];

fn reader(bytes: Vec<u8>) -> Result<FrameReader<Cursor<Vec<u8>>>, ContainerError> {
    FrameReader::new(Cursor::new(bytes))
}

fn packet_full_packet_and_stop() -> Result<(Vec<u8>, u64), std::num::TryFromIntError> {
    let mut writer = DemoWriter::new();
    writer.frame(7, 1, b"first");
    let full_packet_offset_bytes = u64::try_from(writer.size_bytes())?;
    writer.frame(13, 2, b"full").frame(0, 2, b"");
    Ok((writer.into_bytes(), full_packet_offset_bytes))
}

#[test]
fn source_1_and_unknown_magic_are_errors() {
    let source_1 = [b"HL2DEMO\0".as_slice(), &[0; 8]].concat();
    assert!(matches!(
        FrameReader::new(Cursor::new(source_1)),
        Err(ContainerError::UnsupportedSource1Demo)
    ));
    assert!(matches!(
        FrameReader::new(Cursor::new(vec![b'X'; 16])),
        Err(ContainerError::InvalidMagic { .. })
    ));
    assert!(matches!(
        FrameReader::new(Cursor::new(b"PBDEM".to_vec())),
        Err(ContainerError::ReadPastEnd {
            part: InputPart::Preamble,
            ..
        })
    ));
}

#[test]
fn zero_offsets_are_absent() -> TestResult {
    let frame_reader = reader(DemoWriter::new().into_bytes())?;
    assert_eq!(frame_reader.preamble().file_info_offset_bytes, None);
    assert_eq!(frame_reader.preamble().spawn_groups_offset_bytes, None);
    let frame_reader = reader(DemoWriter::new().set_offsets(120, 100).as_bytes().to_vec())?;
    assert_eq!(frame_reader.preamble().file_info_offset_bytes, Some(120));
    assert_eq!(frame_reader.preamble().spawn_groups_offset_bytes, Some(100));
    Ok(())
}

#[test]
fn frames_are_read_and_unread_bodies_skipped() -> TestResult {
    let bytes = DemoWriter::new()
        .frame(1, u32::MAX, b"header")
        .frame(7, 1, b"packet")
        .frame(0, 1, b"")
        .as_bytes()
        .to_vec();
    let mut frame_reader = reader(bytes)?;

    let first = frame_reader.next_frame()?.ok_or("no frame")?;
    assert_eq!(first.kind, CommandKind::FileHeader);
    assert_eq!(first.tick, Tick::Signon);
    assert_eq!(first.offset_bytes, 16);
    assert_eq!(frame_reader.read_body()?, b"header");

    let second = frame_reader.next_frame()?.ok_or("no frame")?;
    assert_eq!(second.kind, CommandKind::Packet);
    assert_eq!(second.tick, Tick::Game(GameTick(1)));
    assert_eq!(second.offset_bytes, 29, "the header occupies 13 bytes");

    let third = frame_reader.next_frame()?.ok_or("no frame")?;
    assert_eq!(third.kind, CommandKind::Stop);
    assert!(frame_reader.next_frame()?.is_none());
    assert_eq!(frame_reader.end(), Some(DemoEnd::Stopped));
    Ok(())
}

#[test]
fn snappy_bodies_are_decompressed() -> TestResult {
    let body = b"a body that repeats, a body that repeats, a body that repeats".to_vec();
    let compressed = snap::raw::Encoder::new().compress_vec(&body)?;
    let bytes = DemoWriter::new()
        .frame(7 | COMPRESSED_FLAG, 5, &compressed)
        .as_bytes()
        .to_vec();
    let mut frame_reader = reader(bytes)?;
    let frame = frame_reader.next_frame()?.ok_or("no frame")?;
    assert!(frame.is_compressed);
    assert_eq!(frame.kind, CommandKind::Packet);
    assert_eq!(frame_reader.read_body()?, body.as_slice());
    Ok(())
}

#[test]
fn unknown_commands_are_read_and_skipped() -> TestResult {
    let bytes = DemoWriter::new()
        .frame(34, 1, b"future")
        .frame(0, 1, b"")
        .as_bytes()
        .to_vec();
    let mut frame_reader = reader(bytes)?;
    assert_eq!(
        frame_reader.next_frame()?.ok_or("no frame")?.kind,
        CommandKind::Unknown(34)
    );
    assert_eq!(
        frame_reader.next_frame()?.ok_or("no frame")?.kind,
        CommandKind::Stop
    );
    Ok(())
}

#[test]
fn end_without_stop_is_truncated() -> TestResult {
    let bytes = DemoWriter::new().frame(7, 1, b"packet").as_bytes().to_vec();
    let mut frame_reader = reader(bytes)?;
    frame_reader.next_frame()?;
    assert!(frame_reader.next_frame()?.is_none());
    assert_eq!(frame_reader.end(), Some(DemoEnd::Truncated));
    Ok(())
}

#[test]
fn end_inside_a_frame_is_an_error() -> TestResult {
    let mut bytes = DemoWriter::new().frame(7, 1, b"packet").as_bytes().to_vec();
    bytes.truncate(bytes.len() - 2);
    let mut frame_reader = reader(bytes.clone())?;
    frame_reader.next_frame()?;
    assert!(matches!(
        frame_reader.read_body(),
        Err(ContainerError::ReadPastEnd {
            part: InputPart::FrameBody,
            ..
        })
    ));

    let mut frame_reader = reader(bytes)?;
    frame_reader.next_frame()?;
    assert!(matches!(
        frame_reader.next_frame(),
        Err(ContainerError::ReadPastEnd {
            part: InputPart::FrameBody,
            ..
        })
    ));

    let mut header_only = DemoWriter::new().as_bytes().to_vec();
    header_only.extend_from_slice(&[7, 0x81]);
    let mut frame_reader = reader(header_only)?;
    assert!(matches!(
        frame_reader.next_frame(),
        Err(ContainerError::ReadPastEnd {
            part: InputPart::FrameHeader,
            ..
        })
    ));
    Ok(())
}

#[test]
fn an_overlong_varint_is_an_error() -> TestResult {
    let mut bytes = DemoWriter::new().as_bytes().to_vec();
    bytes.extend_from_slice(&[0x80, 0x80, 0x80, 0x80, 0x80, 0x01]);
    assert!(matches!(
        reader(bytes)?.next_frame(),
        Err(ContainerError::InvalidVarint { offset_bytes: 16 })
    ));
    Ok(())
}

#[test]
fn oversized_bodies_are_rejected() -> TestResult {
    let limits = ContainerLimits {
        max_encoded_body_size_bytes: 4,
        max_decoded_body_size_bytes: 8,
    };
    let bytes = DemoWriter::new()
        .frame(7, 1, b"too large")
        .as_bytes()
        .to_vec();
    let mut frame_reader = FrameReader::with_limits(Cursor::new(bytes), limits)?;
    let error = frame_reader.next_frame().unwrap_err();
    assert!(matches!(
        error,
        ContainerError::LimitExceeded {
            kind: ContainerLimitKind::EncodedBodySize,
            value: 9,
            ..
        }
    ));
    assert_eq!(
        error.to_string(),
        "the encoded body size in bytes is 9, over the limit of 4 in the packet frame at byte 16 (tick 1)"
    );

    let compressed = snap::raw::Encoder::new().compress_vec(&[0_u8; 64])?;
    let bytes = DemoWriter::new()
        .frame(7 | COMPRESSED_FLAG, 1, &compressed)
        .as_bytes()
        .to_vec();
    let limits = ContainerLimits {
        max_encoded_body_size_bytes: 1024,
        max_decoded_body_size_bytes: 8,
    };
    let mut frame_reader = FrameReader::with_limits(Cursor::new(bytes), limits)?;
    frame_reader.next_frame()?;
    assert!(matches!(
        frame_reader.read_body(),
        Err(ContainerError::LimitExceeded {
            kind: ContainerLimitKind::DecodedBodySize,
            value: 64,
            ..
        })
    ));
    Ok(())
}

#[test]
fn a_body_that_does_not_decompress_names_its_frame_and_carries_the_cause() -> TestResult {
    let bytes = DemoWriter::new()
        .frame(7 | COMPRESSED_FLAG, 1, &[0x05, 0xff, 0xff])
        .as_bytes()
        .to_vec();
    let mut frame_reader = reader(bytes)?;
    frame_reader.next_frame()?;
    let error = frame_reader.read_body().unwrap_err();
    assert!(matches!(error, ContainerError::Decompression { .. }));
    assert_eq!(
        error.to_string(),
        "cannot decompress the body of the packet frame at byte 16 (tick 1)"
    );
    let source = std::error::Error::source(&error).ok_or("no source")?;
    assert!(source.downcast_ref::<DecompressionError>().is_some());
    Ok(())
}

#[test]
fn a_body_size_over_the_limit_is_refused_before_the_body_is_read() -> TestResult {
    let mut bytes = DemoWriter::new().into_bytes();
    push_uvarint(&mut bytes, 7);
    push_uvarint(&mut bytes, 1);
    push_uvarint(&mut bytes, 1 << 30);
    let mut frame_reader = reader(bytes)?;
    assert!(matches!(
        frame_reader.next_frame(),
        Err(ContainerError::LimitExceeded {
            kind: ContainerLimitKind::EncodedBodySize,
            value: 0x4000_0000,
            ..
        })
    ));
    Ok(())
}

#[test]
fn a_decompressed_size_over_the_limit_is_refused_before_decompressing() -> TestResult {
    let bytes = DemoWriter::new()
        .frame(7 | COMPRESSED_FLAG, 1, &GIBIBYTE_SNAPPY_HEADER)
        .as_bytes()
        .to_vec();
    let mut frame_reader = reader(bytes)?;
    frame_reader.next_frame()?;
    assert!(matches!(
        frame_reader.read_body(),
        Err(ContainerError::LimitExceeded {
            kind: ContainerLimitKind::DecodedBodySize,
            value: 0x4000_0000,
            ..
        })
    ));
    Ok(())
}

#[test]
fn reading_a_body_twice_is_an_error() -> TestResult {
    let bytes = DemoWriter::new().frame(7, 1, b"packet").as_bytes().to_vec();
    let mut frame_reader = reader(bytes)?;
    frame_reader.next_frame()?;
    frame_reader.read_body()?;
    assert!(matches!(
        frame_reader.read_body(),
        Err(ContainerError::NoPendingBody)
    ));
    Ok(())
}

#[test]
fn a_reader_resumes_at_a_frame_offset() -> TestResult {
    let mut writer = DemoWriter::new();
    writer.frame(7, 1, b"first");
    let second_offset_bytes = u64::try_from(writer.size_bytes())?;
    writer.frame(13, 2, b"second");
    let mut frame_reader = reader(writer.into_bytes())?;
    frame_reader.resume_at(second_offset_bytes)?;
    let frame = frame_reader.next_frame()?.ok_or("no frame")?;
    assert_eq!(frame.kind, CommandKind::FullPacket);
    assert_eq!(frame.offset_bytes, second_offset_bytes);
    assert_eq!(frame_reader.read_body()?, b"second");
    Ok(())
}

#[test]
fn a_data_error_fails_every_read_until_a_resume() -> TestResult {
    let mut writer = DemoWriter::new();
    let first_offset_bytes = u64::try_from(writer.size_bytes())?;
    writer.frame(7, 1, b"first");
    let mut bytes = writer.into_bytes();
    let corrupt_offset_bytes = u64::try_from(bytes.len())?;
    bytes.extend_from_slice(&[0x80, 0x80, 0x80, 0x80, 0x80, 0x01]);
    let mut frame_reader = reader(bytes)?;
    frame_reader.next_frame()?;

    assert!(matches!(
        frame_reader.next_frame(),
        Err(ContainerError::InvalidVarint { offset_bytes }) if offset_bytes == corrupt_offset_bytes
    ));
    assert!(frame_reader.has_failed());
    assert!(matches!(
        frame_reader.next_frame(),
        Err(ContainerError::AfterError)
    ));
    assert!(matches!(
        frame_reader.read_body(),
        Err(ContainerError::AfterError)
    ));
    assert_eq!(frame_reader.body(), None);
    assert_eq!(frame_reader.end(), None);

    frame_reader.resume_at(first_offset_bytes)?;
    assert!(!frame_reader.has_failed());
    let frame = frame_reader
        .next_frame()?
        .ok_or("no frame after the resume")?;
    assert_eq!(frame.offset_bytes, first_offset_bytes);
    assert_eq!(frame_reader.read_body()?, b"first");
    Ok(())
}

#[test]
fn a_usage_error_leaves_the_reader_readable() -> TestResult {
    let bytes = DemoWriter::new()
        .frame(7, 1, b"first")
        .frame(7, 2, b"second")
        .as_bytes()
        .to_vec();
    let mut frame_reader = reader(bytes)?;
    assert!(matches!(
        frame_reader.read_body(),
        Err(ContainerError::NoPendingBody)
    ));
    assert!(!frame_reader.has_failed());
    frame_reader.next_frame()?;
    assert_eq!(frame_reader.read_body()?, b"first");
    Ok(())
}

#[test]
fn indexing_keeps_a_body_already_read() -> TestResult {
    let (bytes, full_packet_offset_bytes) = packet_full_packet_and_stop()?;
    let mut frame_reader = reader(bytes)?;
    frame_reader.next_frame()?;
    frame_reader.read_body()?;

    let index = frame_reader.full_packet_index()?;
    assert_eq!(
        index.positions(),
        [FullPacketPosition {
            tick: GameTick(2),
            offset_bytes: full_packet_offset_bytes,
        }]
    );
    assert_eq!(frame_reader.body(), Some(b"first".as_slice()));
    let frame = frame_reader
        .next_frame()?
        .ok_or("no frame after the index")?;
    assert_eq!(frame.offset_bytes, full_packet_offset_bytes);
    assert_eq!(frame_reader.read_body()?, b"full");
    Ok(())
}

#[test]
fn indexing_keeps_the_pending_body_readable() -> TestResult {
    let (bytes, full_packet_offset_bytes) = packet_full_packet_and_stop()?;
    let mut frame_reader = reader(bytes)?;
    frame_reader.next_frame()?;

    frame_reader.full_packet_index()?;
    assert_eq!(frame_reader.read_body()?, b"first");
    let frame = frame_reader
        .next_frame()?
        .ok_or("no frame after the index")?;
    assert_eq!(frame.offset_bytes, full_packet_offset_bytes);
    Ok(())
}

#[test]
fn indexing_a_demo_cut_inside_a_body_keeps_the_frames_before_the_cut() -> TestResult {
    let mut writer = DemoWriter::new();
    writer.frame(7, 1, b"first");
    let full_packet_offset_bytes = u64::try_from(writer.size_bytes())?;
    writer.frame(13, 2, b"full").frame(7, 3, b"cut packet");
    let mut bytes = writer.into_bytes();
    bytes.truncate(bytes.len() - 4);
    let mut frame_reader = reader(bytes)?;
    let first = frame_reader.next_frame()?.ok_or("no first frame")?;

    let index = frame_reader.full_packet_index()?;
    assert_eq!(
        index.positions(),
        [FullPacketPosition {
            tick: GameTick(2),
            offset_bytes: full_packet_offset_bytes,
        }]
    );
    assert_eq!(frame_reader.offset_bytes(), first.offset_bytes + 3);
    assert!(!frame_reader.has_failed());
    assert_eq!(frame_reader.end(), None);
    assert_eq!(frame_reader.read_body()?, b"first");
    frame_reader.next_frame()?;
    frame_reader.next_frame()?;
    assert!(matches!(
        frame_reader.next_frame(),
        Err(ContainerError::ReadPastEnd {
            part: InputPart::FrameBody,
            ..
        })
    ));
    Ok(())
}

#[test]
fn indexing_a_demo_cut_inside_the_last_body_restores_its_end() -> TestResult {
    let mut writer = DemoWriter::new();
    writer.frame(13, 2, b"full").frame(7, 3, b"cut packet");
    let mut bytes = writer.into_bytes();
    bytes.truncate(bytes.len() - 4);
    let mut frame_reader = reader(bytes)?;
    while frame_reader.next_frame().is_ok() {}
    assert!(frame_reader.has_failed());

    assert_eq!(frame_reader.full_packet_index()?.positions().len(), 1);
    assert!(frame_reader.has_failed());
    assert!(matches!(
        frame_reader.next_frame(),
        Err(ContainerError::AfterError)
    ));
    Ok(())
}

#[test]
fn a_resume_forgets_a_stop_read_before_it() -> TestResult {
    let mut writer = DemoWriter::new();
    writer.frame(7, 1, b"first").frame(0, 1, b"");
    let last_offset_bytes = u64::try_from(writer.size_bytes())?;
    writer.frame(7, 2, b"last");
    let mut frame_reader = reader(writer.into_bytes())?;
    while frame_reader.next_frame()?.is_some() {}
    assert_eq!(frame_reader.end(), Some(DemoEnd::Stopped));

    frame_reader.resume_at(last_offset_bytes)?;
    assert_eq!(frame_reader.end(), None);
    while frame_reader.next_frame()?.is_some() {}
    assert_eq!(frame_reader.end(), Some(DemoEnd::Truncated));
    Ok(())
}
