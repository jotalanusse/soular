use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};
use soular_definitions::{GameDataStore, VersionTable, canonical_json};
use soular_game_data::{
    ABILITIES_RESOURCE_PATH, GAMEPLAY_RESOURCE_PATHS, HEROES_RESOURCE_PATH, PackageDirectory,
    PackageMember, decode_vdata, english_hero_names,
};
use soular_game_data::{
    AssetsManifest, Catalog, CatalogManifest, HeroDefinition, ResourceSource, Value,
    WeaponDefinition, catalog_path, manifest_path,
};
use soular_ids::{DepotManifestId, GameVersion, HeroId, Sha256};
use soular_store::{ManifestKind, Stores};

use super::fetch_assets_command::{AssetStore, ENGLISH_HERO_NAMES, INDEX, invalid, shard_path};
use crate::cli::ImportGameplayArguments;
use crate::error::{FileError, GameDataError, ProgramError, XtaskError};
use crate::files::{create_directory, read_bytes, read_text, write_line};
use crate::paths::STEAM_INFO;
use crate::schema_builder::refuse_if_steam_runs;

#[derive(Deserialize)]
pub(super) struct ReferenceResource {
    sha256: Sha256,
    value: Value,
}

pub(super) struct DecodedResource {
    sha256: Sha256,
    value: Value,
}

pub(crate) fn import_gameplay(
    workspace: &Path,
    game_data: &GameDataStore,
    arguments: &ImportGameplayArguments,
    output: &mut impl Write,
) -> Result<(), XtaskError> {
    refuse_if_steam_runs()?;
    let stores = Stores::in_workspace(workspace);
    let asset_root = stores.root();
    let catalog_root = arguments.output.as_deref().unwrap_or(asset_root);
    let mut archive = AssetStore::new(asset_root);
    let _lock = archive.lock()?;
    let versions = if arguments.game_versions.is_empty() {
        archived_versions(asset_root)?
    } else {
        arguments.game_versions.iter().copied().collect()
    };
    let version_table = VersionTable::from_directory(game_data.stores().root())?;
    for game_version in versions {
        let version = version_table
            .get(game_version)
            .ok_or(GameDataError::UnknownGameVersion { game_version })?;
        let manifest = import_version(
            &mut archive,
            catalog_root,
            game_version,
            version.library_manifest_id,
            &arguments.gameplay_oracle,
        )?;
        write_line(
            output,
            &format!(
                "{game_version}: {} resources, {} heroes and {} weapon definitions",
                manifest.resources.len(),
                manifest.heroes.len(),
                manifest.weapons.len()
            ),
        )?;
    }
    Ok(())
}

pub(super) fn archived_versions(root: &Path) -> Result<BTreeSet<GameVersion>, XtaskError> {
    let stores = Stores::new(root);
    let versions: BTreeSet<_> = stores
        .manifests(ManifestKind::Assets)
        .map_err(|source| FileError::FileUnreadable {
            path: stores.versions(),
            source,
        })?
        .into_iter()
        .map(|(build, _)| build)
        .collect();
    if versions.is_empty() {
        return Err(invalid(&stores.versions(), "no game assets are archived"));
    }
    Ok(versions)
}

pub(super) fn source_revision(path: &Path) -> Result<u32, XtaskError> {
    parse_source_revision(&read_text(path)?)
        .ok_or_else(|| invalid(path, "expected one positive SourceRevision"))
}

pub(super) fn parse_source_revision(text: &str) -> Option<u32> {
    let mut revisions = text
        .lines()
        .filter_map(|line| line.strip_prefix("SourceRevision="));
    revisions
        .next()
        .and_then(|value| value.parse::<u32>().ok())
        .filter(|&value| value != 0 && revisions.next().is_none())
}

pub(super) fn volume_path(index_path: &Path, archive_index: u16) -> Result<PathBuf, XtaskError> {
    let base = index_path
        .file_name()
        .and_then(|name| name.to_str())
        .and_then(|name| name.strip_suffix("_dir.vpk"))
        .ok_or_else(|| invalid(index_path, "split VPK index name must end in _dir.vpk"))?;
    Ok(index_path.with_file_name(format!("{base}_{archive_index:03}.vpk")))
}

