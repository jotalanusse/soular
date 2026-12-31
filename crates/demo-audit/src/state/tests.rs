use prost::Message;
use soular_demo::entities::{Schema, SendTables, SerializerDefinition};
use soular_demo::ids::{ClassId, GameTick};
use soular_demo::protos::{CDemoPacket, CsvcMsgPacketEntities, CsvcMsgServerInfo};
use soular_test_support::field_path_codes::FINISH;
use soular_test_support::{BitWriter, TestResult};

use super::*;
use crate::{AuditBatch, AuditLimits, AuditPhysicalSource};

fn message(payload: Option<&BitWriter>) -> TestResult<Vec<u8>> {
    let mut data = BitWriter::new();
    data.write_ubitvar(5)
        .write_bits(2, 2)
        .write_bits(0, 1)
        .write_bits(42, 17)
        .write_uvarint(0);
    if let Some(payload) = payload {
        data.append_writer(payload);
    }
    Ok(CsvcMsgPacketEntities {
        updated_entries: Some(1),
        legacy_is_delta: Some(true),
        entity_data: Some(data.into_bytes()),
        serialized_entities: Some(vec![u8::try_from(payload.map_or(0, BitWriter::size_bits))?]),
        ..CsvcMsgPacketEntities::default()
    }
    .encode_to_vec())
}

fn apply(
    context: &TraceContext,
    branch: &mut Branch,
    body: &[u8],
    batch_id: u64,
) -> TestResult<AuditBatch> {
    let mut ledger = AuditLedger::new(batch_id, AuditLimits::default());
    let root = ledger.add_buffer(
        AuditBufferKind::FileFragment,
        bits(body.len())?,
        Some(AuditPhysicalSource {
            offset_bytes: batch_id,
            size_bytes: u64::try_from(body.len())?,
        }),
    )?;
    let fields = trace_protobuf(
        &mut ledger,
        root,
        body,
        context
            .proto_set
            .message_type("CSVCMsg_PacketEntities")
            .ok_or("missing entity layout")?
            .layout,
    )?;
    context.effects(
        &mut ledger,
        MessageBody {
            root,
            body,
            fields: &fields,
        },
        branch,
        MessageContext {
            tick: Tick::Game(GameTick(1)),
            message_id: PACKET_ENTITIES_MESSAGE_ID,
        },
    )?;
    Ok(ledger.finish()?)
}

fn continue_server_info(
    context: &TraceContext,
    branch: &mut Branch,
    max_classes: i32,
) -> TestResult<AuditBatch> {
    let proto_set = context.proto_set;
    let continuation = CsvcMsgServerInfo {
        max_classes: Some(max_classes),
        ..CsvcMsgServerInfo::default()
    }
    .encode_to_vec();
    let mut ledger = AuditLedger::new(32, AuditLimits::default());
    let root = ledger.add_buffer(
        AuditBufferKind::FileFragment,
        bits(continuation.len())?,
        Some(AuditPhysicalSource {
            offset_bytes: 32,
            size_bytes: u64::try_from(continuation.len())?,
        }),
    )?;
    let fields = trace_protobuf(
        &mut ledger,
        root,
        &continuation,
        proto_set
            .message_type("CSVCMsg_ServerInfo")
            .ok_or("missing server layout")?
            .layout,
    )?;
    context.effects(
        &mut ledger,
        MessageBody {
            root,
            body: &continuation,
            fields: &fields,
        },
        branch,
        MessageContext {
            tick: Tick::Game(GameTick(2)),
            message_id: SERVER_INFO_MESSAGE_ID,
        },
    )?;
    Ok(ledger.finish()?)
}

#[test]
fn failed_entity_state_makes_later_payloads_explicitly_unqualified() -> TestResult {
    let options = AuditOptions::default();
    let state = TraceState::new(ProtoSet::ALL[0], &options);
    let mut branch = Branch::new(state.context.proto_set, &options);
    let schema = Schema::build(
        SendTables {
            serializers: vec![SerializerDefinition {
                name: "CEmptyAudit".to_owned(),
                version: 0,
                fields: Vec::new(),
            }],
            coordinate_parameters: None,
        },
        vec!["CEmptyAudit".to_owned()],
        ServerSettings {
            class_count: Some(1),
            ..ServerSettings::default()
        },
    )?;
    let mut entities = Entities::new(Arc::new(schema), options.entities)?;
    entities.set_instance_baseline(ClassId(0), Some(Arc::from([1])));
    branch.entities = Some(entities);
    let failed = apply(&state.context, &mut branch, &message(None)?, 16)?;
    assert!(!branch.is_usable);
    assert!(
        failed
            .diagnostics()
            .iter()
            .any(|diagnostic| diagnostic.kind == AuditDiagnosticKind::EntityRejected)
    );
    let mut finish = BitWriter::new();
    finish.write_code(FINISH);
    let later = apply(&state.context, &mut branch, &message(Some(&finish))?, 32)?;
    assert!(
        later
            .diagnostics()
            .iter()
            .any(|diagnostic| diagnostic.kind == AuditDiagnosticKind::StateUnusable)
    );
    let data = later
        .buffers()
        .iter()
        .find(|buffer| buffer.kind == AuditBufferKind::EntityData)
        .ok_or("missing unqualified entity data")?;
    assert!(
        later
            .regions()
            .iter()
            .any(|region| region.buffer == data.key.buffer
                && region.range_bits == (0..data.size_bits)
                && region.status == AuditStatus::Unqualified(AuditUnqualifiedReason::MissingState))
    );
    Ok(())
}

