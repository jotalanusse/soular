use std::any::TypeId;

use soular_corpus::Manifest;
use soular_definitions::{GameData, workspace_stores};
use soular_ids::GameVersion;
use soular_test_support::TestResult;
use soular_types::{TypeSet, v6736, v6821};

#[test]
fn every_imported_game_version_resolves_to_its_recorded_type_set() -> TestResult {
    let game_data = GameData::from_directory(workspace_stores().root())?;
    for (version, entry) in game_data.versions.entries() {
        let set = TypeSet::from_game_version(*version).ok_or("no type set")?;
        assert_eq!(set.sha256(), entry.type_set_sha256, "{version}");
        assert!(set.game_versions().contains(version), "{version}");
    }
    Ok(())
}

#[test]
fn every_corpus_game_version_has_a_type_set() -> TestResult {
    let manifest_path = soular_corpus::workspace_root().join("corpus/manifest.toml");
    let manifest = Manifest::open(&manifest_path)?;
    for game_version in manifest.game_versions() {
        let type_set = TypeSet::from_game_version(game_version);
        assert!(
            type_set.is_some_and(|set| set.game_versions().contains(&game_version)),
            "{game_version}: no type set lists it"
        );
    }
    Ok(())
}

#[test]
fn a_game_version_that_was_not_imported_has_no_type_set() -> TestResult {
    let game_data = GameData::from_directory(workspace_stores().root())?;
    let versions = game_data.versions.entries();
    let oldest = versions.first_key_value().ok_or("no versions")?.0;
    let newest = versions.last_key_value().ok_or("no versions")?.0;
    let before_oldest = GameVersion(oldest.0.checked_sub(1).ok_or("no earlier version")?);
    let after_newest = GameVersion(newest.0.checked_add(1).ok_or("no later version")?);
    assert_eq!(TypeSet::from_game_version(before_oldest), None);
    assert_eq!(TypeSet::from_game_version(after_newest), None);
    Ok(())
}

#[test]
fn a_type_identical_in_two_sets_is_one_rust_type() {
    assert_eq!(
        TypeId::of::<v6736::EAbilitySlots_t>(),
        TypeId::of::<v6821::EAbilitySlots_t>()
    );
    assert_eq!(
        TypeId::of::<v6736::GameTime_t>(),
        TypeId::of::<v6821::GameTime_t>()
    );
}

#[test]
fn a_type_that_changed_between_sets_is_two_rust_types() {
    assert_ne!(
        TypeId::of::<v6736::EModifierState>(),
        TypeId::of::<v6821::EModifierState>()
    );
}

#[test]
fn every_type_set_is_listed_once_oldest_first() {
    let first_versions: Vec<GameVersion> = TypeSet::ALL
        .iter()
        .map(|set| set.game_versions()[0])
        .collect();
    let mut sorted = first_versions.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(first_versions, sorted);
    assert_eq!(TypeSet::LATEST, TypeSet::ALL[TypeSet::ALL.len() - 1]);
}
