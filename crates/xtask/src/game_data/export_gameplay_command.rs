mod health;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::{Path, PathBuf};

use soular_definitions::{
    GameDataStore, GameplayCoefficients, GameplayDefinition, GameplayHero, GameplayLowHealthRule,
    GameplayProperty, GameplayProvenance, GameplayRecordReference, GameplayScaling, GameplaySet,
    GameplayStore, GameplayValue, GameplayWeapon, VersionEntry, VersionTable,
};
use soular_game_data::{ABILITIES_RESOURCE_PATH, HEROES_RESOURCE_PATH, RELEASED_HERO_STATE};
use soular_game_data::{
    AbilityDefinitions, AbilityProperty, Catalog, CatalogManifest, PropertyValue,
    ScaleCoefficients, Scaling, Value, manifest_path,
};
use soular_ids::{DepotManifestId, GameVersion, HeroId, Sha256};
use soular_jobs::Pool;
use soular_schema_builder::GameLibrary;
use soular_store::Stores;

use super::fetch_assets_command::{AssetStore, invalid};
use super::import_gameplay_command::archived_versions;
use crate::cli::ExportGameplayArguments;
use crate::error::{GameDataError, XtaskError};
use crate::files::write_line;
use crate::library_store::LibraryStore;

const VERSION_EXPORT_MEMORY_ESTIMATE_BYTES: u64 = 256 << 20;

struct VersionExport<'a> {
    asset_root: &'a Path,
    archive: &'a AssetStore<'a>,
    store: &'a GameplayStore,
    versions: &'a VersionTable,
    libraries: &'a LibraryStore,
    library_versions: &'a BTreeMap<GameVersion, DepotManifestId>,
}

impl VersionExport<'_> {
    fn read(&self, game_version: GameVersion) -> Result<ExportedVersion, XtaskError> {
        let version = self
            .versions
            .get(game_version)
            .ok_or(GameDataError::UnknownGameVersion { game_version })?;
        let path = manifest_path(self.asset_root, game_version);
        let bad_catalog = |reason: &str| invalid(&path, reason);
        let catalog = Catalog::open(self.asset_root, game_version)
            .map_err(|error| invalid(&path, error.to_string()))?;
        let manifest = catalog.manifest();
        if manifest.library_manifest_id != version.library_manifest_id {
            return Err(bad_catalog(
                "library manifest differs from the replay version",
            ));
        }
        verify_catalog_assets(self.archive, &path, manifest)?;
        let heroes = manifest
            .resources
            .get(HEROES_RESOURCE_PATH)
            .ok_or_else(|| bad_catalog("missing hero resource"))?;
        let abilities = manifest
            .resources
            .get(ABILITIES_RESOURCE_PATH)
            .ok_or_else(|| bad_catalog("missing ability resource"))?;
        let definitions = export_ability_definitions(self.store, &catalog, &path)?;
        if self.library_versions.get(&game_version) != Some(&manifest.library_manifest_id) {
            return Err(bad_catalog(
                "server library manifest differs from the hero catalog",
            ));
        }
        let server = self
            .libraries
            .library_of_version(game_version, GameLibrary::Server)?;
        let low_health = health::native_rule(&server)?;
        let raw = catalog
            .resource(HEROES_RESOURCE_PATH)
            .map_err(|error| invalid(&path, error.to_string()))?
            .ok_or_else(|| bad_catalog("missing hero resource"))?;
        let raw = raw
            .as_object()
            .ok_or_else(|| bad_catalog("heroes VData is not an object"))?;
        let set = GameplaySet {
            low_health,
            heroes: store_heroes(self.store, &catalog, raw, low_health, &path)?,
            weapons: store_weapons(self.store, &catalog)?,
            definitions,
            released_heroes: released_heroes(&catalog, raw, &path)?,
        };
        Ok(ExportedVersion {
            game_version,
            version: version.clone(),
            provenance: GameplayProvenance {
                source_revision: manifest.source_revision,
                content_manifest_id: manifest.content_manifest_id,
                heroes_resource_sha256: heroes.resource_sha256,
                abilities_resource_sha256: abilities.resource_sha256,
            },
            set,
            path,
        })
    }
}

struct ExportedVersion {
    game_version: GameVersion,
    version: VersionEntry,
    provenance: GameplayProvenance,
    set: GameplaySet,
    path: PathBuf,
}