#[test]
fn full_packet_server_settings_remain_in_the_snapshot_branch() -> TestResult {
    let options = AuditOptions::default();
    let proto_set = ProtoSet::ALL[0];
    let mut state = TraceState::new(proto_set, &options);
    state.main.settings = Some(ServerSettings {
        class_count: Some(2),
        ..ServerSettings::default()
    });
    state.signon = Some((
        state.main.tables.clone(),
        state.main.origins.clone(),
        state.main.settings.clone(),
    ));
    let info = CsvcMsgServerInfo {
        max_classes: Some(1024),
        ..CsvcMsgServerInfo::default()
    }
    .encode_to_vec();
    let mut packet = BitWriter::new();
    packet
        .write_ubitvar(SERVER_INFO_MESSAGE_ID.0)
        .write_uvarint(u64::try_from(info.len())?)
        .write_bytes(&info);
    let body = CDemoFullPacket {
        string_table: None,
        packet: Some(CDemoPacket {
            data: Some(packet.into_bytes()),
        }),
    }
    .encode_to_vec();
    let mut ledger = AuditLedger::new(16, AuditLimits::default());
    let root = ledger.add_buffer(
        AuditBufferKind::FileFragment,
        bits(body.len())?,
        Some(AuditPhysicalSource {
            offset_bytes: 16,
            size_bytes: u64::try_from(body.len())?,
        }),
    )?;
    let fields = trace_protobuf(
        &mut ledger,
        root,
        &body,
        proto_set
            .message_type("CDemoFullPacket")
            .ok_or("missing full packet layout")?
            .layout,
    )?;
    state.full_packet(&mut ledger, root, &body, &fields, Tick::Game(GameTick(1)))?;
    assert_eq!(
        state
            .main
            .settings
            .as_ref()
            .ok_or("missing main settings")?
            .class_count,
        Some(2)
    );
    assert_eq!(
        state
            .snapshots
            .as_ref()
            .and_then(|branch| branch.settings.as_ref())
            .ok_or("missing snapshot settings")?
            .class_count,
        Some(1024)
    );
    assert_eq!(ledger.finish()?.diagnostics(), []);
    let continued = continue_server_info(&state.context, &mut state.main, 3)?;
    assert_eq!(
        state
            .main
            .settings
            .as_ref()
            .ok_or("missing continued main settings")?
            .class_count,
        Some(3)
    );
    assert_eq!(
        state
            .snapshots
            .as_ref()
            .and_then(|branch| branch.settings.as_ref())
            .ok_or("missing retained snapshot settings")?
            .class_count,
        Some(1024)
    );
    assert_eq!(continued.diagnostics(), []);
    Ok(())
}

#[test]
fn entity_data_before_the_schema_frames_is_a_schema_diagnostic() -> TestResult {
    let options = AuditOptions::default();
    let state = TraceState::new(ProtoSet::ALL[0], &options);
    let mut branch = Branch::new(state.context.proto_set, &options);
    let batch = apply(&state.context, &mut branch, &message(None)?, 16)?;
    let kinds: Vec<_> = batch
        .diagnostics()
        .iter()
        .map(|diagnostic| diagnostic.kind)
        .collect();
    assert_eq!(kinds, [AuditDiagnosticKind::SchemaUnbuildable]);
    Ok(())
}

#[test]
fn undecodable_server_info_is_its_own_diagnostic() -> TestResult {
    let options = AuditOptions::default();
    let state = TraceState::new(ProtoSet::ALL[0], &options);
    let mut branch = Branch::new(state.context.proto_set, &options);
    let body = [0xff];
    let mut ledger = AuditLedger::new(16, AuditLimits::default());
    let root = ledger.add_buffer(
        AuditBufferKind::FileFragment,
        bits(body.len())?,
        Some(AuditPhysicalSource {
            offset_bytes: 16,
            size_bytes: 1,
        }),
    )?;
    payload(&mut ledger, root, body.len(), AuditStatus::Opaque)?;
    state.context.effects(
        &mut ledger,
        MessageBody {
            root,
            body: &body,
            fields: &[],
        },
        &mut branch,
        MessageContext {
            tick: Tick::Game(GameTick(1)),
            message_id: SERVER_INFO_MESSAGE_ID,
        },
    )?;
    assert!(!branch.is_usable);
    let kinds: Vec<_> = ledger
        .finish()?
        .diagnostics()
        .iter()
        .map(|diagnostic| diagnostic.kind)
        .collect();
    assert_eq!(kinds, [AuditDiagnosticKind::ServerInfoRejected]);
    Ok(())
}
