#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::sync::Arc;

use soular_bitstream::{BITS_PER_BYTE, BitReader};
use soular_demo::entities::{Entities, ServerSettings};
use soular_demo::frames::{CommandKind, Frame};
use soular_demo::ids::{MessageId, Tick};
use soular_demo::protos::{
    CDemoFullPacket, MessageFields, PACKET_ENTITIES_MESSAGE_ID, ProtoSet, SERVER_INFO_MESSAGE_ID,
    decode,
};
use soular_demo::tables::{
    InstanceBaselineRow, InstanceBaselineRowChange, StringTableMessage, StringTableSnapshot,
    StringTables,
};

use soular_demo::decode_server_info;
use soular_demo::entities::entities_from_schema_frames;
use soular_demo::messages::PacketMessageReader;

use super::entity::{BaselineOrigins, EntityAudit};
use super::reader::{AuditMessageDisposition, AuditOptions, resolve_message};
use super::snapshot::snapshot_sources;
use super::string_table::{StringTableAudit, TableOrigins};
use super::wire::{ByteField, ByteFieldKind, bits, derived_buffer, to_u64, trace_protobuf};
use super::{
    AuditBufferId, AuditBufferKind, AuditDiagnostic, AuditDiagnosticKind, AuditError, AuditLedger,
    AuditLimitKind, AuditRegion, AuditRegionKind, AuditSourceRange, AuditStatus, AuditTransform,
    AuditUnqualifiedReason,
};

pub(super) struct TraceState {
    context: TraceContext,
    main: Branch,
    signon: Option<(StringTables, TableOrigins, Option<ServerSettings>)>,
    snapshots: Option<Branch>,
}

impl TraceState {
    pub(super) fn new(proto_set: ProtoSet, options: &AuditOptions) -> Self {
        Self {
            context: TraceContext {
                proto_set,
                options: options.clone(),
                schema: SchemaInputs::default(),
                #[cfg(test)]
                resolver: None,
            },
            main: Branch::new(proto_set, options),
            signon: None,
            snapshots: None,
        }
    }

    #[cfg(test)]
    pub(super) fn set_resolver(&mut self, resolver: MessageResolver) {
        self.context.resolver = Some(resolver);
    }

    pub(super) fn frame(
        &mut self,
        ledger: &mut AuditLedger,
        buffer: AuditBufferId,
        frame: Frame,
        body: &[u8],
    ) -> Result<(), AuditError> {
        let Some(name) = frame.kind.message_type_name() else {
            diagnostic(ledger, buffer, AuditDiagnosticKind::UnknownFrame)?;
            return payload(ledger, buffer, body.len(), AuditStatus::Unknown);
        };
        let fields = self.context.protobuf(ledger, buffer, body, name)?;
        if frame.kind == CommandKind::SendTables {
            self.context.schema.send_tables = Some(body.to_vec());
            self.context.schema.changed()?;
        }
        if frame.kind == CommandKind::ClassInfo {
            self.context.schema.class_info = Some(body.to_vec());
            self.context.schema.changed()?;
        }
        self.context.embedded(ledger, body, &fields, 0)?;
        match frame.kind {
            CommandKind::Packet | CommandKind::SignonPacket => {
                if self.signon.is_none() && matches!(frame.tick, Tick::Game(_)) {
                    self.signon = Some((
                        self.main.tables.clone(),
                        self.main.origins.clone(),
                        self.main.settings.clone(),
                    ));
                }
                self.context
                    .frame_packet(ledger, body, &fields, &mut self.main, frame.tick)?;
            }
            CommandKind::FullPacket => {
                self.full_packet(ledger, buffer, body, &fields, frame.tick)?;
            }
            CommandKind::Stop
            | CommandKind::FileHeader
            | CommandKind::FileInfo
            | CommandKind::SyncTick
            | CommandKind::SendTables
            | CommandKind::ClassInfo
            | CommandKind::StringTables
            | CommandKind::ConsoleCommand
            | CommandKind::CustomData
            | CommandKind::CustomDataCallbacks
            | CommandKind::UserCommand
            | CommandKind::SaveGame
            | CommandKind::SpawnGroups
            | CommandKind::AnimationData
            | CommandKind::AnimationHeader
            | CommandKind::Recovery
            | CommandKind::Unknown(_) => {}
        }
        Ok(())
    }

