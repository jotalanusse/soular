use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use soular_ids::{DepotManifestId, GameVersion, Sha256};
use soular_store::{ManifestKind, Stores};

use crate::store::{DataKind, GameDataStore, StoredFile, canonical_json};
use crate::{DefinitionsError, ProtoSetProblem};

/// The oldest game version soular supports. An older version is refused.
pub const OLDEST_SUPPORTED_GAME_VERSION: GameVersion = GameVersion(6711);

const PATH_SEPARATOR: char = '/';

/// A proto set as stored in `replay/proto-sets/`: every proto file of the set by
/// its path relative to the set, with the store files of its descriptor and text.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProtoSetBundle {
    pub files: BTreeMap<String, ProtoFileReference>,
}

impl ProtoSetBundle {
    /// Reads a proto set bundle and checks every path.
    pub fn from_store(store: &GameDataStore, sha256: &Sha256) -> Result<Self, DefinitionsError> {
        let bundle: Self = store.read_json(DataKind::ProtoSet, sha256)?;
        bundle.check_paths()?;
        Ok(bundle)
    }

    /// Writes the bundle to a store, after checking every path.
    pub fn write_to_store(&self, store: &GameDataStore) -> Result<StoredFile, DefinitionsError> {
        self.check_paths()?;
        store.write(DataKind::ProtoSet, canonical_json(self)?.as_bytes())
    }