pub(crate) fn export_gameplay(
    workspace: &Path,
    game_data: &GameDataStore,
    arguments: &ExportGameplayArguments,
    output: &mut impl Write,
) -> Result<(), XtaskError> {
    crate::schema_builder::refuse_if_steam_runs()?;
    let stores = Stores::in_workspace(workspace);
    let asset_root = stores.root();
    let definitions_root = game_data.stores().root();
    let archive = AssetStore::new(asset_root);
    let _lock = archive.lock()?;
    let output_root = arguments.output.as_deref().unwrap_or(definitions_root);
    let store = GameplayStore::new(output_root);
    let versions: Vec<_> = if arguments.game_versions.is_empty() {
        archived_versions(asset_root)?.into_iter().collect()
    } else {
        arguments.game_versions.clone()
    };
    let libraries = LibraryStore::new(asset_root);
    let export = VersionExport {
        asset_root,
        archive: &archive,
        store: &store,
        versions: &VersionTable::from_directory(definitions_root)?,
        libraries: &libraries,
        library_versions: &libraries.versions()?,
    };
    let exported = Pool::new(arguments.resources.resolve()?).try_map(
        &versions,
        |_| VERSION_EXPORT_MEMORY_ESTIMATE_BYTES,
        |&game_version| export.read(game_version),
    )?;
    let mut output_versions = VersionTable::from_directory(output_root)?;
    for exported in exported {
        let game_version = exported.game_version;
        if let Some(expected) = output_versions.get(game_version) {
            if *expected != exported.version {
                return Err(invalid(
                    &exported.path,
                    "output replay definitions reference different inputs",
                ));
            }
        } else {
            output_versions.write_entry(output_root, game_version, exported.version)?;
        }
        store.write_version(game_version, exported.provenance, &exported.set)?;
        let set = &exported.set;
        write_line(
            output,
            &format!(
                "{game_version}: {} heroes, {} primary weapons and {} ability definitions",
                set.heroes.len(),
                set.weapons.len(),
                set.definitions.len(),
            ),
        )?;
    }
    Ok(())
}

fn export_ability_definitions(
    store: &GameplayStore,
    catalog: &Catalog,
    path: &Path,
) -> Result<BTreeMap<String, Sha256>, XtaskError> {
    let source = catalog
        .resource(ABILITIES_RESOURCE_PATH)
        .map_err(|error| invalid(path, error.to_string()))?
        .ok_or_else(|| invalid(path, "missing ability resource"))?;
    let definitions = AbilityDefinitions::from_vdata(&source)
        .ok_or_else(|| invalid(path, "invalid ability resource class"))?;
    store_definitions(store, definitions)
}

fn verify_catalog_assets(
    archive: &AssetStore<'_>,
    path: &Path,
    manifest: &CatalogManifest,
) -> Result<(), XtaskError> {
    let archived =
        archive.read_version(manifest.game_version, Some(manifest.content_manifest_id))?;
    let archived_assets = archived
        .files
        .iter()
        .map(|(name, file)| (name, &file.sha256));
    if !manifest.assets.iter().eq(archived_assets) {
        return Err(invalid(
            path,
            "asset paths or SHA-256 digests differ from the verified content archive",
        ));
    }
    Ok(())
}

fn released_heroes(
    catalog: &Catalog,
    definitions: &BTreeMap<String, Value>,
    path: &Path,
) -> Result<BTreeSet<HeroId>, XtaskError> {
    definitions
        .iter()
        .filter(|(_, raw)| {
            raw.get("m_eHeroDevelopmentState").and_then(Value::as_str) == Some(RELEASED_HERO_STATE)
        })
        .map(|(name, raw)| {
            let id = raw
                .get("m_HeroID")
                .and_then(Value::as_u32)
                .map(HeroId)
                .filter(|id| {
                    catalog
                        .hero(*id)
                        .is_some_and(|hero| hero.internal_name == *name)
                });
            id.ok_or_else(|| invalid(path, format!("{name} does not match a catalog hero")))
        })
        .collect()
}

fn store_heroes(
    store: &GameplayStore,
    catalog: &Catalog,
    definitions: &BTreeMap<String, Value>,
    defaults: GameplayLowHealthRule,
    path: &Path,
) -> Result<BTreeMap<HeroId, GameplayRecordReference>, XtaskError> {
    let mut records = BTreeMap::new();
    for hero in catalog.heroes() {
        let record = GameplayHero {
            low_health_override: health::hero_rule(
                &hero.internal_name,
                definitions,
                defaults,
                path,
            )?,
            id: hero.id,
            name: hero.internal_name.clone(),
            name_english: hero.name_english.clone(),
            starting_stats: authored_values(&hero.starting_stats)?,
            primary_weapon: hero.primary_weapon.clone(),
        };
        let sha256 = store.store(&format!("heroes/{}.json", record.name), &record)?;
        records.insert(
            hero.id,
            GameplayRecordReference {
                name: record.name,
                sha256,
            },
        );
    }
    Ok(records)
}

