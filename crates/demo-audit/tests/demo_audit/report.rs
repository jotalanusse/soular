use std::collections::BTreeMap;

use serde::Serialize;
use soular_corpus::CorpusDemo;
use soular_demo::ids::{ClassId, GameVersion, MatchId, Sha256};
use soular_demo_audit::{
    AuditBatch, AuditBufferKind, AuditRegion, AuditRegionKind, AuditStatus, AuditValueKind,
};
use soular_test_support::{QualificationComponent, TestResult, write_qualification_report};

use super::commitment::Commitment;

const MAX_INVENTORY_ITEMS: usize = 1 << 20;

#[derive(Serialize)]
pub(super) struct DemoEvidence {
    pub match_id: MatchId,
    pub game_version: GameVersion,
    pub manifest_source_sha256: Sha256,
    pub descriptor_sha256: Sha256,
    pub message_catalog_sha256: Sha256,
    pub source_size_bytes: u64,
    pub batch_count: u64,
    pub region_count: u64,
    pub metadata_sha256: Option<Sha256>,
    pub buffers_by_format: BTreeMap<String, Tally>,
    pub regions_by_status: BTreeMap<&'static str, Tally>,
    pub regions_by_kind: BTreeMap<&'static str, Tally>,
    pub regions_by_format: BTreeMap<String, BTreeMap<&'static str, Tally>>,
    pub transforms: BTreeMap<&'static str, Tally>,
    pub references: BTreeMap<&'static str, ReferenceEvidence>,
    pub diagnostics: BTreeMap<String, u64>,
    pub protobuf_fields: Vec<ProtobufEvidence>,
    pub entity_fields: Vec<EntityEvidence>,
    pub excluded_network_bodies: Vec<Exclusion>,
    #[serde(skip)]
    protobuf_index: BTreeMap<&'static str, BTreeMap<u32, usize>>,
    #[serde(skip)]
    entity_index: BTreeMap<ClassId, BTreeMap<Vec<u16>, usize>>,
    #[serde(skip)]
    commitment: Commitment,
}

impl DemoEvidence {
    pub(super) fn new(recording: &CorpusDemo, proto_set: soular_demo::protos::ProtoSet) -> Self {
        Self {
            match_id: recording.manifest_entry.match_id,
            game_version: recording.manifest_entry.game_version,
            manifest_source_sha256: recording.manifest_entry.sha256,
            descriptor_sha256: proto_set.sha256(),
            message_catalog_sha256: proto_set.message_catalog_sha256(),
            source_size_bytes: recording.manifest_entry.size_bytes,
            batch_count: 0,
            region_count: 0,
            metadata_sha256: None,
            buffers_by_format: BTreeMap::new(),
            regions_by_status: BTreeMap::new(),
            regions_by_kind: BTreeMap::new(),
            regions_by_format: BTreeMap::new(),
            transforms: BTreeMap::new(),
            references: BTreeMap::new(),
            diagnostics: BTreeMap::new(),
            protobuf_fields: Vec::new(),
            entity_fields: Vec::new(),
            excluded_network_bodies: Vec::new(),
            protobuf_index: BTreeMap::new(),
            entity_index: BTreeMap::new(),
            commitment: Commitment::default(),
        }
    }

    pub(super) fn observe(&mut self, batch: &AuditBatch) -> TestResult {
        self.commitment.batch(batch);
        self.batch_count += 1;
        self.region_count += u64::try_from(batch.regions().len())?;
        let formats = batch
            .buffers()
            .iter()
            .map(|buffer| buffer_format(buffer.kind))
            .collect::<Vec<_>>();
        for (buffer, format) in batch.buffers().iter().zip(&formats) {
            self.buffers_by_format
                .entry(format.clone())
                .or_default()
                .add(buffer.size_bits);
            self.regions_by_format.entry(format.clone()).or_default();
        }
        for region in batch.regions() {
            let size_bits = region.range_bits.end - region.range_bits.start;
            self.regions_by_status
                .entry(region.status.as_str())
                .or_default()
                .add(size_bits);
            self.regions_by_kind
                .entry(region.kind.as_str())
                .or_default()
                .add(size_bits);
            self.regions_by_format
                .get_mut(formats[region.buffer.0].as_str())
                .ok_or("missing buffer format")?
                .entry(region.status.as_str())
                .or_default()
                .add(size_bits);
            self.field(region)?;
            self.exclusion(batch, region)?;
        }
        for link in batch.source_links() {
            self.transforms
                .entry(link.transform.as_str())
                .or_default()
                .add(link.target_range_bits.end - link.target_range_bits.start);
        }
        for reference in batch.references() {
            let evidence = self.references.entry(reference.kind.as_str()).or_default();
            evidence.references += 1;
            if let Some(source) = &reference.source {
                evidence.source_present += 1;
                evidence.source_bits += source.range_bits.end - source.range_bits.start;
            } else {
                evidence.source_absent += 1;
            }
        }
        for diagnostic in batch.diagnostics() {
            *self
                .diagnostics
                .entry(format!("{:?}", diagnostic.kind))
                .or_default() += 1;
        }
        Ok(())
    }