    fn full_packet(
        &mut self,
        ledger: &mut AuditLedger,
        buffer: AuditBufferId,
        body: &[u8],
        fields: &[ByteField],
        tick: Tick,
    ) -> Result<(), AuditError> {
        let mut branch = self.snapshots.take().unwrap_or_else(|| {
            let mut branch = Branch::new(self.context.proto_set, &self.context.options);
            if let Some((tables, origins, settings)) = &self.signon {
                branch.tables = tables.clone();
                branch.origins = origins.clone();
                branch.settings.clone_from(settings);
            } else {
                branch.settings.clone_from(&self.main.settings);
            }
            branch
        });
        let context = &self.context;
        let result = (|| {
            let Ok(message) = decode::<CDemoFullPacket>(body) else {
                return Ok(());
            };
            if let Some(tables) = message.string_table {
                let snapshot = StringTableSnapshot::from(tables);
                let sources =
                    snapshot_sources(context.proto_set, ledger.limits(), buffer, body, fields)?;
                let was_applied = StringTableAudit {
                    ledger,
                    root: buffer,
                    bytes_fields: fields,
                    origins: &mut branch.origins,
                }
                .restore(&mut branch.tables, &snapshot, &sources)?;
                branch.is_usable &= was_applied;
            }
            branch.entities = None;
            branch.baselines.decoded.clear();
            context.frame_packet(ledger, body, fields, &mut branch, tick)
        })();
        self.snapshots = Some(branch);
        result
    }
}

#[cfg(test)]
pub(super) type MessageResolver = fn(ProtoSet, MessageId) -> AuditMessageDisposition;

struct TraceContext {
    proto_set: ProtoSet,
    options: AuditOptions,
    schema: SchemaInputs,
    #[cfg(test)]
    resolver: Option<MessageResolver>,
}

impl TraceContext {
    fn resolve(&self, message_id: MessageId) -> AuditMessageDisposition {
        #[cfg(test)]
        if let Some(resolver) = self.resolver {
            return resolver(self.proto_set, message_id);
        }
        resolve_message(self.proto_set, message_id)
    }

    fn protobuf(
        &self,
        ledger: &mut AuditLedger,
        buffer: AuditBufferId,
        body: &[u8],
        name: &str,
    ) -> Result<Vec<ByteField>, AuditError> {
        let Some(message) = self.proto_set.message_type(name) else {
            diagnostic(ledger, buffer, AuditDiagnosticKind::MissingLayout)?;
            payload(ledger, buffer, body.len(), AuditStatus::Unsupported)?;
            return Ok(Vec::new());
        };
        if message.decode(body).is_err() {
            diagnostic(ledger, buffer, AuditDiagnosticKind::ProtobufRejected)?;
        }
        trace_wire(ledger, buffer, body, message.layout)
    }

    fn frame_packet(
        &self,
        ledger: &mut AuditLedger,
        body: &[u8],
        fields: &[ByteField],
        branch: &mut Branch,
        tick: Tick,
    ) -> Result<(), AuditError> {
        if let Some(field) = fields.iter().rev().find(|field| {
            field.kind == ByteFieldKind::Bytes
                && field.message_name == "CDemoPacket"
                && field.field_name == "data"
        }) {
            self.packet(
                ledger,
                field,
                &body[field.root_range_bytes.clone()],
                branch,
                tick,
            )?;
        }
        Ok(())
    }

