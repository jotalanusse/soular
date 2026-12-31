use std::io::Cursor;

use prost::Message;
use soular_demo::frames::DemoEnd;
use soular_demo::protos::CDemoPacket;
use soular_test_support::{BitWriter, DemoWriter, TestResult};

use super::*;
use crate::{AuditDiagnosticKind, AuditRegionKind};

fn wrong_binding(proto_set: ProtoSet, _message_id: MessageId) -> AuditMessageDisposition {
    match proto_set.message_type("CMsgVector") {
        Some(message) => AuditMessageDisposition::Protobuf(message.layout),
        None => AuditMessageDisposition::Classified(AuditStatus::Unsupported),
    }
}

fn packet(messages: &[(u32, &[u8])]) -> TestResult<Vec<u8>> {
    let mut bits = BitWriter::new();
    for (id, body) in messages {
        bits.write_ubitvar(*id)
            .write_uvarint(u64::try_from(body.len())?)
            .write_bytes(body);
    }
    bits.write_bits(0b10101, 5);
    Ok(CDemoPacket {
        data: Some(bits.into_bytes()),
    }
    .encode_to_vec())
}

fn recording(body: &[u8], command: u32) -> Vec<u8> {
    let mut demo = DemoWriter::new();
    demo.frame(command, 1, body).frame(0, 2, &[]);
    demo.into_bytes()
}

#[test]
fn direct_frame_packet_and_protobuf_partitions_preserve_source_ranges() -> TestResult {
    let body = packet(&[(4, &[8, 1])])?;
    let bytes = recording(&body, 7);
    let mut reader = AuditReader::new(
        FrameReader::new(Cursor::new(&bytes))?,
        ProtoSet::ALL[0],
        AuditOptions::default(),
    )?;
    let mut batches = Vec::new();
    while let Some(batch) = reader.next_batch()? {
        batches.push(batch);
    }
    assert_eq!(batches.len(), 3);
    let physical = batches
        .iter()
        .map(AuditBatch::physical_size_bits)
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .sum::<u64>();
    assert_eq!(physical, u64::try_from(bytes.len())? * BITS_PER_BYTE as u64);
    let frame = &batches[1];
    assert_eq!(frame.diagnostics(), []);
    let message = frame
        .buffers()
        .iter()
        .find(|buffer| {
            matches!(
                buffer.kind,
                AuditBufferKind::NetworkMessage {
                    message_id: MessageId(4),
                    message_name: Some("CNETMsg_Tick")
                }
            )
        })
        .ok_or("missing tick buffer")?;
    assert!(
        frame
            .regions()
            .iter()
            .any(|region| region.buffer == message.key.buffer
                && region.range_bits == (0..16)
                && matches!(
                    region.kind,
                    AuditRegionKind::ProtobufField {
                        message_name: "CNETMsg_Tick",
                        number: 1
                    }
                ))
    );
    let packet = frame
        .buffers()
        .iter()
        .find(|buffer| buffer.kind == AuditBufferKind::PacketMessages)
        .ok_or("missing packet buffer")?;
    assert!(
        frame
            .regions()
            .iter()
            .any(|region| region.buffer == packet.key.buffer
                && region.range_bits == (30..40)
                && region.status
                    == AuditStatus::Unqualified(AuditUnqualifiedReason::PacketResidual))
    );
    assert_eq!(reader.frame_reader().end(), Some(DemoEnd::Stopped));
    Ok(())
}

#[test]
fn compressed_frames_link_encoded_bytes_to_a_distinct_logical_extent() -> TestResult {
    let body = packet(&[(4, &[8, 1])])?;
    let mut encoded = vec![
        u8::try_from(body.len())?,
        u8::try_from((body.len() - 1) << 2)?,
    ];
    encoded.extend(&body);
    let bytes = recording(&encoded, 71);
    let mut reader = AuditReader::new(
        FrameReader::new(Cursor::new(bytes))?,
        ProtoSet::ALL[0],
        AuditOptions::default(),
    )?;
    reader.next_batch()?.ok_or("missing preamble")?;
    let batch = reader.next_batch()?.ok_or("missing compressed frame")?;
    let link = batch
        .source_links()
        .iter()
        .find(|link| link.transform == AuditTransform::Snappy)
        .ok_or("missing compression link")?;
    assert_eq!(link.source.range_bits, 24..96);
    assert_eq!(link.target_range_bits, 0..56);
    assert_eq!(batch.physical_size_bits()?, 96);
    Ok(())
}