    pub(super) fn finish(mut self) -> Self {
        self.metadata_sha256 = Some(std::mem::take(&mut self.commitment).finish());
        self
    }

    fn field(&mut self, region: &AuditRegion) -> TestResult {
        match &region.kind {
            AuditRegionKind::ProtobufField {
                message_name,
                number,
            }
            | AuditRegionKind::ProtobufFieldHeader {
                message_name,
                number,
            }
            | AuditRegionKind::ProtobufGroupEnd {
                message_name,
                number,
            } => {
                let indices = self.protobuf_index.entry(message_name).or_default();
                let index = if let Some(&index) = indices.get(number) {
                    index
                } else {
                    check_limit(self.protobuf_fields.len())?;
                    let index = self.protobuf_fields.len();
                    indices.insert(*number, index);
                    self.protobuf_fields.push(ProtobufEvidence {
                        message_type: message_name,
                        field_number: *number,
                        ..ProtobufEvidence::default()
                    });
                    index
                };
                self.protobuf_fields[index].observe(region);
            }
            AuditRegionKind::EntityValue {
                class_id,
                field_path,
                ..
            } => {
                let paths = self.entity_index.entry(*class_id).or_default();
                let index = if let Some(&index) = paths.get(field_path.as_slice()) {
                    index
                } else {
                    check_limit(self.entity_fields.len())?;
                    let index = self.entity_fields.len();
                    paths.insert(field_path.clone(), index);
                    self.entity_fields.push(EntityEvidence {
                        class_id: class_id.0,
                        field_path: field_path.clone(),
                        ..EntityEvidence::default()
                    });
                    index
                };
                self.entity_fields[index].observe(region);
            }
            AuditRegionKind::Preamble
            | AuditRegionKind::FrameHeader
            | AuditRegionKind::EncodedFrameBody
            | AuditRegionKind::PacketHeader { .. }
            | AuditRegionKind::PacketBody { .. }
            | AuditRegionKind::EntityHeader { .. }
            | AuditRegionKind::EntityPayloadSize { .. }
            | AuditRegionKind::EntityFieldPaths { .. }
            | AuditRegionKind::StringTableHeader { .. }
            | AuditRegionKind::StringTableKey { .. }
            | AuditRegionKind::StringTableValue { .. }
            | AuditRegionKind::Alignment
            | AuditRegionKind::Residual
            | AuditRegionKind::Payload => {}
        }
        Ok(())
    }

    fn exclusion(&mut self, batch: &AuditBatch, region: &AuditRegion) -> TestResult {
        if !matches!(region.kind, AuditRegionKind::Payload)
            || matches!(
                region.status,
                AuditStatus::Interpreted | AuditStatus::Delegated
            )
        {
            return Ok(());
        }
        let buffer = &batch.buffers()[region.buffer.0];
        if let AuditBufferKind::NetworkMessage { message_id, .. } = buffer.kind {
            check_limit(self.excluded_network_bodies.len())?;
            self.excluded_network_bodies.push(Exclusion {
                batch_id: batch.batch_id(),
                local_buffer_id: region.buffer.0,
                message_id: message_id.0,
                status: region.status.as_str(),
                buffer_size_bits: buffer.size_bits,
                start_bits: region.range_bits.start,
                end_bits: region.range_bits.end,
            });
        }
        Ok(())
    }
}

#[derive(Default, Serialize)]
pub(super) struct ReferenceEvidence {
    references: u64,
    source_present: u64,
    source_absent: u64,
    source_bits: u64,
}

#[derive(Default, Serialize)]
pub(super) struct Tally {
    pub spans: u64,
    pub bits: u64,
}

impl Tally {
    fn add(&mut self, size_bits: u64) {
        self.spans += 1;
        self.bits += size_bits;
    }
}

#[derive(Default, Serialize)]
pub(super) struct ProtobufEvidence {
    message_type: &'static str,
    field_number: u32,
    wire_occurrences: u64,
    header_spans: u64,
    group_end_spans: u64,
    regions_by_status: BTreeMap<&'static str, Tally>,
}

