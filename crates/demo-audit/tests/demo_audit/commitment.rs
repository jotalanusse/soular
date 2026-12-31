use std::collections::BTreeMap;
use std::ops::Range;

use soular_demo::ids::{Sha256, Sha256Hasher};
use soular_demo_audit::{
    AuditBaselineOrigin, AuditBatch, AuditBufferKind, AuditDiagnosticKind, AuditReferenceKind,
    AuditRegionKind, AuditSourceRange, AuditStatus, AuditTransform, AuditUnqualifiedReason,
    AuditValueKind,
};

#[derive(Default)]
pub(super) struct Commitment {
    hasher: Sha256Hasher,
    strings: BTreeMap<&'static str, u64>,
}

impl Commitment {
    pub(super) fn batch(&mut self, batch: &AuditBatch) {
        self.byte(1);
        self.word(batch.batch_id());
        for buffer in batch.buffers() {
            self.byte(2);
            self.word(buffer.key.buffer.0 as u64);
            self.word(buffer.key.revision);
            self.word(buffer.size_bits);
            self.buffer_kind(buffer.kind);
            self.byte(u8::from(buffer.physical_source.is_some()));
            if let Some(source) = buffer.physical_source {
                self.word(source.offset_bytes);
                self.word(source.size_bytes);
            }
        }
        for region in batch.regions() {
            self.byte(3);
            self.word(region.buffer.0 as u64);
            self.range(&region.range_bits);
            self.byte(status_code(region.status));
            self.region_kind(&region.kind);
        }
        for link in batch.source_links() {
            self.byte(4);
            self.word(link.buffer.0 as u64);
            self.range(&link.target_range_bits);
            self.source(&link.source);
            self.byte(transform_code(link.transform));
        }
        for reference in batch.references() {
            self.byte(5);
            self.word(reference.consumer.0 as u64);
            self.reference_kind(reference.kind);
            self.byte(u8::from(reference.source.is_some()));
            if let Some(source) = &reference.source {
                self.source(source);
            }
        }
        for diagnostic in batch.diagnostics() {
            self.byte(6);
            self.word(diagnostic.buffer.0 as u64);
            self.byte(diagnostic_code(diagnostic.kind));
        }
        self.byte(7);
    }

    pub(super) fn finish(self) -> Sha256 {
        self.hasher.into_sha256()
    }

    fn buffer_kind(&mut self, kind: AuditBufferKind) {
        match kind {
            AuditBufferKind::FileFragment => self.byte(0),
            AuditBufferKind::FrameBody { command } => {
                self.byte(1);
                self.word(u64::from(command.id()));
            }
            AuditBufferKind::Protobuf { message_name } => {
                self.byte(2);
                self.text(message_name);
            }
            AuditBufferKind::NetworkMessage {
                message_id,
                message_name,
            } => {
                self.byte(3);
                self.word(u64::from(message_id.0));
                self.byte(u8::from(message_name.is_some()));
                if let Some(name) = message_name {
                    self.text(name);
                }
            }
            AuditBufferKind::PacketMessages => self.byte(4),
            AuditBufferKind::EntityData => self.byte(5),
            AuditBufferKind::EntityPayloadSizes => self.byte(6),
            AuditBufferKind::InstanceBaseline { class_id } => {
                self.byte(7);
                self.word(u64::from(class_id.0));
            }
            AuditBufferKind::StringTableEntries { table_id } => {
                self.byte(8);
                self.word(u64::from(table_id.0));
            }
            AuditBufferKind::StringTableKey {
                table_id,
                row_index,
            } => {
                self.byte(9);
                self.word(u64::from(table_id.0));
                self.word(u64::from(row_index.0));
            }
            AuditBufferKind::StringTableValue {
                table_id,
                row_index,
            } => {
                self.byte(10);
                self.word(u64::from(table_id.0));
                self.word(u64::from(row_index.0));
            }
            AuditBufferKind::Opaque => self.byte(11),
        }
    }

