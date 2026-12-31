use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use soular_ids::{DepotManifestId, GameVersion, HeroId, Sha256};
use soular_store::Stores;

use crate::Value;
use crate::archive::{AssetsManifest, manifest_path};

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CatalogManifest {
    pub game_version: GameVersion,
    pub source_revision: u32,
    pub content_manifest_id: DepotManifestId,
    pub library_manifest_id: DepotManifestId,
    pub assets: BTreeMap<String, Sha256>,
    pub resources: BTreeMap<String, ResourceSource>,
    pub heroes: BTreeMap<HeroId, Sha256>,
    pub weapons: BTreeMap<String, Sha256>,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResourceSource {
    pub archive_path: String,
    pub offset_bytes: u64,
    pub size_bytes: u32,
    pub preload_size_bytes: usize,
    pub crc32: u32,
    pub resource_sha256: Sha256,
    pub value_sha256: Sha256,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HeroDefinition {
    pub id: HeroId,
    pub internal_name: String,
    #[serde(rename = "english_name")]
    pub name_english: Option<String>,
    pub starting_stats: BTreeMap<String, Value>,
    pub primary_weapon: Option<String>,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WeaponDefinition {
    pub internal_name: String,
    pub profiles: BTreeMap<String, Value>,
}

impl WeaponDefinition {
    pub fn primary_profile(&self) -> Option<&BTreeMap<String, Value>> {
        self.profiles.get("primary")?.as_object()
    }
}

#[derive(Debug)]
pub struct Catalog {
    root: PathBuf,
    manifest: CatalogManifest,
    heroes: BTreeMap<HeroId, HeroDefinition>,
    weapons: BTreeMap<String, WeaponDefinition>,
}

impl Catalog {
    pub fn open(root: impl AsRef<Path>, game_version: GameVersion) -> Result<Self, CatalogError> {
        let root = root.as_ref();
        let path = manifest_path(root, game_version);
        let manifest = AssetsManifest::open(root, game_version)?
            .catalog
            .ok_or_else(|| CatalogError::MissingSection {
                path: path.clone(),
                section: "catalog",
            })?;
        if manifest.game_version != game_version {
            return Err(CatalogError::InvalidManifest { path });
        }
        let hero_directory = Stores::new(root).catalog().join("heroes");
        let hero_paths: BTreeMap<_, _> = soular_store::files(&hero_directory)
            .map_err(|source| CatalogError::Read {
                path: hero_directory.clone(),
                source,
            })?
            .into_iter()
            .filter_map(|path| soular_store::object_digest(&path).map(|hash| (hash, path)))
            .collect();
        let mut heroes = BTreeMap::new();
        for (&id, &hash) in &manifest.heroes {
            let stored = hero_paths
                .get(&hash)
                .ok_or_else(|| CatalogError::InvalidManifest { path: path.clone() })?;
            let hero: HeroDefinition = read_object(stored, hash)?;
            if hero.id != id || *stored != catalog_path(root, "heroes", &hero.internal_name, hash)?
            {
                return Err(CatalogError::InvalidManifest { path });
            }
            heroes.insert(id, hero);
        }
        let mut weapons = BTreeMap::new();
        for (name, &hash) in &manifest.weapons {
            let weapon: WeaponDefinition =
                read_object(&catalog_path(root, "weapons", name, hash)?, hash)?;
            if &weapon.internal_name != name {
                return Err(CatalogError::InvalidManifest { path });
            }
            weapons.insert(name.clone(), weapon);
        }
        Ok(Self {
            root: root.to_path_buf(),
            manifest,
            heroes,
            weapons,
        })
    }

    pub fn manifest(&self) -> &CatalogManifest {
        &self.manifest
    }

    pub fn into_manifest(self) -> CatalogManifest {
        self.manifest
    }

    pub fn resource(&self, member_path: &str) -> Result<Option<Value>, CatalogError> {
        self.manifest
            .resources
            .get(member_path)
            .map(|source| {
                read_object(
                    &catalog_path(&self.root, "resources", member_path, source.value_sha256)?,
                    source.value_sha256,
                )
            })
            .transpose()
    }

    pub fn hero(&self, id: HeroId) -> Option<&HeroDefinition> {
        self.heroes.get(&id)
    }

    pub fn heroes(&self) -> impl Iterator<Item = &HeroDefinition> {
        self.heroes.values()
    }

    pub fn weapon(&self, internal_name: &str) -> Option<&WeaponDefinition> {
        self.weapons.get(internal_name)
    }

    pub fn weapons(&self) -> impl Iterator<Item = &WeaponDefinition> {
        self.weapons.values()
    }

    pub fn primary_weapon(&self, id: HeroId) -> Option<&WeaponDefinition> {
        self.weapon(self.hero(id)?.primary_weapon.as_deref()?)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum CatalogError {
    #[error(transparent)]
    InvalidObjectName(#[from] soular_store::InvalidObjectName),
    #[error(transparent)]
    StoreRead(#[from] soular_store::ReadError),
    #[error("cannot read catalog file {path}")]
    Read {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("invalid catalog JSON {path}")]
    Json {
        path: PathBuf,
        source: serde_json::Error,
    },
    #[error("catalog manifest {path} has conflicting or incomplete source identities")]
    InvalidManifest { path: PathBuf },
    #[error("catalog manifest {path} has no {section} section")]
    MissingSection {
        path: PathBuf,
        section: &'static str,
    },
}

pub fn catalog_path(
    root: &Path,
    category: &str,
    name: &str,
    hash: Sha256,
) -> Result<PathBuf, soular_store::InvalidObjectName> {
    soular_store::object_path(
        &Stores::new(root).catalog(),
        &format!("{category}/{name}.json"),
        hash,
    )
}

pub(crate) fn read_object<T: DeserializeOwned>(
    path: &Path,
    hash: Sha256,
) -> Result<T, CatalogError> {
    parse(path, &soular_store::read_verified(path, hash, None)?)
}

pub(crate) fn read(path: &Path) -> Result<Vec<u8>, CatalogError> {
    fs::read(path).map_err(|source| CatalogError::Read {
        path: path.to_path_buf(),
        source,
    })
}

pub(crate) fn parse<T: DeserializeOwned>(path: &Path, bytes: &[u8]) -> Result<T, CatalogError> {
    serde_json::from_slice(bytes).map_err(|source| CatalogError::Json {
        path: path.to_path_buf(),
        source,
    })
}

#[cfg(test)]
mod tests {
    use soular_test_support::{TemporaryDirectory, TestResult};

    use super::*;

    #[test]
    fn a_catalog_checks_the_build_and_the_definition_hash() -> TestResult {
        let directory = TemporaryDirectory::new("gameplay-catalog")?;
        let root = &directory.path();
        let hero = HeroDefinition {
            id: HeroId(1),
            internal_name: "hero_example".to_owned(),
            name_english: None,
            starting_stats: BTreeMap::from([("EMaxHealth".to_owned(), Value::Int32(600))]),
            primary_weapon: None,
        };
        let bytes = serde_json::to_vec(&hero)?;
        let hash = Sha256::from_content(&bytes);
        let object = catalog_path(root, "heroes", &hero.internal_name, hash)?;
        fs::create_dir_all(object.parent().ok_or("no object directory")?)?;
        fs::write(&object, bytes)?;
        let manifest = CatalogManifest {
            game_version: GameVersion(1),
            source_revision: 1,
            content_manifest_id: "2".parse()?,
            library_manifest_id: "3".parse()?,
            assets: BTreeMap::new(),
            resources: BTreeMap::new(),
            heroes: BTreeMap::from([(hero.id, hash)]),
            weapons: BTreeMap::new(),
        };
        let mut archive = AssetsManifest::new(GameVersion(1), "2".parse()?, BTreeMap::new());
        archive.catalog = Some(manifest);
        let bytes = serde_json::to_vec(&archive)?;
        for version in [GameVersion(1), GameVersion(2)] {
            let file = manifest_path(root, version);
            fs::create_dir_all(file.parent().ok_or("no manifest directory")?)?;
            fs::write(file, &bytes)?;
        }
        assert_eq!(
            Catalog::open(root, GameVersion(1))?.hero(hero.id),
            Some(&hero)
        );
        assert!(matches!(
            Catalog::open(root, GameVersion(2)),
            Err(CatalogError::InvalidManifest { .. })
        ));

        fs::write(object, b"{}")?;
        assert!(matches!(
            Catalog::open(root, GameVersion(1)),
            Err(CatalogError::StoreRead(
                soular_store::ReadError::Sha256Mismatch { .. }
            ))
        ));
        Ok(())
    }

    #[test]
    fn an_assets_manifest_id_with_a_leading_zero_is_refused() -> TestResult {
        let directory = TemporaryDirectory::new("game-data-leading-zero")?;
        let root = directory.path();
        let path = manifest_path(root, GameVersion(1));
        fs::create_dir_all(path.parent().ok_or("no manifest directory")?)?;
        let depot = crate::archive::CONTENT_DEPOT_ID;
        for (manifest_id, is_valid) in [("2", true), ("02", false)] {
            fs::write(
                &path,
                format!(
                    r#"{{"game_version": 1, "depot_id": "{depot}", "manifest_id": "{manifest_id}", "files": {{}}}}"#
                ),
            )?;
            let result = AssetsManifest::open(root, GameVersion(1));
            assert_eq!(result.is_ok(), is_valid, "{manifest_id}: {result:?}");
        }
        Ok(())
    }
}
