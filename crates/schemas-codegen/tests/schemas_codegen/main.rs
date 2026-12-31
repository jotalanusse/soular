mod plan;
mod snapshots;
mod views;

use soular_definitions::{GameData, VersionEntry, workspace_stores};
use soular_ids::{DepotManifestId, Sha256};
use soular_schemas_codegen::{ViewSetPlan, plan_view_sets};
use soular_test_support::TestResult;

pub(crate) fn planned_view_sets() -> TestResult<Vec<ViewSetPlan>> {
    Ok(plan_view_sets(&GameData::from_directory(
        workspace_stores().root(),
    )?)?)
}

pub(crate) fn fixture_version_entry(
    proto_set_sha256: Sha256,
    type_set_sha256: Sha256,
    schema_bundle_sha256: Sha256,
    aliases_sha256: Sha256,
) -> VersionEntry {
    VersionEntry {
        proto_set_sha256,
        proto_source_sha256: proto_set_sha256,
        message_catalog_sha256: proto_set_sha256,
        message_sources_sha256: Vec::new(),
        field_path_source_sha256: proto_set_sha256,
        type_set_sha256,
        schema_bundle_sha256,
        aliases_sha256,
        library_manifest_id: DepotManifestId::new(std::num::NonZeroU64::MIN),
    }
}