impl ProtobufEvidence {
    fn observe(&mut self, region: &AuditRegion) {
        if matches!(region.kind, AuditRegionKind::ProtobufField { .. }) {
            self.wire_occurrences += 1;
        }
        if matches!(region.kind, AuditRegionKind::ProtobufFieldHeader { .. }) {
            self.header_spans += 1;
        }
        if matches!(region.kind, AuditRegionKind::ProtobufGroupEnd { .. }) {
            self.group_end_spans += 1;
        }
        self.regions_by_status
            .entry(region.status.as_str())
            .or_default()
            .add(region.range_bits.end - region.range_bits.start);
    }
}

#[derive(Default, Serialize)]
pub(super) struct EntityEvidence {
    class_id: u32,
    field_path: Vec<u16>,
    observed: Tally,
    value_kinds: BTreeMap<&'static str, u64>,
    float_vector_components: BTreeMap<usize, u64>,
    negative_zero_components: u64,
    nonfinite_components: u64,
    presence_selectors: BTreeMap<u64, u64>,
    statuses: BTreeMap<&'static str, u64>,
}

impl EntityEvidence {
    fn observe(&mut self, region: &AuditRegion) {
        let AuditRegionKind::EntityValue {
            value_kind,
            negative_zero_components,
            nonfinite_components,
            presence_selector,
            ..
        } = region.kind
        else {
            return;
        };
        self.observed
            .add(region.range_bits.end - region.range_bits.start);
        *self.value_kinds.entry(value_kind.as_str()).or_default() += 1;
        *self.statuses.entry(region.status.as_str()).or_default() += 1;
        if let AuditValueKind::Floats32 { component_count } = value_kind {
            *self
                .float_vector_components
                .entry(component_count)
                .or_default() += 1;
        }
        self.negative_zero_components += negative_zero_components as u64;
        self.nonfinite_components += nonfinite_components as u64;
        if let Some(selector) = presence_selector {
            *self.presence_selectors.entry(selector).or_default() += 1;
        }
    }
}

#[derive(Serialize)]
pub(super) struct Exclusion {
    batch_id: u64,
    local_buffer_id: usize,
    message_id: u32,
    status: &'static str,
    buffer_size_bits: u64,
    start_bits: u64,
    end_bits: u64,
}

#[derive(Serialize)]
struct Report {
    schema_version: u32,
    claim: &'static str,
    individual_spans: &'static str,
    commitment_encoding: &'static str,
    replays: Vec<DemoEvidence>,
}

pub(super) fn write(replays: Vec<DemoEvidence>) -> TestResult {
    let report = Report {
        schema_version: 1,
        claim: "observed_syntax_accounting_not_independent_value_checks",
        individual_spans: "complete_in_streaming_api; report_retains_network_exclusions_and_commits_all_records",
        commitment_encoding: "soular-audit-metadata-v1-little-endian-u64; enum_tags_and_interned_static_strings_defined_in_demo_test_audit_commitment",
        replays,
    };
    write_qualification_report(
        QualificationComponent::DemoAudit,
        &serde_json::to_vec(&super::aggregate::aggregate(serde_json::to_value(
            &report,
        )?)?)?,
    )?;
    Ok(())
}

fn check_limit(current: usize) -> TestResult {
    if current >= MAX_INVENTORY_ITEMS {
        return Err("audit qualification inventory exceeded its explicit item bound".into());
    }
    Ok(())
}

fn buffer_format(kind: AuditBufferKind) -> String {
    let name = kind.as_str();
    match kind {
        AuditBufferKind::FrameBody { command } => format!("{name}:{}", command.as_str()),
        AuditBufferKind::Protobuf { message_name } => format!("{name}:{message_name}"),
        AuditBufferKind::NetworkMessage {
            message_id,
            message_name,
        } => format!(
            "{name}:{}:{}",
            message_id.0,
            message_name.unwrap_or("unqualified")
        ),
        AuditBufferKind::InstanceBaseline { class_id } => format!("{name}:{}", class_id.0),
        AuditBufferKind::StringTableEntries { table_id }
        | AuditBufferKind::StringTableKey { table_id, .. }
        | AuditBufferKind::StringTableValue { table_id, .. } => format!("{name}:{}", table_id.0),
        AuditBufferKind::FileFragment
        | AuditBufferKind::PacketMessages
        | AuditBufferKind::EntityData
        | AuditBufferKind::EntityPayloadSizes
        | AuditBufferKind::Opaque => name.to_owned(),
    }
}