    fn check_paths(&self) -> Result<(), DefinitionsError> {
        for path in self.files.keys() {
            check_relative_path(path)?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProtoFileReference {
    pub descriptor_sha256: Sha256,
    pub text_sha256: Sha256,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SchemaBundle {
    pub send_tables_sha256: Sha256,
    pub field_types_sha256: Sha256,
}

impl SchemaBundle {
    pub fn from_store(store: &GameDataStore, sha256: &Sha256) -> Result<Self, DefinitionsError> {
        store.read_json(DataKind::SchemaBundle, sha256)
    }

    pub fn write_to_store(&self, store: &GameDataStore) -> Result<StoredFile, DefinitionsError> {
        store.write(DataKind::SchemaBundle, canonical_json(self)?.as_bytes())
    }
}

/// The replay section of one game version's `versions/<game version>/definitions.json`:
/// the store files and bundles of its data and the depot manifest its game libraries
/// came from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VersionEntry {
    pub proto_set_sha256: Sha256,
    /// Exact native source evidence.
    pub proto_source_sha256: Sha256,
    pub message_catalog_sha256: Sha256,
    pub message_sources_sha256: Vec<Sha256>,
    pub field_path_source_sha256: Sha256,
    pub type_set_sha256: Sha256,
    pub schema_bundle_sha256: Sha256,
    pub aliases_sha256: Sha256,
    /// The manifest of depot `1422452` its game libraries were downloaded from.
    #[serde(rename = "depot_manifest")]
    pub library_manifest_id: DepotManifestId,
}

impl VersionEntry {
    pub fn to_json(&self) -> Result<String, DefinitionsError> {
        canonical_json(self)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VersionTable {
    entries: BTreeMap<GameVersion, VersionEntry>,
}

impl VersionTable {
    /// Reads the version table of a stores root; empty when it has none yet. Only
    /// `versions/<game version>/definitions.json` files are read.
    pub fn from_directory(root: &Path) -> Result<Self, DefinitionsError> {
        let stores = Stores::new(root);
        let paths = stores
            .manifests(ManifestKind::Definitions)
            .map_err(|source| DefinitionsError::FileUnreadable {
                path: stores.versions(),
                source,
            })?;
        let mut entries = BTreeMap::new();
        for (game_version, path) in paths {
            entries.insert(
                game_version,
                DefinitionsManifest::read(&path, game_version)?.replay,
            );
        }
        Ok(Self { entries })
    }

    /// Every version with its data, ascending.
    pub fn entries(&self) -> &BTreeMap<GameVersion, VersionEntry> {
        &self.entries
    }

    /// The data of a version; `None` when it was not imported.
    pub fn get(&self, game_version: GameVersion) -> Option<&VersionEntry> {
        self.entries.get(&game_version)
    }

    /// Writes the file of one version into a game data directory, replacing an earlier
    /// one, and adds it to the table.
    pub fn write_entry(
        &mut self,
        root: &Path,
        game_version: GameVersion,
        entry: VersionEntry,
    ) -> Result<(), DefinitionsError> {
        let path = version_path(root, game_version);
        let gameplay = if path.is_file() {
            DefinitionsManifest::read(&path, game_version)?.gameplay
        } else {
            None
        };
        let manifest = DefinitionsManifest {
            game_version,
            replay: entry.clone(),
            gameplay,
        };
        soular_store::replace(&path, canonical_json(&manifest)?.as_bytes())?;
        self.entries.insert(game_version, entry);
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataModule {
    /// The module name: `v` and the first game version that uses the data, such as
    /// `v6711`.
    pub module_name: String,
    pub sha256: Sha256,
    /// The game versions that use it, ascending.
    pub game_versions: Vec<GameVersion>,
}

/// A proto set module: one descriptor bundle with the message catalog its game versions
/// share.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProtoSetModule {
    pub module: DataModule,
    pub message_catalog_sha256: Sha256,
}

#[derive(Debug, Clone)]
pub struct GameData {
    pub store: GameDataStore,
    pub versions: VersionTable,
    /// Runtime proto modules grouped by descriptor bundle and message catalog, oldest first.
    pub proto_sets: Vec<ProtoSetModule>,
    /// Every type set a version uses, oldest first.
    pub type_sets: Vec<DataModule>,
    /// Every entity schema a version uses, oldest first.
    pub schemas: Vec<DataModule>,
}

impl GameData {
    pub fn from_directory(root: &Path) -> Result<Self, DefinitionsError> {
        let versions = VersionTable::from_directory(root)?;
        if versions.entries.is_empty() {
            return Err(DefinitionsError::NoGameVersions);
        }
        if let Some(game_version) = versions
            .entries
            .keys()
            .find(|game_version| **game_version < OLDEST_SUPPORTED_GAME_VERSION)
        {
            return Err(DefinitionsError::UnsupportedGameVersion {
                game_version: *game_version,
                oldest: OLDEST_SUPPORTED_GAME_VERSION,
            });
        }
        Ok(Self {
            store: GameDataStore::new(root),
            proto_sets: modules(&versions, |entry| {
                (entry.proto_set_sha256, entry.message_catalog_sha256)
            })
            .map(|(module, message_catalog_sha256)| ProtoSetModule {
                module,
                message_catalog_sha256,
            })
            .collect(),
            type_sets: modules(&versions, |entry| (entry.type_set_sha256, ()))
                .map(|(module, ())| module)
                .collect(),
            schemas: modules(&versions, |entry| (entry.schema_bundle_sha256, ()))
                .map(|(module, ())| module)
                .collect(),
            versions,
        })
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DefinitionsManifest {
    pub(crate) game_version: GameVersion,
    pub(crate) replay: VersionEntry,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) gameplay: Option<crate::gameplay::GameplayManifest>,
}

impl DefinitionsManifest {
    pub(crate) fn read(path: &Path, game_version: GameVersion) -> Result<Self, DefinitionsError> {
        let bytes = std::fs::read(path).map_err(|source| DefinitionsError::FileUnreadable {
            path: path.to_path_buf(),
            source,
        })?;
        let manifest: Self =
            serde_json::from_slice(&bytes).map_err(|source| DefinitionsError::InvalidDataFile {
                path: path.to_path_buf(),
                source,
            })?;
        if manifest.game_version != game_version {
            return Err(DefinitionsError::GameVersionMismatch {
                path: path.to_path_buf(),
                expected: game_version,
                found: manifest.game_version,
            });
        }
        Ok(manifest)
    }
}

pub fn version_path(root: &Path, game_version: GameVersion) -> PathBuf {
    Stores::new(root).manifest(game_version, ManifestKind::Definitions)
}

pub fn module_name(game_version: GameVersion) -> String {
    format!("v{game_version}")
}

fn modules<Key: Copy + Ord>(
    versions: &VersionTable,
    key_of: fn(&VersionEntry) -> (Sha256, Key),
) -> impl Iterator<Item = (DataModule, Key)> {
    let mut modules: Vec<(DataModule, Key)> = Vec::new();
    let mut positions: BTreeMap<(Sha256, Key), usize> = BTreeMap::new();
    for (game_version, entry) in &versions.entries {
        let key = key_of(entry);
        if let Some(position) = positions.get(&key) {
            modules[*position].0.game_versions.push(*game_version);
            continue;
        }
        positions.insert(key, modules.len());
        let module = DataModule {
            module_name: module_name(*game_version),
            sha256: key.0,
            game_versions: vec![*game_version],
        };
        modules.push((module, key.1));
    }
    modules.into_iter()
}

fn check_relative_path(path: &str) -> Result<(), DefinitionsError> {
    let is_valid = !path.is_empty()
        && !path.contains('\\')
        && path
            .split(PATH_SEPARATOR)
            .all(|segment| !segment.is_empty() && segment != "." && segment != "..");
    if is_valid {
        Ok(())
    } else {
        Err(DefinitionsError::from(ProtoSetProblem::InvalidProtoPath {
            path: path.to_owned(),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use soular_test_support::TemporaryDirectory;

    fn sha256(content: &str) -> Sha256 {
        Sha256::from_content(content.as_bytes())
    }

    fn entry(proto_set: &str) -> VersionEntry {
        VersionEntry {
            proto_set_sha256: sha256(proto_set),
            proto_source_sha256: sha256("proto source"),
            message_catalog_sha256: sha256("message catalog"),
            message_sources_sha256: vec![sha256("message source")],
            field_path_source_sha256: sha256("field path source"),
            type_set_sha256: sha256("types"),
            schema_bundle_sha256: sha256("schema"),
            aliases_sha256: sha256("aliases"),
            library_manifest_id: "7517640817608725397".parse().unwrap(),
        }
    }

    #[test]
    fn a_written_version_table_reads_back_the_same() -> Result<(), DefinitionsError> {
        let scratch = TemporaryDirectory::new("definitions-data-table").unwrap();
        let mut table = VersionTable::default();
        table.write_entry(scratch.path(), GameVersion(6821), entry("a"))?;
        table.write_entry(scratch.path(), GameVersion(6805), entry("b"))?;
        assert_eq!(VersionTable::from_directory(scratch.path())?, table);
        Ok(())
    }

    #[test]
    fn a_version_file_not_named_by_a_game_version_is_refused() -> Result<(), DefinitionsError> {
        let scratch = TemporaryDirectory::new("definitions-data-misnamed").unwrap();
        let mut table = VersionTable::default();
        table.write_entry(scratch.path(), GameVersion(6821), entry("a"))?;
        let misnamed = Stores::new(scratch.path())
            .versions()
            .join("06821/definitions.json");
        std::fs::create_dir_all(misnamed.parent().unwrap()).unwrap();
        std::fs::copy(version_path(scratch.path(), GameVersion(6821)), &misnamed).map_err(
            |source| DefinitionsError::FileUnwritable {
                path: misnamed.clone(),
                source,
            },
        )?;
        assert!(matches!(
            VersionTable::from_directory(scratch.path()),
            Err(DefinitionsError::FileUnreadable { .. })
        ));
        Ok(())
    }

    #[test]
    fn a_library_manifest_id_with_a_leading_zero_is_refused() -> soular_test_support::TestResult {
        let scratch = TemporaryDirectory::new("definitions-data-leading-zero")?;
        VersionTable::default().write_entry(scratch.path(), GameVersion(6821), entry("a"))?;
        let path = version_path(scratch.path(), GameVersion(6821));
        let text = std::fs::read_to_string(&path)?;
        let padded = text.replace("\"7517640817608725397\"", "\"07517640817608725397\"");
        assert_ne!(padded, text);
        std::fs::write(&path, padded)?;
        let result = VersionTable::from_directory(scratch.path());
        assert!(
            matches!(&result, Err(DefinitionsError::InvalidDataFile { path: found, .. }) if *found == path),
            "{result:?}"
        );
        Ok(())
    }

    #[test]
    fn versions_with_equal_data_share_a_module_named_after_the_first()
    -> Result<(), DefinitionsError> {
        let scratch = TemporaryDirectory::new("definitions-data-modules").unwrap();
        let mut table = VersionTable::default();
        for (game_version, proto_set) in [(6805, "a"), (6812, "b"), (6821, "a")] {
            table.write_entry(scratch.path(), GameVersion(game_version), entry(proto_set))?;
        }
        let game_data = GameData::from_directory(scratch.path())?;
        let proto_sets: Vec<(&str, Vec<GameVersion>)> = game_data
            .proto_sets
            .iter()
            .map(|proto_set| {
                let module = &proto_set.module;
                (module.module_name.as_str(), module.game_versions.clone())
            })
            .collect();
        assert_eq!(
            proto_sets,
            [
                ("v6805", vec![GameVersion(6805), GameVersion(6821)]),
                ("v6812", vec![GameVersion(6812)])
            ]
        );
        assert_eq!(game_data.type_sets.len(), 1);
        Ok(())
    }

    #[test]
    fn equal_descriptors_with_different_catalogs_need_distinct_modules()
    -> soular_test_support::TestResult {
        let scratch = TemporaryDirectory::new("definitions-catalog-modules")?;
        let mut table = VersionTable::default();
        for (version, catalog) in [(6805, 1), (6812, 2), (6821, 1)] {
            let mut entry = entry("a");
            entry.message_catalog_sha256 = Sha256::from_bytes([catalog; 32]);
            table.write_entry(scratch.path(), GameVersion(version), entry)?;
        }
        let data = GameData::from_directory(scratch.path())?;
        assert_eq!(data.proto_sets.len(), 2);
        let [first, second] = [&data.proto_sets[0], &data.proto_sets[1]];
        assert_eq!(first.module.sha256, second.module.sha256);
        assert_eq!(
            first.module.game_versions,
            [GameVersion(6805), GameVersion(6821)]
        );
        assert_eq!(first.message_catalog_sha256, Sha256::from_bytes([1; 32]));
        assert_eq!(second.message_catalog_sha256, Sha256::from_bytes([2; 32]));
        assert_eq!(data.type_sets.len(), 1);
        Ok(())
    }

    #[test]
    fn a_version_older_than_the_oldest_supported_one_is_refused() -> Result<(), DefinitionsError> {
        let scratch = TemporaryDirectory::new("definitions-data-unsupported").unwrap();
        let mut table = VersionTable::default();
        table.write_entry(scratch.path(), OLDEST_SUPPORTED_GAME_VERSION, entry("a"))?;
        assert!(GameData::from_directory(scratch.path()).is_ok());
        let older = GameVersion(OLDEST_SUPPORTED_GAME_VERSION.0 - 1);
        table.write_entry(scratch.path(), older, entry("a"))?;
        assert!(matches!(
            GameData::from_directory(scratch.path()),
            Err(DefinitionsError::UnsupportedGameVersion { game_version, .. }) if game_version == older
        ));
        Ok(())
    }

    #[test]
    fn a_definitions_manifest_of_another_game_version_is_a_version_mismatch()
    -> Result<(), DefinitionsError> {
        let scratch = TemporaryDirectory::new("definitions-data-version-mismatch").unwrap();
        let mut table = VersionTable::default();
        table.write_entry(scratch.path(), GameVersion(6821), entry("a"))?;
        let path = version_path(scratch.path(), GameVersion(6821));
        let result = DefinitionsManifest::read(&path, GameVersion(6805));
        assert!(
            matches!(
                &result,
                Err(DefinitionsError::GameVersionMismatch { path: found_path, expected, found })
                    if *found_path == path && *expected == GameVersion(6805) && *found == GameVersion(6821)
            ),
            "{result:?}"
        );
        Ok(())
    }

    #[test]
    fn a_proto_path_that_leaves_its_directory_is_refused() {
        for path in [
            "",
            "/demo.proto",
            "../demo.proto",
            "google//descriptor.proto",
            "google/./descriptor.proto",
            "google\\descriptor.proto",
        ] {
            assert!(
                matches!(
                    check_relative_path(path),
                    Err(DefinitionsError::ProtoSet(
                        ProtoSetProblem::InvalidProtoPath { .. }
                    ))
                ),
                "{path}"
            );
        }
        assert!(check_relative_path("google/protobuf/descriptor.proto").is_ok());
    }
}