    fn packet(
        &self,
        ledger: &mut AuditLedger,
        field: &ByteField,
        bytes: &[u8],
        branch: &mut Branch,
        tick: Tick,
    ) -> Result<(), AuditError> {
        let buffer = derived_buffer(
            ledger,
            AuditBufferKind::PacketMessages,
            bits(bytes.len())?,
            field.source.clone(),
            AuditTransform::Direct,
        )?;
        let mut reader = PacketMessageReader::new(bytes, tick);
        let mut body = Vec::new();
        loop {
            let start_bits = reader.position_bits();
            let message_id = match reader.next_message() {
                Ok(Some(message)) => {
                    body.clear();
                    body.extend_from_slice(message.body);
                    message.message_id
                }
                Ok(None) => break,
                Err(_) => {
                    return Err(AuditError::InvalidPacket {
                        buffer,
                        position_bits: start_bits,
                    });
                }
            };
            let end_bits = reader.position_bits();
            let body_start_bits = end_bits - body.len() * BITS_PER_BYTE;
            ledger.add_region(AuditRegion {
                buffer,
                range_bits: to_u64(start_bits)?..to_u64(body_start_bits)?,
                kind: AuditRegionKind::PacketHeader { message_id },
                status: AuditStatus::Interpreted,
            })?;
            ledger.add_region(AuditRegion {
                buffer,
                range_bits: to_u64(body_start_bits)?..to_u64(end_bits)?,
                kind: AuditRegionKind::PacketBody { message_id },
                status: AuditStatus::Opaque,
            })?;
            let source =
                ledger.source_range(buffer, to_u64(body_start_bits)?..to_u64(end_bits)?)?;
            self.network(
                ledger,
                &body,
                source,
                branch,
                MessageContext { tick, message_id },
            )?;
        }
        ledger.add_region(AuditRegion {
            buffer,
            range_bits: to_u64(reader.position_bits())?..bits(bytes.len())?,
            kind: AuditRegionKind::Residual,
            status: AuditStatus::Unqualified(AuditUnqualifiedReason::PacketResidual),
        })?;
        Ok(())
    }

    fn network(
        &self,
        ledger: &mut AuditLedger,
        body: &[u8],
        source: AuditSourceRange,
        branch: &mut Branch,
        context: MessageContext,
    ) -> Result<(), AuditError> {
        let id = context.message_id;
        let disposition = self.resolve(id);
        let kind = match disposition {
            AuditMessageDisposition::Protobuf(layout) => AuditBufferKind::NetworkMessage {
                message_id: id,
                message_name: Some(layout.name),
            },
            AuditMessageDisposition::Classified(_) => AuditBufferKind::NetworkMessage {
                message_id: id,
                message_name: None,
            },
        };
        let transform = if source.range_bits.start.is_multiple_of(8) {
            AuditTransform::Direct
        } else {
            AuditTransform::BitCopy
        };
        let buffer = derived_buffer(ledger, kind, bits(body.len())?, source, transform)?;
        let layout = match disposition {
            AuditMessageDisposition::Protobuf(layout) => layout,
            AuditMessageDisposition::Classified(
                AuditStatus::Interpreted | AuditStatus::Delegated,
            ) => return Err(AuditError::InvalidDisposition),
            AuditMessageDisposition::Classified(status) => {
                return payload(ledger, buffer, body.len(), status);
            }
        };
        match self.proto_set.decode_message(id, body) {
            Some(Ok(message)) if message.layout().name == layout.name => {}
            Some(Ok(_)) => diagnostic(ledger, buffer, AuditDiagnosticKind::AssociationMismatch)?,
            Some(Err(_)) => diagnostic(ledger, buffer, AuditDiagnosticKind::ProtobufRejected)?,
            None => diagnostic(ledger, buffer, AuditDiagnosticKind::UnknownMessage)?,
        }
        let fields = trace_wire(ledger, buffer, body, layout)?;
        self.effects(
            ledger,
            MessageBody {
                root: buffer,
                body,
                fields: &fields,
            },
            branch,
            context,
        )?;
        self.embedded(ledger, body, &fields, 0)
    }

