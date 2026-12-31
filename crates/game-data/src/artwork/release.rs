mod publish;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet, btree_map::Entry};
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use soular_ids::{DepotManifestId, GameVersion, HeroId, Sha256};
use soular_store::{ManifestKind, Stores};

use super::{
    ArtworkFile, ArtworkManifest, HeroAbilityArtwork, HeroArt, ReplayMapArtwork, ShopItemArtwork,
};

/// The release pin relative to the workspace.
pub const ARTWORK_RELEASE_PATH: &str = "crates/app/artwork-release.json";
/// The directory of converted artwork objects relative to the workspace.
pub const DESKTOP_ARTWORK_PATH: &str = "stores/desktop-artwork";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArtworkRelease {
    pub game_version: GameVersion,
    pub manifest_sha256: Sha256,
    pub converter: ArtworkConverter,
    pub builds: BTreeMap<GameVersion, ArtworkInputs>,
    catalogs: BTreeMap<GameVersion, Sha256>,
}

impl ArtworkRelease {
    pub fn catalogs(&self) -> impl Iterator<Item = (GameVersion, Sha256)> + '_ {
        self.catalogs
            .iter()
            .map(|(&version, &digest)| (version, digest))
    }

    /// Writes the catalogs and pin beside the converted images in a candidate workspace.
    pub fn write(
        workspace: &Path,
        manifest: &ArtworkManifest,
        converter: ArtworkConverter,
        builds: BTreeMap<GameVersion, ArtworkInputs>,
    ) -> io::Result<Self> {
        manifest
            .validate_builds(&builds.keys().copied().collect())
            .map_err(io::Error::other)?;
        manifest.validate_links().map_err(io::Error::other)?;
        if builds[&manifest.game_version].content_manifest_id != manifest.content_manifest_id {
            return Err(io::Error::other(
                "general artwork depot differs from the selected build",
            ));
        }
        let stores = Stores::in_workspace(workspace);
        let general = General {
            assets: manifest.assets.clone(),
            hero_art: manifest.hero_art.clone(),
        };
        let general_sha256 = store(&general, |digest| general_path(workspace, digest))?;
        let mut versions = Vec::new();
        for (game_version, inputs) in builds {
            let catalog = ReplayArtworkCatalog {
                map: manifest.replay_maps[&game_version].clone(),
                shop_items: manifest.shop_items[&game_version].clone(),
                signature_abilities: manifest.signature_abilities[&game_version].clone(),
            };
            let version = Version {
                game_version,
                content_manifest_id: inputs.content_manifest_id,
                inputs_sha256: inputs.inputs_sha256,
                catalog_sha256: store(&catalog, |digest| replay_catalog_path(workspace, digest))?,
            };
            let path = stores.manifest(game_version, ManifestKind::Artwork);
            soular_store::write_once(&path, &encode(&version)?).map_err(io::Error::other)?;
            versions.push(version);
        }
        let pin = Pin {
            game_version: manifest.game_version,
            converter,
            general_sha256,
            versions_sha256: Sha256::from_content(&encode(&versions)?),
        };
        soular_store::write_once(&workspace.join(ARTWORK_RELEASE_PATH), &encode(&pin)?)
            .map_err(io::Error::other)?;
        Self::open_candidate(workspace).map(|(release, _)| release)
    }

    /// Verifies the pinned artwork against every supported version without source archives.
    pub fn open(workspace: &Path) -> io::Result<(Self, ArtworkManifest)> {
        let (release, manifest) = Self::open_candidate(workspace)?;
        release.verify_definitions(workspace)?;
        Ok((release, manifest))
    }

    fn verify_definitions(&self, workspace: &Path) -> io::Result<()> {
        #[derive(Deserialize)]
        struct Definitions {
            game_version: GameVersion,
            gameplay: Gameplay,
        }
        #[derive(Deserialize)]
        struct Gameplay {
            provenance: Provenance,
        }
        #[derive(Deserialize)]
        struct Provenance {
            content_manifest_id: DepotManifestId,
        }
        let definitions = Stores::in_workspace(workspace).manifests(ManifestKind::Definitions)?;
        if !definitions
            .iter()
            .map(|(build, _)| build)
            .eq(self.builds.keys())
        {
            return Err(io::Error::other(
                "artwork build coverage differs from definitions",
            ));
        }
        for (build, path) in definitions {
            let definition: Definitions = read(workspace, &path, None)?;
            if definition.game_version != build
                || definition.gameplay.provenance.content_manifest_id
                    != self.builds[&build].content_manifest_id
            {
                return Err(io::Error::other(format!(
                    "artwork content depot differs from definitions for build {build}"
                )));
            }
        }
        Ok(())
    }

    /// Verifies the entire converted store before it is paired with a checkout.
    pub fn open_candidate(workspace: &Path) -> io::Result<(Self, ArtworkManifest)> {
        let stores = Stores::in_workspace(workspace);
        if !stores.desktop_artwork().symlink_metadata()?.is_dir() {
            return Err(io::Error::other("expected an artwork directory"));
        }
        let pin: Pin = read(workspace, &workspace.join(ARTWORK_RELEASE_PATH), None)?;
        let mut versions = Vec::new();
        for (build, path) in stores.manifests(ManifestKind::Artwork)? {
            let version: Version = read(workspace, &path, None)?;
            if version.game_version != build {
                return Err(io::Error::other(format!(
                    "artwork record has wrong build at {}",
                    path.display()
                )));
            }
            versions.push(version);
        }
        if pin.versions_sha256 != Sha256::from_content(&encode(&versions)?) {
            return Err(io::Error::other(
                "artwork version records differ from the pinned release",
            ));
        }
        let general_path = general_path(workspace, pin.general_sha256);
        let general: General = read(workspace, &general_path, Some(pin.general_sha256))?;
        let mut expected = BTreeSet::from([general_path]);
        let mut release = Self {
            game_version: pin.game_version,
            manifest_sha256: Sha256::from_content(&encode(&pin)?),
            converter: pin.converter,
            builds: BTreeMap::new(),
            catalogs: BTreeMap::new(),
        };
        let mut catalogs = BTreeMap::<_, ReplayArtworkCatalog>::new();
        for version in versions {
            let digest = version.catalog_sha256;
            if let Entry::Vacant(entry) = catalogs.entry(digest) {
                let path = replay_catalog_path(workspace, digest);
                entry.insert(read(workspace, &path, Some(digest))?);
                expected.insert(path);
            }
            release.catalogs.insert(version.game_version, digest);
            release.builds.insert(
                version.game_version,
                ArtworkInputs {
                    content_manifest_id: version.content_manifest_id,
                    inputs_sha256: version.inputs_sha256,
                },
            );
        }
        let selected = release
            .builds
            .get(&release.game_version)
            .ok_or_else(|| io::Error::other("general artwork build has no version record"))?;
        let mut manifest = ArtworkManifest {
            game_version: release.game_version,
            content_manifest_id: selected.content_manifest_id,
            assets: general.assets,
            hero_art: general.hero_art,
            replay_maps: BTreeMap::new(),
            shop_items: BTreeMap::new(),
            signature_abilities: BTreeMap::new(),
        };
        for (build, digest) in release.catalogs() {
            let catalog = &catalogs[&digest];
            manifest.replay_maps.insert(build, catalog.map.clone());
            manifest
                .shop_items
                .insert(build, catalog.shop_items.clone());
            manifest
                .signature_abilities
                .insert(build, catalog.signature_abilities.clone());
        }
        manifest.validate_links().map_err(io::Error::other)?;
        verify_images(workspace, &manifest, expected)?;
        Ok((release, manifest))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArtworkInputs {
    pub content_manifest_id: DepotManifestId,
    pub inputs_sha256: Sha256,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArtworkConverter {
    pub version: String,
    pub platform: String,
    pub files: BTreeMap<String, Sha256>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReplayArtworkCatalog {
    pub map: ReplayMapArtwork,
    pub shop_items: BTreeMap<String, ShopItemArtwork>,
    pub signature_abilities: HeroAbilityArtwork,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Pin {
    game_version: GameVersion,
    converter: ArtworkConverter,
    general_sha256: Sha256,
    versions_sha256: Sha256,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Version {
    game_version: GameVersion,
    content_manifest_id: DepotManifestId,
    inputs_sha256: Sha256,
    catalog_sha256: Sha256,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct General {
    assets: BTreeMap<String, ArtworkFile>,
    hero_art: BTreeMap<HeroId, BTreeMap<HeroArt, String>>,
}

pub fn replay_catalog_path(workspace: &Path, digest: Sha256) -> PathBuf {
    catalog_path(workspace, "artwork.json", digest)
}

fn catalog_path(workspace: &Path, name: &str, digest: Sha256) -> PathBuf {
    Stores::in_workspace(workspace)
        .desktop_artwork()
        .join("catalogs")
        .join(name)
        .join(digest.to_string())
}

fn general_path(workspace: &Path, digest: Sha256) -> PathBuf {
    catalog_path(workspace, "general.json", digest)
}

fn encode(value: &impl Serialize) -> io::Result<Vec<u8>> {
    let mut bytes = serde_json::to_vec_pretty(value)?;
    bytes.push(b'\n');
    Ok(bytes)
}

fn check_path(workspace: &Path, path: &Path) -> io::Result<()> {
    let mut current = workspace.to_owned();
    for part in path.strip_prefix(workspace).map_err(io::Error::other)? {
        current.push(part);
        let meta = match current.symlink_metadata() {
            Ok(meta) => meta,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error),
        };
        if meta.is_symlink() || (current == path && !meta.is_file()) {
            return Err(io::Error::other(format!(
                "symlink or special file in artwork path {}",
                current.display()
            )));
        }
    }
    Ok(())
}

fn read<T: DeserializeOwned>(
    workspace: &Path,
    path: &Path,
    expected: Option<Sha256>,
) -> io::Result<T> {
    check_path(workspace, path)?;
    let bytes = if let Some(digest) = expected {
        soular_store::read_verified(path, digest, None).map_err(io::Error::other)?
    } else {
        std::fs::read(path)
            .map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", path.display())))?
    };
    serde_json::from_slice(&bytes).map_err(|e| io::Error::other(format!("{}: {e}", path.display())))
}

fn store(value: &impl Serialize, path: impl FnOnce(Sha256) -> PathBuf) -> io::Result<Sha256> {
    let bytes = encode(value)?;
    let digest = Sha256::from_content(&bytes);
    soular_store::write_once(&path(digest), &bytes).map_err(io::Error::other)?;
    Ok(digest)
}

fn verify_images(
    workspace: &Path,
    manifest: &ArtworkManifest,
    mut expected: BTreeSet<PathBuf>,
) -> io::Result<()> {
    let stores = Stores::in_workspace(workspace);
    let mut formats = BTreeMap::new();
    for (key, image) in &manifest.assets {
        if key
            .split('/')
            .any(|part| part.is_empty() || part.starts_with('.') || part.contains('\\'))
        {
            return Err(io::Error::other(format!("invalid artwork key {key}")));
        }
        if formats
            .insert(image.sha256, image.format)
            .is_some_and(|other| other != image.format)
        {
            return Err(io::Error::other(format!(
                "conflicting formats for image {}",
                image.sha256
            )));
        }
        let path = image.path(workspace);
        if expected.insert(path.clone()) {
            check_path(workspace, &path)?;
            let bytes =
                soular_store::read_verified(&path, image.sha256, None).map_err(io::Error::other)?;
            if !image.format.matches_bytes(&bytes) {
                return Err(io::Error::other(format!("wrong image format for {key}")));
            }
        }
    }
    for path in soular_store::files(&stores.desktop_artwork())? {
        if !expected.remove(&path) || !path.symlink_metadata()?.is_file() {
            return Err(io::Error::other(format!(
                "unexpected artwork entry {}",
                path.display()
            )));
        }
    }
    if let Some(path) = expected.first() {
        return Err(io::Error::other(format!(
            "missing artwork file {}",
            path.display()
        )));
    }
    Ok(())
}