fn store_weapons(
    store: &GameplayStore,
    catalog: &Catalog,
) -> Result<BTreeMap<String, Sha256>, XtaskError> {
    let mut records = BTreeMap::new();
    for weapon in catalog.weapons() {
        let record = GameplayWeapon {
            name: weapon.internal_name.clone(),
            primary_profile: weapon.primary_profile().map(authored_values).transpose()?,
        };
        records.insert(
            weapon.internal_name.clone(),
            store.store(&format!("weapons/{}.json", record.name), &record)?,
        );
    }
    Ok(records)
}

fn store_definitions(
    store: &GameplayStore,
    definitions: AbilityDefinitions<'_>,
) -> Result<BTreeMap<String, Sha256>, XtaskError> {
    let mut records = BTreeMap::new();
    for definition in definitions.definitions() {
        let name = definition.name().to_owned();
        let mut properties = BTreeMap::new();
        for property in definition.properties() {
            properties.insert(property.name().to_owned(), authored_property(property)?);
        }
        let record = GameplayDefinition {
            name: name.clone(),
            kind: definition.kind().map(|kind| kind.source_name().to_owned()),
            item_tier: definition
                .item_tier()
                .map(|tier| tier.source_name().to_owned()),
            properties,
        };
        records.insert(
            name,
            store.store(&format!("abilities/{}.json", record.name), &record)?,
        );
    }
    Ok(records)
}

fn authored_values(
    fields: &BTreeMap<String, Value>,
) -> Result<BTreeMap<String, GameplayValue>, XtaskError> {
    fields
        .iter()
        .map(|(name, value)| {
            let authored = if let Value::Boolean(value) = value {
                GameplayValue::Boolean(*value)
            } else if let Some(number) = value.as_f64().filter(|number| number.is_finite()) {
                GameplayValue::Number(number)
            } else if let Some(text) = value.as_str() {
                GameplayValue::Text(text.to_owned())
            } else {
                GameplayValue::Source(source_json(value)?)
            };
            Ok((name.clone(), authored))
        })
        .collect()
}

fn authored_property(property: AbilityProperty<'_>) -> Result<GameplayProperty, XtaskError> {
    Ok(GameplayProperty {
        base: property.base().map(property_value).transpose()?,
        street_brawl: property.street_brawl().map(property_value).transpose()?,
        disabled: property.disabled().map(property_value).transpose()?,
        scaling: property.scaling().map(scaling_value).transpose()?,
    })
}

fn property_value(value: PropertyValue<'_>) -> Result<GameplayValue, XtaskError> {
    Ok(match value {
        PropertyValue::Number(number) => GameplayValue::Number(number),
        PropertyValue::Meters(meters) => GameplayValue::Meters(meters),
        PropertyValue::Text(text) => GameplayValue::Text(text.to_owned()),
        PropertyValue::Other(value) => GameplayValue::Source(source_json(value)?),
    })
}

fn scaling_value(scaling: Scaling<'_>) -> Result<GameplayScaling, XtaskError> {
    if let Some(value) = scaling.single_stat() {
        return Ok(GameplayScaling::SingleStat {
            stat: value.stat.map(str::to_owned),
            coefficients: coefficients(value.coefficients),
        });
    }
    if let Some(value) = scaling.healing_boon() {
        return Ok(GameplayScaling::HealingBoon(coefficients(value)));
    }
    if let Some(value) = scaling.healing_spirit() {
        return Ok(GameplayScaling::HealingSpirit(coefficients(value)));
    }
    Ok(GameplayScaling::Other {
        class: scaling.class().map(str::to_owned),
        source: source_json(scaling.source())?,
    })
}

fn coefficients(value: ScaleCoefficients) -> GameplayCoefficients {
    GameplayCoefficients {
        normal: value.normal,
        street_brawl: value.street_brawl,
    }
}

fn source_json(value: &Value) -> Result<serde_json::Value, XtaskError> {
    serde_json::to_value(value)
        .map_err(|source| soular_definitions::DefinitionsError::JsonUnwritable { source }.into())
}
