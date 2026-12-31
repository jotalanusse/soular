use std::collections::BTreeMap;

use serde::Serialize;
use soular_definitions::GameData;
use soular_ids::GameVersion;
use soular_test_support::{
    QUALIFICATION_DIRECTORY_VARIABLE, QualificationComponent, TestResult,
    write_qualification_report,
};

use super::corpus::ReplayResult;
use super::evidence::FieldEvidence;
use super::sweep::FieldControlCounts;

pub(super) type FieldInventory = BTreeMap<String, BTreeMap<u32, FieldEvidence>>;

#[derive(Default)]
pub(super) struct CorpusEvidence {
    versions: BTreeMap<GameVersion, VersionEvidence>,
}

impl CorpusEvidence {
    pub(super) fn add(&mut self, replay: &ReplayResult) -> super::Check<()> {
        let version = self.versions.entry(replay.game_version).or_default();
        version.replays += 1;
        let summary = &replay.summary;
        for (key, value) in [
            ("message_comparisons", summary.comparisons),
            ("logical_comparison_bytes", summary.logical_bytes),
            ("source_field_occurrences", summary.values.occurrences),
            ("present_leaf_comparisons", summary.values.compared_leaves),
            ("raw_byte_comparison_bytes", summary.values.opaque_bytes),
            ("unknown_fields", summary.values.unknown),
            ("negative_zero_occurrences", summary.values.negative_zero),
            ("nonfinite_occurrences", summary.values.nonfinite),
        ] {
            *version.counts.entry(key).or_default() += value;
        }
        for (&(id, status), &(body_count, size_bytes)) in &summary.unqualified {
            let entry = version.excluded.entry(id).or_insert(Excluded {
                status,
                bodies: 0,
                size_bytes: 0,
            });
            if entry.status != status {
                return Err("conflicting association statuses within one version".to_owned());
            }
            entry.bodies += body_count;
            entry.size_bytes += size_bytes;
        }
        for (&length_bits, &packet_count) in &summary.packet_tail_lengths_bits {
            *version
                .packet_residual_lengths_bits
                .entry(length_bits)
                .or_default() += packet_count;
        }
        for (message, fields) in &replay.fields {
            let target = version.fields.entry(message.clone()).or_default();
            for (&number, evidence) in fields {
                target.entry(number).or_default().merge(evidence);
            }
        }
        Ok(())
    }

    pub(super) fn write(&self, data: &GameData) -> TestResult {
        if !enabled() {
            return Ok(());
        }
        let empty = VersionEvidence::default();
        let versions: Vec<_> = data.versions.entries().iter().map(|(&version, entry)| {
            let evidence = self.versions.get(&version).unwrap_or(&empty);
            serde_json::json!({
                "game_version": version.0,
                "proto_set_sha256": entry.proto_set_sha256,
                "message_catalog_sha256": entry.message_catalog_sha256,
                "observation": if evidence.replays == 0 { "no_replay_evidence" } else { "observed" },
                "evidence": evidence,
            })
        }).collect();
        write(
            QualificationComponent::ProtobufReplays,
            &serde_json::json!({
                "schema_version": 1,
                "method": "independent_descriptor_interpreter_and_actual_generated_fields",
                "byte_fields": "exact_values_with_separate_inner_format_contracts",
                "variation": "unequal_scalar_words_or_lengths_are_observations_not_universal_proofs",
                "virtual_map_fields": "checked_through_their_parent_map_values",
                "versions": versions,
            }),
        )
    }
}

#[derive(Default, Serialize)]
struct VersionEvidence {
    replays: u64,
    counts: BTreeMap<&'static str, u64>,
    excluded: BTreeMap<u32, Excluded>,
    packet_residual_lengths_bits: BTreeMap<usize, u64>,
    fields: FieldInventory,
}

#[derive(Serialize)]
struct Excluded {
    status: &'static str,
    bodies: u64,
    size_bytes: u64,
}

pub(super) fn enabled() -> bool {
    std::env::var_os(QUALIFICATION_DIRECTORY_VARIABLE).is_some()
}

pub(super) fn definition(
    set: soular_protos::ProtoSet,
    schema: &super::Schema,
    field_controls: &FieldControlCounts,
) -> Option<serde_json::Value> {
    if !enabled() {
        return None;
    }
    let mut fields = Vec::new();
    for (node_index, node) in schema.nodes.iter().enumerate() {
        let parents: Vec<_> = schema.nodes.iter().flat_map(|parent| {
            parent.fields.iter().filter(move |(_, field)| field.child == Some(node_index))
                .map(|(&number, _)| serde_json::json!({ "message": parent.name, "field_number": number }))
        }).collect();
        for &number in node.fields.keys() {
            let controls = field_controls
                .get(&(node_index, number))
                .copied()
                .unwrap_or_default();
            fields.push(serde_json::json!({
                "message": node.name,
                "field_number": number,
                "direct_value_witnesses": controls.value_witnesses,
                "parent_map_fields": if node.is_map_entry { parents.clone() } else { Vec::new() },
                "packed_witnesses": controls.packed_witnesses,
                "missing_required_controls": controls.missing_required_controls,
                "dropped_field_controls": controls.dropped_field_controls,
            }));
        }
    }
    Some(serde_json::json!({
        "proto_set_sha256": set.sha256(),
        "message_catalog_sha256": set.message_catalog_sha256(),
        "optional_witness_depth_limit": super::sweep::OPTIONAL_WITNESS_DEPTH_LIMIT,
        "required_witness_depth_limit": super::sweep::REQUIRED_WITNESS_DEPTH_LIMIT,
        "fields": fields,
    }))
}

pub(super) fn write(component: QualificationComponent, document: &impl Serialize) -> TestResult {
    if enabled() {
        let mut bytes = serde_json::to_vec_pretty(document)?;
        bytes.push(b'\n');
        write_qualification_report(component, &bytes)?;
    }
    Ok(())
}
