use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use soular_ids::{DepotId, DepotManifestId, GameVersion, Sha256};
use soular_store::{ManifestKind, Stores};

use crate::catalog::{CatalogError, CatalogManifest, parse, read};
use crate::presentation::{PresentationLocaleManifest, PresentationManifest};

pub const CONTENT_DEPOT_ID: DepotId = DepotId(1_422_456);
pub const LOCALE_DEPOT_ID: DepotId = DepotId(1_422_451);

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AssetsManifest {
    pub game_version: GameVersion,
    pub depot_id: DepotId,
    #[serde(rename = "manifest_id")]
    pub content_manifest_id: DepotManifestId,
    pub files: BTreeMap<String, StoredAsset>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub catalog: Option<CatalogManifest>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub presentation: Option<PresentationManifest>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub presentation_locales: Option<PresentationLocaleManifest>,
}

impl AssetsManifest {
    pub fn new(
        game_version: GameVersion,
        content_manifest_id: DepotManifestId,
        files: BTreeMap<String, StoredAsset>,
    ) -> Self {
        Self {
            game_version,
            depot_id: CONTENT_DEPOT_ID,
            content_manifest_id,
            files,
            catalog: None,
            presentation: None,
            presentation_locales: None,
        }
    }

    pub fn open(root: &Path, build: GameVersion) -> Result<Self, CatalogError> {
        let path = manifest_path(root, build);
        let manifest: Self = parse(&path, &read(&path)?)?;
        if manifest.game_version != build
            || manifest.depot_id != CONTENT_DEPOT_ID
            || manifest.catalog.as_ref().is_some_and(|catalog| {
                catalog.game_version != build
                    || catalog.content_manifest_id != manifest.content_manifest_id
            })
            || manifest.presentation.as_ref().is_some_and(|presentation| {
                presentation.game_version != build
                    || presentation.content_manifest_id != manifest.content_manifest_id
                    || !manifest.files.iter().all(|(name, source)| {
                        presentation
                            .sources
                            .get(name)
                            .is_none_or(|stored| source == stored)
                    })
            })
            || manifest
                .presentation_locales
                .as_ref()
                .is_some_and(|locales| {
                    manifest.presentation.is_none()
                        || locales.game_version != build
                        || locales.content_manifest_id != manifest.content_manifest_id
                        || locales.depot_id != LOCALE_DEPOT_ID
                })
        {
            return Err(CatalogError::InvalidManifest { path });
        }
        Ok(manifest)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct StoredAsset {
    pub size_bytes: u64,
    pub sha256: Sha256,
}

pub fn manifest_path(root: &Path, build: GameVersion) -> PathBuf {
    Stores::new(root).manifest(build, ManifestKind::Assets)
}

pub fn source_directory(
    root: &Path,
    name: &str,
) -> Result<PathBuf, soular_store::InvalidObjectName> {
    soular_store::object_directory(&Stores::new(root).asset_packages(), name)
}

pub fn source_path(
    root: &Path,
    name: &str,
    sha256: Sha256,
) -> Result<PathBuf, soular_store::InvalidObjectName> {
    Ok(source_directory(root, name)?.join(sha256.to_string()))
}