pub(super) fn decode_member(
    source_path: &Path,
    path: &str,
    member: &PackageMember<'_>,
) -> Result<DecodedResource, XtaskError> {
    let source = File::open(source_path).map_err(|source| FileError::FileUnreadable {
        path: source_path.to_path_buf(),
        source,
    })?;
    let bytes = member
        .reconstruct(source)
        .map_err(|source| invalid(source_path, format!("{path}: {source}")))?;
    let value =
        decode_vdata(&bytes).map_err(|source| invalid(source_path, format!("{path}: {source}")))?;
    Ok(DecodedResource {
        sha256: Sha256::from_content(&bytes),
        value,
    })
}

pub(super) fn compare_reference(
    index_path: &Path,
    path: &str,
    resource: &DecodedResource,
    reference: &mut BTreeMap<String, ReferenceResource>,
) -> Result<(), XtaskError> {
    let expected = reference
        .remove(path)
        .ok_or_else(|| invalid(index_path, format!("oracle did not return {path}")))?;
    if expected.sha256 != resource.sha256 {
        return Err(invalid(
            index_path,
            format!("oracle bytes differ for {path}"),
        ));
    }
    if let Some(location) = first_difference(&resource.value, &expected.value) {
        return Err(invalid(
            index_path,
            format!("oracle value differs for {path}{location}"),
        ));
    }
    Ok(())
}

pub(super) fn oracle_values<'member>(
    program: &Path,
    index: &Path,
    paths: impl Iterator<Item = &'member str>,
) -> Result<BTreeMap<String, ReferenceResource>, XtaskError> {
    let command = Command::new(program)
        .arg(index)
        .args(paths)
        .output()
        .map_err(|source| ProgramError::ProgramUnavailable {
            program: program.display().to_string(),
            source,
        })?;
    if !command.status.success() {
        return Err(invalid(
            index,
            format!(
                "gameplay oracle failed: {}",
                String::from_utf8_lossy(&command.stderr).trim()
            ),
        ));
    }
    serde_json::from_slice(&command.stdout).map_err(|source| {
        FileError::InvalidJson {
            path: program.to_path_buf(),
            source,
        }
        .into()
    })
}