    fn effects(
        &self,
        ledger: &mut AuditLedger,
        message: MessageBody<'_>,
        branch: &mut Branch,
        context: MessageContext,
    ) -> Result<(), AuditError> {
        let MessageContext {
            tick,
            message_id: id,
        } = context;
        let MessageBody { root, body, fields } = message;
        if id == SERVER_INFO_MESSAGE_ID {
            if let Ok(decoded) = decode_server_info(self.proto_set, tick, body) {
                branch.settings = Some(decoded.settings);
            } else {
                branch.is_usable = false;
                diagnostic(ledger, root, AuditDiagnosticKind::ServerInfoRejected)?;
            }
        }
        if let Some(message) = StringTableMessage::from_message_id(id) {
            let was_applied = StringTableAudit {
                ledger,
                root,
                bytes_fields: fields,
                origins: &mut branch.origins,
            }
            .apply(&mut branch.tables, message, body)?;
            if was_applied {
                branch.update_baselines();
            } else {
                branch.is_usable = false;
            }
        }
        if id == PACKET_ENTITIES_MESSAGE_ID {
            if !branch.is_usable {
                diagnostic(ledger, root, AuditDiagnosticKind::StateUnusable)?;
                return Self::unavailable_entities(ledger, fields, body);
            }
            if self.prepare_entities(branch, tick).is_err() {
                diagnostic(ledger, root, AuditDiagnosticKind::SchemaUnbuildable)?;
                return Self::unavailable_entities(ledger, fields, body);
            }
            if let Some(entities) = &mut branch.entities {
                let was_applied = EntityAudit {
                    ledger,
                    root,
                    bytes_fields: fields,
                    origins: &mut branch.baselines,
                }
                .apply(entities, body)?;
                branch.is_usable &= was_applied;
            }
        }
        Ok(())
    }

    fn prepare_entities(
        &self,
        branch: &mut Branch,
        tick: Tick,
    ) -> Result<(), soular_demo::DemoError> {
        if branch.entities.is_some() && branch.schema_epoch == self.schema.epoch {
            return Ok(());
        }
        let entities = entities_from_schema_frames(
            &self.options.entities,
            self.schema.send_tables.as_deref(),
            self.schema.class_info.as_deref(),
            branch.settings.as_ref(),
            &branch.tables,
            tick,
        )?;
        branch.baselines.decoded.clear();
        branch.reset_baseline_origins();
        branch.entities = Some(entities);
        branch.schema_epoch = self.schema.epoch;
        Ok(())
    }

    fn unavailable_entities(
        ledger: &mut AuditLedger,
        fields: &[ByteField],
        body: &[u8],
    ) -> Result<(), AuditError> {
        for field in fields.iter().filter(|field| {
            field.message_name == "CSVCMsg_PacketEntities"
                && matches!(field.field_name, "entity_data" | "serialized_entities")
        }) {
            let bytes = &body[field.root_range_bytes.clone()];
            let buffer = derived_buffer(
                ledger,
                if field.field_name == "entity_data" {
                    AuditBufferKind::EntityData
                } else {
                    AuditBufferKind::EntityPayloadSizes
                },
                bits(bytes.len())?,
                field.source.clone(),
                AuditTransform::Direct,
            )?;
            payload(
                ledger,
                buffer,
                bytes.len(),
                AuditStatus::Unqualified(AuditUnqualifiedReason::MissingState),
            )?;
        }
        Ok(())
    }