    fn region_kind(&mut self, kind: &AuditRegionKind) {
        match kind {
            AuditRegionKind::Preamble => self.byte(0),
            AuditRegionKind::FrameHeader => self.byte(1),
            AuditRegionKind::EncodedFrameBody => self.byte(2),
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
                self.byte(if matches!(kind, AuditRegionKind::ProtobufField { .. }) {
                    3
                } else if matches!(kind, AuditRegionKind::ProtobufFieldHeader { .. }) {
                    4
                } else {
                    5
                });
                self.text(message_name);
                self.word(u64::from(*number));
            }
            AuditRegionKind::PacketHeader { message_id }
            | AuditRegionKind::PacketBody { message_id } => {
                self.byte(if matches!(kind, AuditRegionKind::PacketHeader { .. }) {
                    6
                } else {
                    7
                });
                self.word(u64::from(message_id.0));
            }
            AuditRegionKind::EntityHeader { entity_index }
            | AuditRegionKind::EntityPayloadSize { entity_index } => {
                self.byte(if matches!(kind, AuditRegionKind::EntityHeader { .. }) {
                    8
                } else {
                    9
                });
                self.word(u64::from(entity_index.as_u32()));
            }
            AuditRegionKind::EntityFieldPaths {
                entity_index,
                class_id,
            } => {
                self.byte(10);
                self.word(u64::from(entity_index.as_u32()));
                self.word(u64::from(class_id.0));
            }
            AuditRegionKind::EntityValue { .. } => self.entity_value(kind),
            AuditRegionKind::StringTableHeader {
                table_id,
                row_index,
            }
            | AuditRegionKind::StringTableKey {
                table_id,
                row_index,
            }
            | AuditRegionKind::StringTableValue {
                table_id,
                row_index,
            } => {
                self.byte(
                    if matches!(kind, AuditRegionKind::StringTableHeader { .. }) {
                        12
                    } else if matches!(kind, AuditRegionKind::StringTableKey { .. }) {
                        13
                    } else {
                        14
                    },
                );
                self.word(u64::from(table_id.0));
                self.word(u64::from(row_index.0));
            }
            AuditRegionKind::Alignment => self.byte(15),
            AuditRegionKind::Residual => self.byte(16),
            AuditRegionKind::Payload => self.byte(17),
        }
    }

    fn entity_value(&mut self, kind: &AuditRegionKind) {
        let AuditRegionKind::EntityValue {
            entity_index,
            class_id,
            field_path,
            value_kind,
            negative_zero_components,
            nonfinite_components,
            presence_selector,
        } = kind
        else {
            return;
        };
        self.byte(11);
        self.word(u64::from(entity_index.as_u32()));
        self.word(u64::from(class_id.0));
        self.word(field_path.len() as u64);
        for component in field_path {
            self.word(u64::from(*component));
        }
        self.byte(value_code(*value_kind));
        if let AuditValueKind::Floats32 { component_count } = value_kind {
            self.word(*component_count as u64);
        }
        self.word(*negative_zero_components as u64);
        self.word(*nonfinite_components as u64);
        self.option_word(*presence_selector);
    }

    fn reference_kind(&mut self, kind: AuditReferenceKind) {
        match kind {
            AuditReferenceKind::Baseline {
                entity_index,
                class_id,
                was_cached,
                origin,
            } => {
                self.byte(0);
                self.word(u64::from(entity_index.as_u32()));
                self.word(u64::from(class_id.0));
                self.byte(u8::from(was_cached));
                self.byte(match origin {
                    AuditBaselineOrigin::Encoded => 0,
                    AuditBaselineOrigin::Decoded => 1,
                    AuditBaselineOrigin::Unobserved => 2,
                });
            }
            AuditReferenceKind::StringTableKey {
                table_id,
                row_index,
            }
            | AuditReferenceKind::StringTableValue {
                table_id,
                row_index,
            } => {
                self.byte(
                    if matches!(kind, AuditReferenceKind::StringTableKey { .. }) {
                        1
                    } else {
                        2
                    },
                );
                self.word(u64::from(table_id.0));
                self.word(u64::from(row_index.0));
            }
            AuditReferenceKind::DictionaryKey {
                table_id,
                row_index,
                source_entry_index,
                requested_prefix_size_bytes,
                used_prefix_size_bytes,
            } => {
                self.byte(3);
                self.word(u64::from(table_id.0));
                self.word(u64::from(row_index.0));
                self.option_word(source_entry_index.map(|index| index as u64));
                self.word(requested_prefix_size_bytes as u64);
                self.word(used_prefix_size_bytes as u64);
            }
        }
    }

    fn source(&mut self, source: &AuditSourceRange) {
        self.word(source.buffer.batch_id);
        self.word(source.buffer.buffer.0 as u64);
        self.word(source.buffer.revision);
        self.word(source.buffer_size_bits);
        self.range(&source.range_bits);
    }

    fn range(&mut self, range: &Range<u64>) {
        self.word(range.start);
        self.word(range.end);
    }

    fn option_word(&mut self, value: Option<u64>) {
        self.byte(u8::from(value.is_some()));
        if let Some(value) = value {
            self.word(value);
        }
    }

    fn text(&mut self, text: &'static str) {
        if let Some(&index) = self.strings.get(text) {
            self.word(index);
        } else {
            let index = self.strings.len() as u64;
            self.strings.insert(text, index);
            self.word(index);
            self.word(text.len() as u64);
            self.hasher.update(text.as_bytes());
        }
    }

    fn word(&mut self, value: u64) {
        self.hasher.update(&value.to_le_bytes());
    }
    fn byte(&mut self, value: u8) {
        self.hasher.update(&[value]);
    }
}