fn import_version(
    archive: &mut AssetStore<'_>,
    output: &Path,
    game_version: GameVersion,
    library_manifest_id: DepotManifestId,
    oracle: &Path,
) -> Result<CatalogManifest, XtaskError> {
    let mut archived = archive.load_version(game_version, None)?;
    let source_file = |name: &str| archive.path(name, &archived.files[name]);
    let index_path = source_file(INDEX)?;
    let index = read_bytes(&index_path)?;
    let package = PackageDirectory::read(&index, GAMEPLAY_RESOURCE_PATHS)
        .map_err(|source| invalid(&index_path, source.to_string()))?;
    let mut reference = {
        let view = tempfile::Builder::new()
            .prefix("gameplay-oracle")
            .tempdir()
            .map_err(|source| FileError::FileUnwritable {
                path: std::env::temp_dir(),
                source,
            })?;
        write_named_sources(archive, &archived, view.path())?;
        oracle_values(
            oracle,
            &view.path().join(INDEX),
            package.members().map(|(path, _)| path),
        )?
    };
    let mut values = BTreeMap::new();
    let mut resources = BTreeMap::new();
    for (path, member) in package.members() {
        let archive_path = member
            .archive_index
            .map_or_else(|| INDEX.to_owned(), shard_path);
        let source_path = source_file(&archive_path)?;
        let resource = decode_member(&source_path, path, member)?;
        compare_reference(&index_path, path, &resource, &mut reference)?;
        resources.insert(
            path.to_owned(),
            ResourceSource {
                archive_path,
                offset_bytes: member.offset_bytes,
                size_bytes: member.size_bytes,
                preload_size_bytes: member.preload.len(),
                crc32: member.crc32,
                resource_sha256: resource.sha256,
                value_sha256: store_object(output, "resources", path, &resource.value)?,
            },
        );
        if matches!(path, HEROES_RESOURCE_PATH | ABILITIES_RESOURCE_PATH) {
            values.insert(path.to_owned(), resource.value);
        }
    }
    if !reference.is_empty() {
        return Err(invalid(
            &index_path,
            "oracle returned unexpected resource paths",
        ));
    }
    let names_path = source_file(ENGLISH_HERO_NAMES)?;
    let names = english_hero_names(&read_text(&names_path)?)
        .map_err(|source| invalid(&names_path, source.to_string()))?;
    let heroes = hero_definitions(&index_path, &values[HEROES_RESOURCE_PATH], &names)?;
    let weapons = weapon_definitions(
        &index_path,
        &values[ABILITIES_RESOURCE_PATH],
        heroes.values(),
    )?;
    let manifest = CatalogManifest {
        game_version,
        source_revision: source_revision(&source_file(STEAM_INFO)?)?,
        content_manifest_id: archived.content_manifest_id,
        library_manifest_id,
        assets: archived
            .files
            .iter()
            .map(|(path, file)| (path.clone(), file.sha256))
            .collect(),
        resources,
        heroes: store_definitions(output, "heroes", heroes, |hero| &hero.internal_name)?,
        weapons: store_definitions(output, "weapons", weapons, |weapon| &weapon.internal_name)?,
    };
    let path = manifest_path(output, game_version);
    let output_archive = AssetStore::new(output);
    if path.is_file() {
        archived = output_archive.read_version(game_version, Some(archived.content_manifest_id))?;
    }
    if archived
        .catalog
        .as_ref()
        .is_some_and(|existing| *existing != manifest)
    {
        return Err(invalid(
            &path,
            "extracted gameplay catalog differs from its published manifest",
        ));
    }
    archived.catalog = Some(manifest);
    output_archive.save(&archived)?;
    let catalog = Catalog::open(output, game_version)
        .map_err(|source| invalid(&path, format!("{source:#}")))?;
    Ok(catalog.into_manifest())
}

fn write_named_sources(
    archive: &AssetStore<'_>,
    manifest: &AssetsManifest,
    directory: &Path,
) -> Result<(), XtaskError> {
    for (name, asset) in &manifest.files {
        let from = archive.path(name, asset)?;
        let target = directory.join(name);
        create_directory(target.parent().unwrap_or(directory))?;
        if std::fs::hard_link(&from, &target).is_err() {
            soular_store::copy_out(&from, &target).map_err(|source| FileError::FileUnwritable {
                path: target,
                source,
            })?;
        }
    }
    Ok(())
}

fn hero_definitions(
    source: &Path,
    value: &Value,
    names: &BTreeMap<String, String>,
) -> Result<BTreeMap<HeroId, HeroDefinition>, XtaskError> {
    let definitions = value
        .as_object()
        .ok_or_else(|| invalid(source, "heroes VData is not an object"))?;
    let mut heroes = BTreeMap::new();
    for (name, raw) in definitions {
        let Some(id) = raw.get("m_HeroID") else {
            continue;
        };
        let id = HeroId(
            id.as_u32()
                .ok_or_else(|| invalid(source, format!("{name} has an invalid hero ID")))?,
        );
        let starting_stats = definition_object(source, name, raw, "m_mapStartingStats")?;
        let bindings = definition_object(source, name, raw, "m_mapBoundAbilities")?;
        let primary_weapon = bindings
            .get("ESlot_Weapon_Primary")
            .map(|value| {
                value.as_str().map(str::to_owned).ok_or_else(|| {
                    invalid(
                        source,
                        format!("{name} has an invalid primary weapon binding"),
                    )
                })
            })
            .transpose()?
            .filter(|name| !name.is_empty());
        let hero = HeroDefinition {
            id,
            internal_name: name.clone(),
            name_english: names.get(name).cloned(),
            starting_stats: starting_stats.clone(),
            primary_weapon,
        };
        if heroes.insert(id, hero).is_some() {
            return Err(invalid(
                source,
                format!("hero ID {id} occurs more than once"),
            ));
        }
    }
    if heroes.is_empty() {
        return Err(invalid(source, "heroes VData has no hero IDs"));
    }
    Ok(heroes)
}

