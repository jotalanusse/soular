use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use soular_ids::{DepotId, DepotManifestId, GameVersion, HeroId, Sha256};
use soular_store::Stores;

use crate::archive::{AssetsManifest, StoredAsset, manifest_path};
use crate::catalog::{CatalogError, read_object};
use crate::{DefinitionIcon, HeroArt, ObjectiveIcon};

const BASE_LOCALE: &str = "english";

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PresentationManifest {
    pub game_version: GameVersion,
    pub source_revision: u32,
    pub content_manifest_id: DepotManifestId,
    pub packages: BTreeMap<String, Sha256>,
    pub sources: BTreeMap<String, PresentationSource>,
    pub bindings_sha256: Sha256,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PresentationLocaleManifest {
    pub game_version: GameVersion,
    pub content_manifest_id: DepotManifestId,
    pub depot_id: DepotId,
    pub locale_manifest_id: DepotManifestId,
    pub packages: BTreeMap<String, Sha256>,
    pub sources: BTreeMap<String, PresentationSource>,
}

pub type PresentationSource = StoredAsset;

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PresentationPackage {
    pub index_sha256: Sha256,
    pub locale: Option<String>,
    pub members: BTreeMap<String, PresentationMember>,
}

impl PresentationPackage {
    fn has_verified_extents(
        &self,
        name: &str,
        sources: &BTreeMap<String, PresentationSource>,
    ) -> bool {
        sources
            .get(name)
            .is_some_and(|source| source.sha256 == self.index_sha256)
            && self.members.values().all(|member| {
                let shard;
                let path = if let Some(number) = member.archive_index {
                    let Some(prefix) = name.strip_suffix("_dir.vpk") else {
                        return false;
                    };
                    shard = format!("{prefix}_{number:03}.vpk");
                    &shard
                } else {
                    name
                };
                sources.get(path).is_some_and(|source| {
                    source.sha256 == member.archive_sha256
                        && (member.archive_size_bytes == 0
                            || member
                                .offset_bytes
                                .checked_add(u64::from(member.archive_size_bytes))
                                .is_some_and(|end_bytes| end_bytes <= source.size_bytes))
                })
            })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PresentationMember {
    #[serde(skip)]
    pub path: String,
    pub kind: PresentationKind,
    pub payload_sha256: Sha256,
    pub archive_sha256: Sha256,
    pub archive_index: Option<u16>,
    pub offset_bytes: u64,
    pub archive_size_bytes: u32,
    pub preload_size_bytes: u16,
    pub crc32: u32,
}

impl PresentationMember {
    pub fn size_bytes(&self) -> u64 {
        u64::from(self.preload_size_bytes) + u64::from(self.archive_size_bytes)
    }

    pub fn read(&self, root: &Path) -> Result<Vec<u8>, CatalogError> {
        Ok(soular_store::read_verified(
            &payload_path(root, &self.path, self.payload_sha256)?,
            self.payload_sha256,
            Some(self.size_bytes()),
        )?)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PresentationKind {
    Texture,
    Vector,
    Image,
    Material,
    Layout,
    Style,
    Script,
    DynamicImages,
    Map,
    MapEntities,
    Definition,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PresentationBindings {
    pub heroes: BTreeMap<HeroId, BTreeMap<HeroArt, PresentationBinding>>,
    pub definitions: BTreeMap<String, BTreeMap<DefinitionIcon, PresentationBinding>>,
    pub minimaps: BTreeMap<String, PresentationBinding>,
    pub minimap_styles: BTreeMap<String, Vec<PresentationBinding>>,
    pub maps: BTreeMap<String, PresentationMap>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PresentationMap {
    pub package: String,
    pub entities: String,
    pub placement_data: MapPlacementData,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case", deny_unknown_fields)]
pub enum MapPlacementData {
    Decoded {
        bounds: Option<[[f64; 2]; 2]>,
        placements: Vec<MapPlacement>,
    },
    UnsupportedFormat,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MapPlacement {
    pub class_name: String,
    pub subclass_name: Option<String>,
    pub world_position: [f64; 3],
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PresentationBinding {
    pub declaring_member: String,
    pub field: String,
    pub authored_path: String,
    pub target: Option<PresentationTarget>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PresentationTarget {
    pub package: String,
    pub member: String,
}

#[derive(Debug)]
pub struct PresentationCatalog {
    root: PathBuf,
    manifest: PresentationManifest,
    packages: BTreeMap<String, PresentationPackage>,
    bindings: PresentationBindings,
    locales: Option<PresentationLocaleManifest>,
}

impl PresentationCatalog {
    pub fn open(root: impl AsRef<Path>, game_version: GameVersion) -> Result<Self, CatalogError> {
        let root = root.as_ref();
        let path = manifest_path(root, game_version);
        let assets = AssetsManifest::open(root, game_version)?;
        let manifest = assets
            .presentation
            .ok_or_else(|| CatalogError::MissingSection {
                path: path.clone(),
                section: "presentation",
            })?;
        let locales = assets.presentation_locales;
        if manifest.game_version != game_version || manifest.packages.is_empty() {
            return Err(CatalogError::InvalidManifest { path });
        }

        if locales.as_ref().is_some_and(|locales| {
            locales.game_version != game_version
                || locales.content_manifest_id != manifest.content_manifest_id
                || locales
                    .packages
                    .keys()
                    .any(|name| manifest.packages.contains_key(name))
        }) {
            return Err(CatalogError::InvalidManifest { path });
        }
        let packages = manifest
            .packages
            .iter()
            .chain(locales.iter().flat_map(|locales| &locales.packages))
            .map(|(name, &hash)| {
                let mut package: PresentationPackage =
                    read_object(&package_path(root, name, hash)?, hash)?;
                for (path, member) in &mut package.members {
                    member.path.clone_from(path);
                }
                Ok((name.clone(), package))
            })
            .collect::<Result<BTreeMap<_, _>, CatalogError>>()?;
        if packages.iter().any(|(name, package)| {
            let sources = if let Some(locales) = locales
                .as_ref()
                .filter(|locales| locales.packages.contains_key(name))
            {
                &locales.sources
            } else {
                &manifest.sources
            };
            !package.has_verified_extents(name, sources)
        }) {
            return Err(CatalogError::InvalidManifest { path });
        }
        let bindings: PresentationBindings = read_object(
            &bindings_path(root, manifest.bindings_sha256),
            manifest.bindings_sha256,
        )?;
        let catalog = Self {
            root: root.to_path_buf(),
            manifest,
            packages,
            bindings,
            locales,
        };
        if catalog
            .bindings
            .heroes
            .values()
            .flat_map(BTreeMap::values)
            .chain(
                catalog
                    .bindings
                    .definitions
                    .values()
                    .flat_map(BTreeMap::values),
            )
            .chain(catalog.bindings.minimaps.values())
            .chain(catalog.bindings.minimap_styles.values().flatten())
            .filter_map(|binding| binding.target.as_ref())
            .any(|target| catalog.member(&target.package, &target.member).is_none())
            || catalog
                .bindings
                .maps
                .values()
                .any(|map| catalog.member(&map.package, &map.entities).is_none())
        {
            return Err(CatalogError::InvalidManifest { path });
        }
        Ok(catalog)
    }

    pub fn manifest(&self) -> &PresentationManifest {
        &self.manifest
    }

    pub fn locale_manifest(&self) -> Option<&PresentationLocaleManifest> {
        self.locales.as_ref()
    }

    pub fn locales(&self) -> impl Iterator<Item = &str> {
        self.packages
            .values()
            .filter_map(|package| package.locale.as_deref())
    }

    pub fn packages(&self) -> &BTreeMap<String, PresentationPackage> {
        &self.packages
    }

    pub fn bindings(&self) -> &PresentationBindings {
        &self.bindings
    }

    pub fn hero_art(&self, hero: HeroId, art: HeroArt) -> Option<&PresentationBinding> {
        self.bindings.heroes.get(&hero)?.get(&art)
    }

    pub fn definition_icon(&self, name: &str, art: DefinitionIcon) -> Option<&PresentationBinding> {
        self.bindings.definitions.get(name)?.get(&art)
    }

    pub fn minimap(&self, name: &str) -> Option<&PresentationBinding> {
        self.bindings.minimaps.get(name)
    }

    pub fn minimap_style(&self, selector: &str) -> Option<&[PresentationBinding]> {
        self.bindings
            .minimap_styles
            .get(selector)
            .map(Vec::as_slice)
    }

    pub fn objective_icon(&self, icon: ObjectiveIcon) -> Option<&PresentationMember> {
        let [binding] = self.minimap_style(icon.minimap_selector())? else {
            return None;
        };
        self.resolve(binding, None)
    }

    pub fn map(&self, name: &str) -> Option<&PresentationMap> {
        self.bindings.maps.get(name)
    }

    pub fn member(&self, package: &str, path: &str) -> Option<&PresentationMember> {
        self.packages.get(package)?.members.get(path)
    }

    pub fn resolve(
        &self,
        binding: &PresentationBinding,
        locale: Option<&str>,
    ) -> Option<&PresentationMember> {
        let target = binding.target.as_ref()?;
        if let Some(locale) = locale.filter(|&locale| locale != BASE_LOCALE) {
            let mut packages = self
                .packages
                .values()
                .filter(|package| package.locale.as_deref() == Some(locale));
            let package = packages.next()?;
            if packages.next().is_some() {
                return None;
            }
            if let Some(member) = package.members.get(&target.member) {
                return Some(member);
            }
        }
        self.member(&target.package, &target.member)
    }

    pub fn read(&self, member: &PresentationMember) -> Result<Vec<u8>, CatalogError> {
        member.read(&self.root)
    }
}

pub fn payload_directory(
    root: &Path,
    name: &str,
) -> Result<PathBuf, soular_store::InvalidObjectName> {
    soular_store::object_directory(&Stores::new(root).asset_members(), name)
}

pub fn payload_path(
    root: &Path,
    name: &str,
    hash: Sha256,
) -> Result<PathBuf, soular_store::InvalidObjectName> {
    Ok(payload_directory(root, name)?.join(hash.to_string()))
}

pub fn package_path(
    root: &Path,
    name: &str,
    hash: Sha256,
) -> Result<PathBuf, soular_store::InvalidObjectName> {
    soular_store::object_path(
        &Stores::new(root).presentation().join("packages"),
        &format!("{name}.json"),
        hash,
    )
}

pub fn bindings_path(root: &Path, hash: Sha256) -> PathBuf {
    Stores::new(root)
        .presentation()
        .join("bindings.json")
        .join(hash.to_string())
}

#[cfg(test)]
mod tests {
    use std::fs;

    use soular_test_support::{TemporaryDirectory, TestResult};

    use super::*;

    #[test]
    fn art_lookup_uses_the_exact_build_locale_and_verified_payload() -> TestResult {
        let directory = TemporaryDirectory::new("presentation-catalog")?;
        let root = &directory.path();
        let version = GameVersion(6860);
        let package_name = "game/citadel/pak01_dir.vpk";
        let locale_name = "game/citadel_french/pak01_dir.vpk";
        let member_name = "panorama/images/heroes/portrait.vtex_c";
        let base_bytes = b"base image";
        let locale_bytes = b"localized image";
        let (base_package, base_source, base_payload) =
            package(root, package_name, member_name, base_bytes, None)?;
        let (locale_package, locale_source, _) =
            package(root, locale_name, member_name, locale_bytes, Some("french"))?;
        let bindings = PresentationBindings {
            heroes: BTreeMap::from([(
                HeroId(6),
                BTreeMap::from([(
                    HeroArt::LocalizedLogo,
                    PresentationBinding {
                        declaring_member: "scripts/heroes.vdata_c".to_owned(),
                        field: "m_strLogoImageLocalized".to_owned(),
                        authored_path: "s2r://panorama/images/heroes/portrait.vtex".to_owned(),
                        target: Some(PresentationTarget {
                            package: package_name.to_owned(),
                            member: member_name.to_owned(),
                        }),
                    },
                )]),
            )]),
            ..PresentationBindings::default()
        };
        let manifest = PresentationManifest {
            game_version: version,
            source_revision: 1,
            content_manifest_id: "123".parse()?,
            packages: BTreeMap::from([(package_name.to_owned(), base_package)]),
            sources: BTreeMap::from([(package_name.to_owned(), base_source)]),
            bindings_sha256: object(&bindings, |hash| Ok(bindings_path(root, hash)))?,
        };
        let locale = PresentationLocaleManifest {
            game_version: version,
            content_manifest_id: "123".parse()?,
            depot_id: crate::LOCALE_DEPOT_ID,
            locale_manifest_id: "456".parse()?,
            packages: BTreeMap::from([(locale_name.to_owned(), locale_package)]),
            sources: BTreeMap::from([(locale_name.to_owned(), locale_source)]),
        };
        let mut assets = AssetsManifest::new(version, "123".parse()?, BTreeMap::new());
        assets.presentation = Some(manifest);
        assets.presentation_locales = Some(locale);
        write(&manifest_path(root, version), &serde_json::to_vec(&assets)?)?;

        let catalog = PresentationCatalog::open(directory.path(), version)?;
        let binding = catalog
            .hero_art(HeroId(6), HeroArt::LocalizedLogo)
            .ok_or("missing logo")?;
        let base = catalog
            .resolve(binding, Some(BASE_LOCALE))
            .ok_or("missing base image")?;
        assert_eq!(catalog.read(base)?, base_bytes);
        let localized = catalog
            .resolve(binding, Some("french"))
            .ok_or("missing locale image")?;
        assert_eq!(catalog.read(localized)?, locale_bytes);
        assert!(catalog.resolve(binding, Some("russian")).is_none());
        assert!(catalog.hero_art(HeroId(6), HeroArt::GloatCard).is_none());

        fs::write(
            payload_path(root, member_name, base_payload)?,
            b"bad  image",
        )?;
        assert!(matches!(
            catalog.read(base),
            Err(CatalogError::StoreRead(
                soular_store::ReadError::Sha256Mismatch { .. }
            ))
        ));
        let wrong_version = GameVersion(version.0 + 1);
        write(
            &manifest_path(root, wrong_version),
            &serde_json::to_vec(&assets)?,
        )?;
        assert!(matches!(
            PresentationCatalog::open(directory.path(), wrong_version),
            Err(CatalogError::InvalidManifest { .. })
        ));
        Ok(())
    }

    fn package(
        root: &Path,
        package_name: &str,
        member_name: &str,
        bytes: &[u8],
        locale: Option<&str>,
    ) -> TestResult<(Sha256, PresentationSource, Sha256)> {
        let payload = Sha256::from_content(bytes);
        write(&payload_path(root, member_name, payload)?, bytes)?;
        let source = PresentationSource {
            sha256: Sha256::from_content(locale.unwrap_or("base").as_bytes()),
            size_bytes: 1024,
        };
        let package = PresentationPackage {
            index_sha256: source.sha256,
            locale: locale.map(str::to_owned),
            members: BTreeMap::from([(
                member_name.to_owned(),
                PresentationMember {
                    path: member_name.to_owned(),
                    kind: PresentationKind::Texture,
                    payload_sha256: payload,
                    archive_sha256: source.sha256,
                    archive_index: None,
                    offset_bytes: 10,
                    archive_size_bytes: bytes.len().try_into()?,
                    preload_size_bytes: 0,
                    crc32: 0,
                },
            )]),
        };
        Ok((
            object(&package, |hash| package_path(root, package_name, hash))?,
            source,
            payload,
        ))
    }

    fn object(
        value: &impl Serialize,
        path: impl FnOnce(Sha256) -> Result<PathBuf, soular_store::InvalidObjectName>,
    ) -> TestResult<Sha256> {
        let bytes = serde_json::to_vec(value)?;
        let hash = Sha256::from_content(&bytes);
        write(&path(hash)?, &bytes)?;
        Ok(hash)
    }

    fn write(path: &Path, bytes: &[u8]) -> TestResult<()> {
        fs::create_dir_all(path.parent().ok_or("missing fixture parent")?)?;
        fs::write(path, bytes)?;
        Ok(())
    }
}