fn status_code(status: AuditStatus) -> u8 {
    match status {
        AuditStatus::Interpreted => 0,
        AuditStatus::Delegated => 1,
        AuditStatus::Opaque => 2,
        AuditStatus::Unknown => 3,
        AuditStatus::Filtered => 4,
        AuditStatus::Unsupported => 5,
        AuditStatus::Unqualified(reason) => match reason {
            AuditUnqualifiedReason::PacketResidual => 6,
            AuditUnqualifiedReason::DecoderError => 7,
            AuditUnqualifiedReason::MissingState => 8,
            AuditUnqualifiedReason::MissingOrigin => 9,
            AuditUnqualifiedReason::AmbiguousAssociation => 10,
            AuditUnqualifiedReason::UnresolvedAssociation => 11,
            AuditUnqualifiedReason::Residual => 13,
        },
    }
}

fn transform_code(transform: AuditTransform) -> u8 {
    match transform {
        AuditTransform::Direct => 0,
        AuditTransform::BitCopy => 1,
        AuditTransform::Snappy => 2,
        AuditTransform::Dictionary => 3,
        AuditTransform::PriorState => 4,
        AuditTransform::BitPacking => 5,
    }
}

fn value_code(kind: AuditValueKind) -> u8 {
    match kind {
        AuditValueKind::Bool => 0,
        AuditValueKind::Signed64 => 1,
        AuditValueKind::Unsigned64 => 2,
        AuditValueKind::Float32 => 3,
        AuditValueKind::Floats32 { .. } => 4,
        AuditValueKind::String => 5,
        AuditValueKind::Bytes => 6,
        AuditValueKind::Presence => 7,
        AuditValueKind::ElementCount => 8,
        AuditValueKind::Unavailable => 9,
    }
}

fn diagnostic_code(kind: AuditDiagnosticKind) -> u8 {
    match kind {
        AuditDiagnosticKind::ProtobufRejected => 0,
        AuditDiagnosticKind::EntityRejected => 1,
        AuditDiagnosticKind::StringTableRejected => 2,
        AuditDiagnosticKind::ServerInfoRejected => 3,
        AuditDiagnosticKind::MissingLayout => 4,
        AuditDiagnosticKind::UnknownFrame => 5,
        AuditDiagnosticKind::UnknownMessage => 6,
        AuditDiagnosticKind::SourceUnavailable => 7,
        AuditDiagnosticKind::ValueUnavailable => 8,
        AuditDiagnosticKind::UnclassifiedSuffix => 9,
        AuditDiagnosticKind::CachedBaselineUnobserved => 10,
        AuditDiagnosticKind::AssociationMismatch => 11,
        AuditDiagnosticKind::SchemaUnbuildable => 12,
        AuditDiagnosticKind::StateUnusable => 13,
    }
}

#[cfg(test)]
mod tests {
    use soular_demo_audit::{AuditLedger, AuditLimits, AuditPhysicalSource, AuditRegion};
    use soular_test_support::TestResult;

    use super::*;

    fn batch(status: AuditStatus) -> TestResult<AuditBatch> {
        let mut ledger = AuditLedger::new(16, AuditLimits::default());
        let buffer = ledger.add_buffer(
            AuditBufferKind::FileFragment,
            8,
            Some(AuditPhysicalSource {
                offset_bytes: 16,
                size_bytes: 1,
            }),
        )?;
        ledger.add_region(AuditRegion {
            buffer,
            range_bits: 0..8,
            kind: AuditRegionKind::Payload,
            status,
        })?;
        Ok(ledger.finish()?)
    }

    #[test]
    fn literal_metadata_encoding_and_classification_mutants_have_distinct_commitments() -> TestResult
    {
        let original = batch(AuditStatus::Interpreted)?;
        let mut commitment = Commitment::default();
        commitment.batch(&original);
        let actual = commitment.finish();
        assert_eq!(
            actual.to_string(),
            "a0902fffd4f3d5cab583b40742347a58fa493f3010463e277215c5bd2c4e13e1"
        );
        let mut repeated = Commitment::default();
        repeated.batch(&original);
        assert_eq!(repeated.finish(), actual);
        let mut mutant = Commitment::default();
        mutant.batch(&batch(AuditStatus::Opaque)?);
        assert_ne!(mutant.finish(), actual);
        Ok(())
    }
}