#[test]
fn aliases_keep_transport_ids_and_ambiguous_empty_bodies_remain_unqualified() -> TestResult {
    for set in ProtoSet::ALL {
        let body = packet(&[(76, &[]), (79, &[])])?;
        let mut reader = AuditReader::new(
            FrameReader::new(Cursor::new(recording(&body, 7)))?,
            set,
            AuditOptions::default(),
        )?;
        reader.next_batch()?.ok_or("missing preamble")?;
        let batch = reader.next_batch()?.ok_or("missing packet")?;
        let ids = batch
            .buffers()
            .iter()
            .filter_map(|buffer| {
                if let AuditBufferKind::NetworkMessage {
                    message_id,
                    message_name: Some("CSVCMsg_UserCommands"),
                } = buffer.kind
                {
                    Some(message_id.0)
                } else {
                    None
                }
            })
            .collect::<Vec<_>>();
        assert_eq!(ids, [76, 79]);
    }
    let (set, id) = ProtoSet::ALL
        .into_iter()
        .find_map(|set| {
            set.message_table()
                .iter()
                .find(|description| description.association == MessageAssociation::Ambiguous)
                .map(|description| (set, description.message_id))
        })
        .ok_or("missing ambiguity fixture")?;
    let body = packet(&[(id.0, &[])])?;
    let mut reader = AuditReader::new(
        FrameReader::new(Cursor::new(recording(&body, 7)))?,
        set,
        AuditOptions::default(),
    )?;
    reader.next_batch()?.ok_or("missing preamble")?;
    let batch = reader.next_batch()?.ok_or("missing packet")?;
    assert!(
        batch
            .regions()
            .iter()
            .any(|region| region.range_bits.is_empty()
                && region.status
                    == AuditStatus::Unqualified(AuditUnqualifiedReason::AmbiguousAssociation))
    );
    Ok(())
}

#[test]
fn wrong_resolver_bindings_are_diagnosed_and_input_errors_poison_reads() -> TestResult {
    let body = packet(&[(4, &[8, 1])])?;
    let mut reader = AuditReader::with_resolver(
        FrameReader::new(Cursor::new(recording(&body, 7)))?,
        ProtoSet::ALL[0],
        AuditOptions::default(),
        wrong_binding,
    )?;
    reader.next_batch()?.ok_or("missing preamble")?;
    let batch = reader.next_batch()?.ok_or("missing packet")?;
    assert!(
        batch
            .diagnostics()
            .iter()
            .any(|diagnostic| diagnostic.kind == AuditDiagnosticKind::AssociationMismatch)
    );
    let mut demo = DemoWriter::new();
    demo.bytes(&[7, 1, 10, 0]);
    let mut reader = AuditReader::new(
        FrameReader::new(Cursor::new(demo.into_bytes()))?,
        ProtoSet::ALL[0],
        AuditOptions::default(),
    )?;
    reader.next_batch()?.ok_or("missing preamble")?;
    assert!(matches!(
        reader.next_batch(),
        Err(AuditReadError::Container(_))
    ));
    assert!(matches!(
        reader.next_batch(),
        Err(AuditReadError::AfterError)
    ));
    Ok(())
}

#[test]
fn an_audit_must_start_at_the_first_frame() -> TestResult {
    let bytes = recording(&packet(&[])?, 7);
    let mut frames = FrameReader::new(Cursor::new(&bytes))?;
    frames.next_frame()?.ok_or("missing packet")?;
    frames.read_body()?;
    let offset_bytes = frames.offset_bytes();
    assert!(matches!(
        AuditReader::new(frames, ProtoSet::ALL[0], AuditOptions::default()),
        Err(AuditReadError::InvalidStart {
            expected_offset_bytes: PREAMBLE_SIZE_BYTES,
            offset_bytes: found,
        }) if found == offset_bytes
    ));
    Ok(())
}

#[test]
fn a_frame_that_does_not_follow_the_previous_one_is_an_offset_mismatch() -> TestResult {
    let bytes = recording(&packet(&[])?, 7);
    let mut reader = AuditReader::new(
        FrameReader::new(Cursor::new(&bytes))?,
        ProtoSet::ALL[0],
        AuditOptions::default(),
    )?;
    reader.next_batch()?.ok_or("missing preamble")?;
    reader.next_offset_bytes += 1;
    assert!(matches!(
        reader.next_batch(),
        Err(AuditReadError::FrameOffsetMismatch {
            expected_offset_bytes,
            offset_bytes: PREAMBLE_SIZE_BYTES,
        }) if expected_offset_bytes == PREAMBLE_SIZE_BYTES + 1
    ));
    Ok(())
}