fn weapon_definitions<'hero>(
    source: &Path,
    value: &Value,
    heroes: impl Iterator<Item = &'hero HeroDefinition>,
) -> Result<BTreeMap<String, WeaponDefinition>, XtaskError> {
    let abilities = value
        .as_object()
        .ok_or_else(|| invalid(source, "abilities VData is not an object"))?;
    let names: BTreeSet<_> = heroes
        .filter_map(|hero| hero.primary_weapon.as_deref())
        .collect();
    let mut weapons = BTreeMap::new();
    for name in names {
        let Some(ability) = abilities.get(name) else {
            continue;
        };
        let profiles = definition_object(source, name, ability, "m_mapWeaponInfos")?;
        weapons.insert(
            name.to_owned(),
            WeaponDefinition {
                internal_name: name.to_owned(),
                profiles: profiles.clone(),
            },
        );
    }
    Ok(weapons)
}

fn definition_object<'value>(
    source: &Path,
    name: &str,
    value: &'value Value,
    key: &str,
) -> Result<&'value BTreeMap<String, Value>, XtaskError> {
    value.get(key).and_then(Value::as_object).ok_or_else(|| {
        invalid(
            source,
            format!("{name}.{key} is missing or has the wrong type"),
        )
    })
}

fn first_difference(actual: &Value, expected: &Value) -> Option<String> {
    match (actual, expected) {
        (Value::Object(actual), Value::Object(expected)) => {
            if actual.keys().ne(expected.keys()) {
                let key = actual
                    .keys()
                    .find(|name| !expected.contains_key(*name))
                    .or_else(|| expected.keys().find(|name| !actual.contains_key(*name)))?;
                return Some(format!(".{key} (different member names)"));
            }
            actual.iter().find_map(|(name, value)| {
                first_difference(value, &expected[name])
                    .map(|location| format!(".{name}{location}"))
            })
        }
        (Value::Array(actual), Value::Array(expected)) => {
            if actual.len() != expected.len() {
                return Some(format!(
                    " (array lengths {} versus {})",
                    actual.len(),
                    expected.len()
                ));
            }
            actual
                .iter()
                .zip(expected)
                .enumerate()
                .find_map(|(index, (actual, expected))| {
                    first_difference(actual, expected)
                        .map(|location| format!("[{index}]{location}"))
                })
        }
        (
            Value::Tagged {
                flag: actual_flag,
                value: actual,
            },
            Value::Tagged {
                flag: expected_flag,
                value: expected,
            },
        ) if actual_flag == expected_flag => first_difference(actual, expected),
        _ if actual == expected => None,
        _ => Some(String::new()),
    }
}

fn store_definitions<K: Ord, T: Serialize>(
    root: &Path,
    category: &str,
    definitions: BTreeMap<K, T>,
    identity: impl Fn(&T) -> &str,
) -> Result<BTreeMap<K, Sha256>, XtaskError> {
    definitions
        .into_iter()
        .map(|(name, definition)| {
            Ok((
                name,
                store_object(root, category, identity(&definition), &definition)?,
            ))
        })
        .collect()
}

fn store_object(
    root: &Path,
    category: &str,
    name: &str,
    value: &impl Serialize,
) -> Result<Sha256, XtaskError> {
    let json = canonical_json(value)?;
    let hash = Sha256::from_content(json.as_bytes());
    soular_store::write_once(&catalog_path(root, category, name, hash)?, json.as_bytes())?;
    Ok(hash)
}

#[cfg(test)]
mod tests {
    use soular_corpus::Corpus;
    use soular_demo::Demo;
    use soular_demo::entities::{ClassFilter, EntityOptions, FieldValue};
    use soular_game_data::{
        AbilityDefinitions, Gameplay, PropertyValue, ScaleCoefficients, SingleStatScaling,
    };
    use soular_ids::{GameTick, MatchId};
    use soular_test_support::TestResult;

    use super::*;
    use crate::files::write_standard_error_line;
    use crate::paths::workspace_stores;

    const PLAYER_CONTROLLER: &str = "CCitadelPlayerController";
    const HERO_FIELD: &str = "m_PlayerDataGlobal.m_nHeroID";
    const SAMPLE_TICK: GameTick = GameTick(30_000);

