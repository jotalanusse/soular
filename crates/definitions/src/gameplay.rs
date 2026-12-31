mod low_health;

use std::collections::{BTreeMap, BTreeSet, btree_map::Entry};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize, de::DeserializeOwned};

use soular_ids::{DepotManifestId, GameVersion, HeroId, Sha256};
use soular_store::Stores;

use crate::data::DefinitionsManifest;
use crate::{DefinitionsError, VersionTable, canonical_json, version_path};

pub use low_health::GameplayLowHealthRule;

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GameplayProvenance {
    pub source_revision: u32,
    pub content_manifest_id: DepotManifestId,
    pub heroes_resource_sha256: Sha256,
    pub abilities_resource_sha256: Sha256,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GameplayHero {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub low_health_override: Option<GameplayLowHealthRule>,
    pub id: HeroId,
    pub name: String,
    pub name_english: Option<String>,
    pub starting_stats: BTreeMap<String, GameplayValue>,
    pub primary_weapon: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GameplayWeapon {
    pub name: String,
    pub primary_profile: Option<BTreeMap<String, GameplayValue>>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GameplayDefinition {
    pub name: String,
    pub kind: Option<String>,
    pub item_tier: Option<String>,
    pub properties: BTreeMap<String, GameplayProperty>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GameplayProperty {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<GameplayValue>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub street_brawl: Option<GameplayValue>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disabled: Option<GameplayValue>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scaling: Option<GameplayScaling>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GameplayValue {
    Boolean(bool),
    /// Stored as a JSON number, the shortest decimal that reads back to the same bits.
    Number(f64),
    Meters(f64),
    Text(String),
    Source(serde_json::Value),
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GameplayScaling {
    SingleStat {
        stat: Option<String>,
        coefficients: GameplayCoefficients,
    },
    HealingBoon(GameplayCoefficients),
    HealingSpirit(GameplayCoefficients),
    Other {
        class: Option<String>,
        source: serde_json::Value,
    },
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GameplayCoefficients {
    pub normal: Option<f64>,
    pub street_brawl: Option<f64>,
}

/// A stored record a gameplay set names: the name its file has and its SHA-256.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GameplayRecordReference {
    pub name: String,
    pub sha256: Sha256,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GameplaySet {
    pub low_health: GameplayLowHealthRule,
    pub heroes: BTreeMap<HeroId, GameplayRecordReference>,
    pub weapons: BTreeMap<String, Sha256>,
    pub definitions: BTreeMap<String, Sha256>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub released_heroes: BTreeSet<HeroId>,
}

#[derive(Debug)]
pub struct GameplayStore {
    stores: Stores,
}

impl GameplayStore {
    pub fn new(root: &Path) -> Self {
        Self {
            stores: Stores::new(root),
        }
    }

    #[expect(
        clippy::print_stdout,
        reason = "Cargo reads a build script's watch paths from its standard output"
    )]
    pub fn watch(&self) {
        println!("cargo::rerun-if-changed={}", self.directory().display());
    }

    pub fn store(&self, name: &str, value: &impl Serialize) -> Result<Sha256, DefinitionsError> {
        let json = canonical_json(value)?;
        let sha256 = Sha256::from_content(json.as_bytes());
        soular_store::write_once(
            &soular_store::object_path(&self.directory(), name, sha256)?,
            json.as_bytes(),
        )?;
        Ok(sha256)
    }

    pub fn write_version(
        &self,
        game_version: GameVersion,
        provenance: GameplayProvenance,
        set: &GameplaySet,
    ) -> Result<(), DefinitionsError> {
        let set_sha256 = self.store("gameplay-set.json", set)?;
        let path = version_path(self.stores.root(), game_version);
        let gameplay = GameplayManifest {
            provenance,
            set_sha256,
        };
        let mut manifest = DefinitionsManifest::read(&path, game_version)?;
        if manifest
            .gameplay
            .as_ref()
            .is_some_and(|existing| *existing != gameplay)
        {
            return Err(DefinitionsError::GameplayManifestMismatch { path });
        }
        manifest.gameplay = Some(gameplay);
        soular_store::replace(&path, canonical_json(&manifest)?.as_bytes())?;
        Ok(())
    }

    pub fn load(&self, versions: &VersionTable) -> Result<StoredGameplay, DefinitionsError> {
        let directory = self.directory();
        let mut inputs = StoredGameplay::default();
        for &game_version in versions.entries().keys() {
            let path = version_path(self.stores.root(), game_version);
            let Some(manifest) = DefinitionsManifest::read(&path, game_version)?.gameplay else {
                continue;
            };
            if let Entry::Vacant(entry) = inputs.sets.entry(manifest.set_sha256) {
                let set: GameplaySet = Self::load_at(
                    &soular_store::object_path(
                        &directory,
                        "gameplay-set.json",
                        manifest.set_sha256,
                    )?,
                    manifest.set_sha256,
                )?;
                if let Some(&hero) = set
                    .released_heroes
                    .iter()
                    .find(|id| !set.heroes.contains_key(id))
                {
                    return Err(DefinitionsError::MissingReleasedHero { path, hero });
                }
                Self::load_records(
                    &directory,
                    "heroes",
                    set.heroes
                        .iter()
                        .map(|(id, hero)| (id, hero.name.as_str(), hero.sha256)),
                    &mut inputs.heroes,
                    |hero| (&hero.id, hero.name.as_str()),
                )?;
                Self::load_records(
                    &directory,
                    "weapons",
                    set.weapons
                        .iter()
                        .map(|(name, &sha256)| (name, name.as_str(), sha256)),
                    &mut inputs.weapons,
                    |weapon| (&weapon.name, weapon.name.as_str()),
                )?;
                Self::load_records(
                    &directory,
                    "abilities",
                    set.definitions
                        .iter()
                        .map(|(name, &sha256)| (name, name.as_str(), sha256)),
                    &mut inputs.definitions,
                    |definition| (&definition.name, definition.name.as_str()),
                )?;
                entry.insert(set);
            }
            inputs.game_versions.insert(game_version, manifest);
        }
        if inputs.game_versions.is_empty() {
            return Err(DefinitionsError::NoGameplay);
        }
        Ok(inputs)
    }

    pub(crate) fn audit(
        &self,
        versions: &VersionTable,
    ) -> Result<(usize, Vec<PathBuf>), DefinitionsError> {
        if !self.directory().exists() {
            return Ok((0, Vec::new()));
        }
        let inputs = self.load(versions)?;
        let used: BTreeSet<_> = inputs
            .sets
            .keys()
            .map(|&hash| soular_store::object_path(&self.directory(), "gameplay-set.json", hash))
            .chain(inputs.heroes.iter().map(|(&hash, hero)| {
                soular_store::object_path(
                    &self.directory(),
                    &format!("heroes/{}.json", hero.name),
                    hash,
                )
            }))
            .chain(inputs.weapons.iter().map(|(&hash, weapon)| {
                soular_store::object_path(
                    &self.directory(),
                    &format!("weapons/{}.json", weapon.name),
                    hash,
                )
            }))
            .chain(inputs.definitions.iter().map(|(&hash, definition)| {
                soular_store::object_path(
                    &self.directory(),
                    &format!("abilities/{}.json", definition.name),
                    hash,
                )
            }))
            .collect::<Result<_, _>>()?;
        let paths = soular_store::files(&self.directory()).map_err(|source| {
            DefinitionsError::FileUnreadable {
                path: self.directory(),
                source,
            }
        })?;
        let stored_file_count = paths.len();
        let unused = paths
            .into_iter()
            .filter(|path| !used.contains(path))
            .collect();
        Ok((stored_file_count, unused))
    }

    fn directory(&self) -> PathBuf {
        self.stores.definitions().join("gameplay")
    }

    fn load_at<T: DeserializeOwned + Serialize>(
        path: &Path,
        sha256: Sha256,
    ) -> Result<T, DefinitionsError> {
        let bytes = soular_store::read_verified(path, sha256, None)?;
        canonical_value(path, &bytes)
    }

    fn load_records<'set, K, T>(
        directory: &Path,
        category: &str,
        references: impl IntoIterator<Item = (&'set K, &'set str, Sha256)>,
        records: &mut BTreeMap<Sha256, T>,
        identity: impl for<'a> Fn(&'a T) -> (&'a K, &'a str),
    ) -> Result<(), DefinitionsError>
    where
        K: Eq + 'set,
        T: DeserializeOwned + Serialize,
    {
        for (key, name, sha256) in references {
            let path =
                soular_store::object_path(directory, &format!("{category}/{name}.json"), sha256)?;
            let record = match records.entry(sha256) {
                Entry::Occupied(entry) => entry.into_mut(),
                Entry::Vacant(entry) => entry.insert(Self::load_at(&path, sha256)?),
            };
            if identity(record) != (key, name) {
                return Err(DefinitionsError::RecordIdentityMismatch { path });
            }
        }
        Ok(())
    }
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GameplayManifest {
    pub provenance: GameplayProvenance,
    pub set_sha256: Sha256,
}

#[derive(Debug, Default)]
pub struct StoredGameplay {
    pub game_versions: BTreeMap<GameVersion, GameplayManifest>,
    pub sets: BTreeMap<Sha256, GameplaySet>,
    pub heroes: BTreeMap<Sha256, GameplayHero>,
    pub weapons: BTreeMap<Sha256, GameplayWeapon>,
    pub definitions: BTreeMap<Sha256, GameplayDefinition>,
}

fn canonical_value<T: DeserializeOwned + Serialize>(
    path: &Path,
    bytes: &[u8],
) -> Result<T, DefinitionsError> {
    let value =
        serde_json::from_slice(bytes).map_err(|source| DefinitionsError::InvalidDataFile {
            path: path.to_path_buf(),
            source,
        })?;
    if canonical_json(&value)?.as_bytes() != bytes {
        return Err(DefinitionsError::NotCanonical {
            path: path.to_path_buf(),
        });
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use soular_test_support::{TemporaryDirectory, TestResult};

    use super::*;
    use crate::VersionEntry;

    #[test]
    fn stored_gameplay_records_require_matching_bytes_and_identity() -> TestResult {
        fn identity(hero: &GameplayHero) -> (&HeroId, &str) {
            (&hero.id, hero.name.as_str())
        }
        let directory = TemporaryDirectory::new("gameplay-store")?;
        let store = GameplayStore::new(directory.path());
        let hero = GameplayHero {
            low_health_override: None,
            id: HeroId(1),
            name: String::from("hero_inferno"),
            name_english: None,
            starting_stats: BTreeMap::new(),
            primary_weapon: None,
        };
        let sha256 = store.store("heroes/hero_inferno.json", &hero)?;
        let path =
            soular_store::object_path(&store.directory(), "heroes/hero_inferno.json", sha256)?;
        let mut records: BTreeMap<Sha256, GameplayHero> = BTreeMap::new();
        GameplayStore::load_records(
            &store.directory(),
            "heroes",
            [(&hero.id, "hero_inferno", sha256)],
            &mut records,
            identity,
        )?;
        let bad_id = GameplayStore::load_records(
            &store.directory(),
            "heroes",
            [(&HeroId(2), "hero_inferno", sha256)],
            &mut records,
            identity,
        );
        assert!(
            matches!(&bad_id, Err(DefinitionsError::RecordIdentityMismatch { path: found }) if *found == path),
            "{bad_id:?}"
        );

        soular_store::remove_object(&path)?;
        std::fs::write(&path, b"{}")?;
        assert!(matches!(
            GameplayStore::load_at::<GameplayHero>(&path, sha256),
            Err(DefinitionsError::StoreRead(
                soular_store::ReadError::Sha256Mismatch { .. }
            )),
        ));
        soular_store::remove_object(&path)?;
        assert!(matches!(
            GameplayStore::load_at::<GameplayHero>(&path, sha256),
            Err(DefinitionsError::StoreRead(
                soular_store::ReadError::MissingFile { .. }
            )),
        ));
        Ok(())
    }
    const DEPOT_MANIFEST: DepotManifestId =
        DepotManifestId::new(std::num::NonZeroU64::MIN.saturating_add(1));

    fn versions(
        root: &Path,
        game_versions: &[GameVersion],
    ) -> Result<VersionTable, DefinitionsError> {
        let sha256 = Sha256::from_content(b"test");
        let mut versions = VersionTable::default();
        for &game_version in game_versions {
            versions.write_entry(
                root,
                game_version,
                VersionEntry {
                    proto_set_sha256: sha256,
                    proto_source_sha256: sha256,
                    message_catalog_sha256: sha256,
                    message_sources_sha256: vec![sha256],
                    field_path_source_sha256: sha256,
                    type_set_sha256: sha256,
                    schema_bundle_sha256: sha256,
                    aliases_sha256: sha256,
                    library_manifest_id: DEPOT_MANIFEST,
                },
            )?;
        }
        Ok(versions)
    }

    fn provenance() -> GameplayProvenance {
        let sha256 = Sha256::from_content(b"test");
        GameplayProvenance {
            source_revision: 1,
            content_manifest_id: DepotManifestId::new(std::num::NonZeroU64::MIN),
            heroes_resource_sha256: sha256,
            abilities_resource_sha256: sha256,
        }
    }

    fn empty_set() -> Result<GameplaySet, &'static str> {
        Ok(GameplaySet {
            heroes: BTreeMap::new(),
            weapons: BTreeMap::new(),
            definitions: BTreeMap::new(),
            released_heroes: BTreeSet::new(),
            low_health: GameplayLowHealthRule::from_values([100., 200., 0.5, 0.25])
                .ok_or("invalid fixture")?,
        })
    }

    #[test]
    fn versions_without_gameplay_are_refused_as_having_no_gameplay() -> TestResult {
        let directory = TemporaryDirectory::new("gameplay-none")?;
        let versions = versions(directory.path(), &[GameVersion(6821)])?;
        let result = GameplayStore::new(directory.path()).load(&versions);
        assert!(
            matches!(result, Err(DefinitionsError::NoGameplay)),
            "{:?}",
            result.err()
        );
        Ok(())
    }

    #[test]
    fn a_released_hero_missing_from_its_set_is_refused() -> TestResult {
        let directory = TemporaryDirectory::new("gameplay-released-hero")?;
        let store = GameplayStore::new(directory.path());
        let game_version = GameVersion(6821);
        let versions = versions(directory.path(), &[game_version])?;
        let mut set = empty_set()?;
        set.released_heroes.insert(HeroId(1));
        store.write_version(game_version, provenance(), &set)?;
        let result = store.load(&versions);
        assert!(
            matches!(
                &result,
                Err(DefinitionsError::MissingReleasedHero { path, hero })
                    if *path == version_path(store.stores.root(), game_version) && *hero == HeroId(1)
            ),
            "{:?}",
            result.err()
        );
        Ok(())
    }

    #[test]
    fn a_stored_low_health_rule_with_its_minimum_above_its_maximum_is_refused() -> TestResult {
        let directory = TemporaryDirectory::new("gameplay-low-health")?;
        let store = GameplayStore::new(directory.path());
        let game_version = GameVersion(6821);
        let versions = versions(directory.path(), &[game_version])?;
        let valid = canonical_json(&empty_set()?)?;
        let invalid = valid.replace("\"min_health\": 100.0", "\"min_health\": 300.0");
        assert_ne!(invalid, valid);
        let set_sha256 = Sha256::from_content(invalid.as_bytes());
        let set_path =
            soular_store::object_path(&store.directory(), "gameplay-set.json", set_sha256)?;
        soular_store::write_once(&set_path, invalid.as_bytes())?;
        let manifest_path = version_path(store.stores.root(), game_version);
        let mut manifest = DefinitionsManifest::read(&manifest_path, game_version)?;
        manifest.gameplay = Some(GameplayManifest {
            provenance: provenance(),
            set_sha256,
        });
        soular_store::replace(&manifest_path, canonical_json(&manifest)?.as_bytes())?;
        let result = store.load(&versions);
        assert!(
            matches!(&result, Err(DefinitionsError::InvalidDataFile { path, .. }) if *path == set_path),
            "{:?}",
            result.err()
        );
        Ok(())
    }

    fn load_hero_named(
        stored_as: &str,
        named_as: &str,
    ) -> TestResult<(PathBuf, Result<StoredGameplay, DefinitionsError>)> {
        let directory = TemporaryDirectory::new("gameplay-hero-names")?;
        let store = GameplayStore::new(directory.path());
        let game_version = GameVersion(6821);
        let versions = versions(directory.path(), &[game_version])?;
        let hero = GameplayHero {
            low_health_override: None,
            id: HeroId(1),
            name: String::from("hero_inferno"),
            name_english: None,
            starting_stats: BTreeMap::new(),
            primary_weapon: None,
        };
        let sha256 = store.store(&format!("heroes/{stored_as}.json"), &hero)?;
        let mut set = empty_set()?;
        let name = named_as.to_owned();
        set.heroes
            .insert(hero.id, GameplayRecordReference { name, sha256 });
        store.write_version(game_version, provenance(), &set)?;
        let path = soular_store::object_path(
            &store.directory(),
            &format!("heroes/{named_as}.json"),
            sha256,
        )?;
        Ok((path, store.load(&versions)))
    }

    #[test]
    fn a_hero_record_is_read_at_the_name_its_set_gives() -> TestResult {
        let (misplaced, result) = load_hero_named("hero_atlas", "hero_atlas")?;
        assert!(
            matches!(&result, Err(DefinitionsError::RecordIdentityMismatch { path }) if *path == misplaced),
            "{:?}",
            result.err()
        );
        let (missing, result) = load_hero_named("hero_atlas", "hero_inferno")?;
        assert!(
            matches!(
                &result,
                Err(DefinitionsError::StoreRead(soular_store::ReadError::MissingFile { path })) if *path == missing
            ),
            "{:?}",
            result.err()
        );
        Ok(())
    }

    #[test]
    fn a_stored_number_reads_back_to_its_bits() -> TestResult {
        let path = Path::new("value.json");
        for number in [
            0.0,
            -0.0,
            0.1,
            f64::from(0.1_f32),
            0.300_000_000_000_000_04,
            1e-7,
            5e-324,
            f64::MIN_POSITIVE,
            f64::MAX,
            -1.797_693_134_862_315_7e308,
            4_620_693_217_682_128_896.0,
            1.0 / 3.0,
        ] {
            let json = canonical_json(&GameplayValue::Number(number))?;
            let read = canonical_value::<GameplayValue>(path, json.as_bytes())?;
            assert!(
                matches!(read, GameplayValue::Number(found) if found.to_bits() == number.to_bits()),
                "{json}"
            );
        }
        Ok(())
    }

    #[test]
    fn a_record_that_is_not_canonical_json_is_refused() -> TestResult {
        let coefficients = GameplayCoefficients {
            normal: Some(1.0),
            street_brawl: None,
        };
        let path = Path::new("coefficients.json");
        let mut bytes = canonical_json(&coefficients)?.into_bytes();
        canonical_value::<GameplayCoefficients>(path, &bytes)?;
        bytes.insert(0, b' ');
        let result = canonical_value::<GameplayCoefficients>(path, &bytes);
        assert!(
            matches!(&result, Err(DefinitionsError::NotCanonical { path: found }) if found == path),
            "{result:?}"
        );
        Ok(())
    }

    #[test]
    fn an_interrupted_version_write_keeps_published_game_versions_available_and_can_be_retried()
    -> TestResult {
        let directory = TemporaryDirectory::new("gameplay-interrupted")?;
        let store = GameplayStore::new(directory.path());
        let published = GameVersion(6821);
        let interrupted = GameVersion(6826);
        let versions = versions(directory.path(), &[published, interrupted])?;
        let set = empty_set()?;
        store.write_version(published, provenance(), &set)?;
        let expected = format!("{:?}", store.load(&versions)?);
        let manifest = version_path(store.stores.root(), interrupted);
        let partial = manifest.with_added_extension("partial");
        std::fs::write(&partial, b"{")?;

        assert_eq!(format!("{:?}", store.load(&versions)?), expected);
        assert_eq!(store.audit(&versions)?.1, [] as [PathBuf; 0]);

        store.write_version(interrupted, provenance(), &set)?;
        assert!(soular_store::is_partial(&partial) && partial.exists());
        assert_eq!(store.audit(&versions)?.1, [] as [PathBuf; 0]);
        let inputs = store.load(&versions)?;
        assert!(
            inputs
                .game_versions
                .keys()
                .copied()
                .eq([published, interrupted])
        );
        Ok(())
    }
}