    fn embedded(
        &self,
        ledger: &mut AuditLedger,
        body: &[u8],
        fields: &[ByteField],
        depth: usize,
    ) -> Result<(), AuditError> {
        if depth > ledger.limits().max_depth {
            return Err(AuditError::LimitExceeded {
                kind: AuditLimitKind::Depth,
                value: depth,
                limit: ledger.limits().max_depth,
            });
        }
        let mut selected = BTreeMap::new();
        for field in fields
            .iter()
            .filter(|field| field.kind == ByteFieldKind::Bytes)
        {
            selected.insert((field.source.buffer, field.field_number), field);
        }
        for field in selected.values() {
            let target = match (field.message_name, field.field_name) {
                ("CMsgServerUserCmd", "data") => Some("CCitadelUserCmdPB"),
                ("CCitadelUserMsg_PostMatchDetails", "match_details") => {
                    Some("CMsgMatchMetaDataContents")
                }
                ("CDemoSendTables", "data") => {
                    self.length_delimited(
                        ledger,
                        field,
                        &body[field.root_range_bytes.clone()],
                        "CSVCMsg_FlattenedSerializer",
                    )?;
                    None
                }
                _ => None,
            };
            if let Some(name) = target {
                let bytes = &body[field.root_range_bytes.clone()];
                let buffer = derived_buffer(
                    ledger,
                    AuditBufferKind::Protobuf { message_name: name },
                    bits(bytes.len())?,
                    field.source.clone(),
                    AuditTransform::Direct,
                )?;
                let fields = self.protobuf(ledger, buffer, bytes, name)?;
                self.embedded(ledger, bytes, &fields, depth + 1)?;
            }
        }
        Ok(())
    }

    fn length_delimited(
        &self,
        ledger: &mut AuditLedger,
        field: &ByteField,
        bytes: &[u8],
        name: &'static str,
    ) -> Result<(), AuditError> {
        let buffer = derived_buffer(
            ledger,
            AuditBufferKind::Opaque,
            bits(bytes.len())?,
            field.source.clone(),
            AuditTransform::Direct,
        )?;
        let mut reader = BitReader::new(bytes);
        let Some(size_bytes) = reader
            .read_uvarint64()
            .ok()
            .and_then(|value| usize::try_from(value).ok())
        else {
            diagnostic(ledger, buffer, AuditDiagnosticKind::ProtobufRejected)?;
            return payload(
                ledger,
                buffer,
                bytes.len(),
                AuditStatus::Unqualified(AuditUnqualifiedReason::DecoderError),
            );
        };
        let start_bytes = reader.position_bits() / BITS_PER_BYTE;
        let Some(end_bytes) = start_bytes
            .checked_add(size_bytes)
            .filter(|end| *end <= bytes.len())
        else {
            diagnostic(ledger, buffer, AuditDiagnosticKind::ProtobufRejected)?;
            return payload(
                ledger,
                buffer,
                bytes.len(),
                AuditStatus::Unqualified(AuditUnqualifiedReason::DecoderError),
            );
        };
        ledger.add_region(AuditRegion {
            buffer,
            range_bits: 0..bits(start_bytes)?,
            kind: AuditRegionKind::Payload,
            status: AuditStatus::Interpreted,
        })?;
        ledger.add_region(AuditRegion {
            buffer,
            range_bits: bits(start_bytes)?..bits(end_bytes)?,
            kind: AuditRegionKind::Payload,
            status: AuditStatus::Delegated,
        })?;
        if end_bytes < bytes.len() {
            ledger.add_region(AuditRegion {
                buffer,
                range_bits: bits(end_bytes)?..bits(bytes.len())?,
                kind: AuditRegionKind::Residual,
                status: AuditStatus::Unqualified(AuditUnqualifiedReason::Residual),
            })?;
            diagnostic(ledger, buffer, AuditDiagnosticKind::UnclassifiedSuffix)?;
        }
        let source = ledger.source_range(buffer, bits(start_bytes)?..bits(end_bytes)?)?;
        let child = derived_buffer(
            ledger,
            AuditBufferKind::Protobuf { message_name: name },
            bits(size_bytes)?,
            source,
            AuditTransform::Direct,
        )?;
        self.protobuf(ledger, child, &bytes[start_bytes..end_bytes], name)?;
        Ok(())
    }
}

#[derive(Clone, Copy)]
struct MessageContext {
    tick: Tick,
    message_id: MessageId,
}