    #[test]
    #[ignore = "requires imported gameplay catalogs and three corpus replays"]
    fn archived_gameplay_catalogs_resolve_replay_heroes_and_versioned_values() -> TestResult {
        let stores = workspace_stores();
        let root = stores.root();
        let corpus = Corpus::open_workspace()?;
        let cases = [
            (GameVersion(6821), MatchId(125_478_452), Some(7.0_f64)),
            (GameVersion(6860), MatchId(132_004_597), None),
            (GameVersion(6861), MatchId(135_713_754), Some(6.7_f64)),
        ];
        for (version, match_id, graves_speed) in cases {
            let Some(recording) = corpus.selected_demo(match_id)? else {
                continue;
            };
            let catalog = Catalog::open(root, version)?;
            let gameplay = Gameplay::from_game_version(version).ok_or("missing gameplay")?;
            let recorded = replay_heroes(&recording.path, match_id, version)?;
            assert_eq!(recorded.len(), 12, "match {match_id}");
            for &hero_id in &recorded {
                let hero = catalog
                    .hero(hero_id)
                    .ok_or("recorded hero is absent from catalog")?;
                assert!(hero.name_english.is_some(), "match {match_id}, {hero_id}");
                assert!(
                    gameplay
                        .hero(hero_id)
                        .and_then(|hero| hero.starting_stat(
                            soular_game_data::StartingStat::MAX_HEALTH.source_name()
                        ))
                        .and_then(soular_game_data::AuthoredValue::as_number)
                        .is_some(),
                    "match {match_id}, {hero_id}"
                );
                let weapon = catalog
                    .primary_weapon(hero_id)
                    .ok_or("primary weapon binding is unresolved")?;
                assert!(
                    weapon.primary_profile().is_some(),
                    "match {match_id}, {hero_id}"
                );
            }
            if let Some(expected) = graves_speed {
                let graves_id = HeroId(76);
                assert!(recorded.contains(&graves_id), "match {match_id}");
                let hero = catalog
                    .hero(graves_id)
                    .ok_or("Graves is absent from catalog")?;
                assert_eq!(
                    hero.name_english.as_deref(),
                    Some("Graves"),
                    "match {match_id}"
                );
                assert_eq!(
                    hero.starting_stats.get("EMaxMoveSpeed"),
                    Some(&Value::Float64(expected.to_bits())),
                    "match {match_id}",
                );
            }
        }
        Ok(())
    }

    #[test]
    #[ignore = "requires locally imported gameplay catalogs"]
    fn archived_ability_definitions_keep_each_property() -> TestResult {
        let stores = workspace_stores();
        let asset_root = stores.root();
        let catalog_root = asset_root;
        let versions = archived_versions(asset_root)?;
        let mut definition_count = 0;
        let mut property_count = 0;
        for version in versions {
            let catalog = Catalog::open(catalog_root, version)?;
            let source = catalog
                .resource(ABILITIES_RESOURCE_PATH)?
                .ok_or("missing abilities resource")?;
            let definitions =
                AbilityDefinitions::from_vdata(&source).ok_or("invalid abilities VData")?;
            let raw = definitions
                .source()
                .as_object()
                .ok_or("abilities are not an object")?;
            let mut seen = BTreeSet::new();
            for definition in definitions.definitions() {
                assert!(
                    seen.insert(definition.name()),
                    "{version} has a repeated definition"
                );
                assert_eq!(
                    Some(definition.source()),
                    raw.get(definition.name()),
                    "{version}"
                );
                let properties = definition
                    .source()
                    .get("m_mapAbilityProperties")
                    .and_then(Value::as_object);
                for property in definition.properties() {
                    let expected = properties.and_then(|entries| entries.get(property.name()));
                    assert_eq!(
                        Some(property.source()),
                        expected,
                        "{version} {}",
                        definition.name()
                    );
                    let lookup = definition
                        .property(property.name())
                        .ok_or("missing property by name")?;
                    assert_eq!(
                        lookup.source(),
                        property.source(),
                        "{version} {}",
                        definition.name()
                    );
                    property_count += 1;
                }
                assert_eq!(
                    definition.properties().count(),
                    properties.map_or(0, BTreeMap::len),
                    "{version} {}",
                    definition.name()
                );
                definition_count += 1;
            }
            let expected: BTreeSet<_> = raw
                .iter()
                .filter(|(_, source)| source.as_object().is_some())
                .map(|(name, _)| name.as_str())
                .collect();
            assert_eq!(seen, expected, "{version}");
        }

        write_standard_error_line(format_args!(
            "{definition_count} ability definitions, {property_count} properties"
        ));
        Ok(())
    }

