use soular_definitions::{
    DataKind, DescriptorOptions, ExtractedProtoSet, GameDataStore, GameplayScaling, GameplayStore,
    GameplayValue, NamedKind, ProtoSourceBundle, StoreFileKind, StoredGameplay, VersionTable,
    normalize, normalized_set_sha256, workspace_stores,
};
use soular_ids::Sha256;
use soular_test_support::TestResult;

#[test]
fn the_committed_game_data_has_no_problem() -> TestResult {
    let store = GameDataStore::new(workspace_stores().root());
    let check = store.check()?;
    let problems: Vec<String> = check.problems.iter().map(ToString::to_string).collect();
    assert!(problems.is_empty(), "{problems:#?}");
    assert!(check.game_version_count > 0, "the version table is empty");
    Ok(())
}

#[test]
fn every_imported_version_retains_its_exact_proto_source_and_options() -> TestResult {
    let store = GameDataStore::new(workspace_stores().root());
    let versions = VersionTable::from_directory(store.stores().root())?;
    assert!(!versions.entries().is_empty());
    for (game_version, entry) in versions.entries() {
        let source = ProtoSourceBundle::from_store(&store, &entry.proto_source_sha256)?;
        let raw = ExtractedProtoSet::from_store(&store, &source.proto_set_sha256)?;
        let options: DescriptorOptions =
            store.read_json(DataKind::ProtoOptions, &source.descriptor_options_sha256)?;
        assert_eq!(options, raw.raw_options()?, "{game_version}");
        for file in raw.files() {
            let sha256 = Sha256::from_content(&file.descriptor);
            let evidence: Vec<_> = source
                .libraries
                .iter()
                .flat_map(|library| &library.descriptors)
                .filter(|descriptor| descriptor.file_name == file.name)
                .collect();
            assert!(
                !evidence.is_empty(),
                "{game_version}: {} has no source",
                file.name
            );
            for descriptor in evidence {
                assert_eq!(
                    descriptor.descriptor_sha256, sha256,
                    "{game_version}: {}",
                    file.name
                );
                assert_eq!(descriptor.descriptor_size_bytes, file.descriptor.len());
                assert_ne!(descriptor.consumers.len(), 0);
            }
        }
        let runtime = ExtractedProtoSet::from_store(&store, &entry.proto_set_sha256)?;
        assert_eq!(
            normalized_set_sha256(&normalize(&raw.descriptor_set()?)),
            normalized_set_sha256(&normalize(&runtime.descriptor_set()?)),
            "{game_version}"
        );
    }
    Ok(())
}

#[test]
fn every_file_a_version_uses_is_listed_once_with_bundles_before_their_parts() -> TestResult {
    let store = GameDataStore::new(workspace_stores().root());
    let versions = VersionTable::from_directory(store.stores().root())?;
    assert!(!versions.entries().is_empty(), "no game version");
    for (game_version, entry) in versions.entries() {
        let files = store.version_files(entry)?;
        for (position, file) in files.iter().enumerate() {
            assert_eq!(
                files.iter().filter(|other| *other == file).count(),
                1,
                "{game_version}: {} {} is listed more than once",
                file.kind,
                file.sha256
            );
            for part in store.bundle_parts(file)? {
                let part_position = files.iter().position(|other| *other == part);
                assert!(
                    part_position.is_some_and(|part_position| part_position > position),
                    "{game_version}: a part of the {} bundle comes before it",
                    file.kind
                );
            }
        }
        assert!(
            files
                .iter()
                .any(|file| file.kind == StoreFileKind::Named(NamedKind::ProtoText)),
            "{game_version}: no proto text"
        );
    }
    Ok(())
}

fn gameplay_numbers(stored: &StoredGameplay) -> Vec<f64> {
    fn value(value: &GameplayValue) -> Option<f64> {
        match value {
            GameplayValue::Number(number) | GameplayValue::Meters(number) => Some(*number),
            GameplayValue::Boolean(_) | GameplayValue::Text(_) | GameplayValue::Source(_) => None,
        }
    }
    let records = stored
        .heroes
        .values()
        .flat_map(|hero| hero.starting_stats.values())
        .chain(stored.weapons.values().flat_map(|weapon| {
            weapon
                .primary_profile
                .iter()
                .flat_map(|profile| profile.values())
        }));
    let properties = stored
        .definitions
        .values()
        .flat_map(|definition| definition.properties.values());
    let property_values = properties.clone().flat_map(|property| {
        [&property.base, &property.street_brawl, &property.disabled]
            .into_iter()
            .flatten()
    });
    let coefficients = properties.filter_map(|property| match &property.scaling {
        Some(
            GameplayScaling::SingleStat { coefficients, .. }
            | GameplayScaling::HealingBoon(coefficients)
            | GameplayScaling::HealingSpirit(coefficients),
        ) => Some(coefficients),
        Some(GameplayScaling::Other { .. }) | None => None,
    });
    records
        .chain(property_values)
        .filter_map(value)
        .chain(coefficients.flat_map(|coefficients| {
            [coefficients.normal, coefficients.street_brawl]
                .into_iter()
                .flatten()
        }))
        .collect()
}

#[test]
fn every_stored_gameplay_number_is_finite() -> TestResult {
    let root = workspace_stores();
    let stored =
        GameplayStore::new(root.root()).load(&VersionTable::from_directory(root.root())?)?;
    let numbers = gameplay_numbers(&stored);
    assert!(numbers.len() > 30_000, "{}", numbers.len());
    let infinite: Vec<_> = numbers
        .iter()
        .filter(|number| !number.is_finite())
        .collect();
    assert!(infinite.is_empty(), "{infinite:?}");
    Ok(())
}