#[derive(Clone, Copy)]
struct MessageBody<'body> {
    root: AuditBufferId,
    body: &'body [u8],
    fields: &'body [ByteField],
}

struct Branch {
    tables: StringTables,
    origins: TableOrigins,
    entities: Option<Entities>,
    baselines: BaselineOrigins,
    settings: Option<ServerSettings>,
    schema_epoch: u64,
    is_usable: bool,
}

impl Branch {
    fn new(proto_set: ProtoSet, options: &AuditOptions) -> Self {
        Self {
            tables: StringTables::with_limits(proto_set, options.string_tables),
            origins: TableOrigins::default(),
            entities: None,
            baselines: BaselineOrigins::new(),
            settings: None,
            schema_epoch: 0,
            is_usable: true,
        }
    }

    fn update_baselines(&mut self) {
        for InstanceBaselineRowChange {
            class_id,
            table_id,
            row_index,
            value: baseline,
        } in self
            .tables
            .instance_baseline_row_changes(self.tables.changes())
        {
            if let Some(entities) = &mut self.entities {
                entities.set_instance_baseline(class_id, baseline.map(Arc::from));
            }
            self.baselines.decoded.remove(&class_id);
            let origin = baseline
                .and_then(|_| self.origins.rows.get(&(table_id, row_index)))
                .and_then(|origin| origin.value.clone());
            if let Some(origin) = origin {
                self.baselines.encoded.insert(class_id, origin);
            } else {
                self.baselines.encoded.remove(&class_id);
            }
        }
    }

    fn reset_baseline_origins(&mut self) {
        self.baselines.encoded.clear();
        for InstanceBaselineRow {
            class_id,
            table_id,
            row_index,
            ..
        } in self.tables.instance_baseline_rows()
        {
            if let Some(origin) = self
                .origins
                .rows
                .get(&(table_id, row_index))
                .and_then(|origin| origin.value.clone())
            {
                self.baselines.encoded.insert(class_id, origin);
            }
        }
    }
}

#[derive(Default)]
struct SchemaInputs {
    send_tables: Option<Vec<u8>>,
    class_info: Option<Vec<u8>>,
    epoch: u64,
}

impl SchemaInputs {
    fn changed(&mut self) -> Result<(), AuditError> {
        self.epoch = self
            .epoch
            .checked_add(1)
            .ok_or(AuditError::CounterOverflow)?;
        Ok(())
    }
}

fn trace_wire(
    ledger: &mut AuditLedger,
    buffer: AuditBufferId,
    body: &[u8],
    layout: &'static soular_demo::protos::MessageLayout,
) -> Result<Vec<ByteField>, AuditError> {
    let checkpoint = ledger.checkpoint();
    match trace_protobuf(ledger, buffer, body, layout) {
        Ok(fields) => Ok(fields),
        Err(AuditError::InvalidProtobuf { .. }) => {
            ledger.rollback(checkpoint)?;
            diagnostic(ledger, buffer, AuditDiagnosticKind::ProtobufRejected)?;
            payload(
                ledger,
                buffer,
                body.len(),
                AuditStatus::Unqualified(AuditUnqualifiedReason::DecoderError),
            )?;
            Ok(Vec::new())
        }
        Err(error) => Err(error),
    }
}

fn diagnostic(
    ledger: &mut AuditLedger,
    buffer: AuditBufferId,
    kind: AuditDiagnosticKind,
) -> Result<(), AuditError> {
    ledger.add_diagnostic(AuditDiagnostic { buffer, kind })
}

fn payload(
    ledger: &mut AuditLedger,
    buffer: AuditBufferId,
    size_bytes: usize,
    status: AuditStatus,
) -> Result<(), AuditError> {
    ledger.add_region(AuditRegion {
        buffer,
        range_bits: 0..bits(size_bytes)?,
        kind: AuditRegionKind::Payload,
        status,
    })
}