    #[test]
    #[ignore = "requires locally imported gameplay catalogs"]
    fn archived_healing_properties_keep_each_build_scaling_class() -> TestResult {
        let stores = workspace_stores();
        let catalog_root = stores.root();
        for version in [GameVersion(6821), GameVersion(6826)] {
            let catalog = Catalog::open(catalog_root, version)?;
            let source = catalog
                .resource(ABILITIES_RESOURCE_PATH)?
                .ok_or("missing abilities resource")?;
            let definitions =
                AbilityDefinitions::from_vdata(&source).ok_or("invalid abilities VData")?;
            let property = definitions
                .get("upgrade_healbane")
                .and_then(|definition| definition.property("HealOnKill"))
                .ok_or("missing HealBane property")?;
            let scaling = property.scaling().ok_or("missing HealBane scaling class")?;
            let nova = definitions
                .get("upgrade_health_nova")
                .and_then(|definition| definition.property("TotalHealthRegen"))
                .and_then(|property| property.scaling())
                .ok_or("missing Health Nova scaling class")?;
            if version == GameVersion(6821) {
                assert_eq!(
                    scaling.single_stat(),
                    Some(SingleStatScaling {
                        stat: Some("EHealingOutput"),
                        coefficients: ScaleCoefficients {
                            normal: None,
                            street_brawl: None
                        },
                    })
                );
                assert!(scaling.healing_boon().is_none());
                assert_eq!(
                    nova.healing_boon().and_then(|value| value.normal),
                    Some(6.0)
                );
            } else {
                assert_eq!(
                    scaling.healing_boon(),
                    Some(ScaleCoefficients {
                        normal: Some(3.0),
                        street_brawl: None,
                    })
                );
                assert!(scaling.single_stat().is_none());
                assert_eq!(
                    nova.healing_spirit().and_then(|value| value.normal),
                    Some(1.2)
                );
            }
            let range = definitions
                .get("ability_incendiary_projectile")
                .and_then(|definition| definition.property("AbilityCastRange"))
                .ok_or("missing Infernus cast range")?;
            assert_eq!(range.base(), Some(PropertyValue::Meters(20.0)), "{version}");
        }
        Ok(())
    }

    fn replay_heroes(
        path: &Path,
        match_id: MatchId,
        version: GameVersion,
    ) -> TestResult<BTreeSet<HeroId>> {
        let demo = Demo::open(path)?;
        assert_eq!(demo.info().game_version, version, "match {match_id}");
        let mut entities = demo.into_entity_reader(EntityOptions {
            classes: ClassFilter::only([PLAYER_CONTROLLER]),
            ..EntityOptions::default()
        });
        entities.seek(SAMPLE_TICK)?;
        let state = entities.entities().ok_or("missing entity state")?;
        let field = state.schema().field_key(PLAYER_CONTROLLER, HERO_FIELD)?;
        let mut heroes = BTreeSet::new();
        for controller in state
            .iter()
            .filter(|entity| entity.class_name() == PLAYER_CONTROLLER)
        {
            let id = match controller.value(&field) {
                Some(FieldValue::Unsigned(hero_id)) => u32::try_from(hero_id)?,
                Some(FieldValue::Signed(hero_id)) => u32::try_from(hero_id)?,
                None => continue,
                Some(other) => {
                    return Err(format!("match {match_id}: invalid hero ID field {other:?}").into());
                }
            };
            if id != 0 {
                heroes.insert(HeroId(id));
            }
        }
        Ok(heroes)
    }
}
