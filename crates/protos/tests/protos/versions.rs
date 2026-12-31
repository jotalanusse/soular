use std::collections::BTreeSet;

use soular_definitions::{GameData, workspace_stores};
use soular_ids::GameVersion;
use soular_protos::ProtoSet;
use soular_test_support::TestResult;

#[test]
fn every_imported_game_version_resolves_to_its_recorded_proto_set() -> TestResult {
    let game_data = GameData::from_directory(workspace_stores().root())?;
    let mut expected = BTreeSet::new();
    for (version, entry) in game_data.versions.entries() {
        let set = ProtoSet::from_game_version(*version).ok_or("no proto set")?;
        assert_eq!(set.sha256(), entry.proto_set_sha256, "{version}");
        assert!(set.game_versions().contains(version), "{version}");
        expected.insert(set);
    }
    assert_eq!(ProtoSet::ALL.into_iter().collect::<BTreeSet<_>>(), expected);
    let newest = game_data
        .versions
        .entries()
        .last_key_value()
        .ok_or("no versions")?
        .0;
    let unknown = GameVersion(newest.0.checked_add(1).ok_or("no later version")?);
    assert_eq!(ProtoSet::from_game_version(unknown), None);
    Ok(())
}
