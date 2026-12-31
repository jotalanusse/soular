use std::fs;

use serde_json::json;
use soular_test_support::{TemporaryDirectory, TestResult};

use super::*;
use crate::ArtworkFormat;

fn candidate(root: &Path, title: &str) -> io::Result<ArtworkRelease> {
    let icon = "hero";
    let bytes = b"<svg/>";
    let asset = ArtworkFile {
        format: ArtworkFormat::Svg,
        sha256: Sha256::from_content(bytes),
        source_path: "hero.vsvg_c".to_owned(),
        source_sha256: Sha256::from_content(b"source"),
    };
    soular_store::write_once(&asset.path(root), bytes).map_err(io::Error::other)?;
    let map: ReplayMapArtwork = serde_json::from_value(json!({
        "map_name":title, "surface":icon, "shop_tunnels":icon, "rat_tunnels":icon,
        "bounds_units":[[0,0],[1,1]], "shrine_positions_units":[], "lane_colors":{},
        "hero_portraits":{}, "amber_patron":icon, "sapphire_patron":icon, "mid_boss":icon
    }))?;
    let inputs = ArtworkInputs {
        content_manifest_id: serde_json::from_value(json!("1"))?,
        inputs_sha256: Sha256::from_content(b"inputs"),
    };
    let mut manifest = ArtworkManifest {
        game_version: GameVersion(9),
        content_manifest_id: inputs.content_manifest_id,
        assets: BTreeMap::from([(icon.to_owned(), asset)]),
        hero_art: BTreeMap::new(),
        replay_maps: BTreeMap::new(),
        signature_abilities: BTreeMap::new(),
        shop_items: BTreeMap::new(),
    };
    let mut versions = BTreeMap::new();
    for build in [GameVersion(1), GameVersion(3), GameVersion(9)] {
        versions.insert(build, inputs.clone());
        manifest.replay_maps.insert(build, map.clone());
        manifest.signature_abilities.insert(build, BTreeMap::new());
        let mut items = BTreeMap::new();
        if build != GameVersion(3) {
            items.insert(
                "seasonal".to_owned(),
                ShopItemArtwork {
                    icon: icon.to_owned(),
                    name_english: Some("Seasonal".to_owned()),
                },
            );
        }
        manifest.shop_items.insert(build, items);
    }
    let converter = ArtworkConverter {
        version: "test".to_owned(),
        platform: "test".to_owned(),
        files: BTreeMap::new(),
    };
    ArtworkRelease::write(root, &manifest, converter, versions)
}

fn definitions(root: &Path, build: GameVersion, depot: &str) -> TestResult {
    let path = Stores::in_workspace(root).manifest(build, ManifestKind::Definitions);
    soular_store::replace(
        &path,
        &serde_json::to_vec(&json!({
            "game_version":build, "gameplay":{"provenance":{"content_manifest_id":depot}}
        }))?,
    )?;
    Ok(())
}

#[test]
fn removed_and_restored_items_reuse_exact_catalogs_without_filling_build_gaps() -> TestResult {
    let scratch = TemporaryDirectory::new("seasonal-item")?;
    let root = scratch.path();
    let release = candidate(root, "map")?;
    assert_eq!(
        release.catalogs[&GameVersion(1)],
        release.catalogs[&GameVersion(9)]
    );
    assert_ne!(
        release.catalogs[&GameVersion(1)],
        release.catalogs[&GameVersion(3)]
    );
    let (_, manifest) = ArtworkRelease::open_candidate(root)?;
    assert_eq!(
        manifest.shop_items[&GameVersion(1)]["seasonal"]
            .name_english
            .as_deref(),
        Some("Seasonal")
    );
    assert!(manifest.shop_items[&GameVersion(3)].is_empty());
    assert!(!manifest.shop_items.contains_key(&GameVersion(2)));
    assert_eq!(
        soular_store::files(&Stores::in_workspace(root).desktop_artwork())?.len(),
        4
    );
    Ok(())
}

#[test]
fn publication_requires_definition_coverage_and_replaces_only_verified_objects() -> TestResult {
    let source = TemporaryDirectory::new("artwork-source")?;
    let next = TemporaryDirectory::new("artwork-next")?;
    let checkout = TemporaryDirectory::new("artwork-checkout")?;
    let root = checkout.path();
    let first = candidate(source.path(), "old")?;
    assert!(first.publish(source.path(), root).is_err());
    for build in first.builds.keys() {
        definitions(root, *build, "1")?;
    }
    first.publish(source.path(), root)?;
    let path = root.join(ARTWORK_RELEASE_PATH);
    let modified = path.metadata()?.modified()?;
    first.publish(source.path(), root)?;
    assert_eq!(path.metadata()?.modified()?, modified);
    let replacement = candidate(next.path(), "new")?;
    definitions(root, GameVersion(3), "2")?;
    assert!(
        replacement
            .publish(next.path(), root)
            .unwrap_err()
            .to_string()
            .contains("depot")
    );
    definitions(root, GameVersion(3), "1")?;
    assert_eq!(ArtworkRelease::open(root)?.0, first);
    replacement.publish(next.path(), root)?;
    assert_eq!(ArtworkRelease::open(root)?.0, replacement);
    assert!(!replay_catalog_path(root, first.catalogs[&GameVersion(1)]).exists());
    Ok(())
}

#[test]
fn verification_rejects_modified_receipts_extra_files_and_corruption() -> TestResult {
    let scratch = TemporaryDirectory::new("artwork-integrity")?;
    let root = scratch.path();
    let release = candidate(root, "map")?;
    let store = Stores::in_workspace(root);
    let extra = store.desktop_artwork().join("unexpected");
    fs::write(&extra, b"extra")?;
    let error = || {
        ArtworkRelease::open_candidate(root)
            .unwrap_err()
            .to_string()
    };
    assert!(error().contains("unexpected artwork entry"));
    fs::remove_file(extra)?;
    let record = store.manifest(GameVersion(1), ManifestKind::Artwork);
    let original = fs::read(&record)?;
    let mut version: Version = serde_json::from_slice(&original)?;
    version.inputs_sha256 = Sha256::from_content(b"unapproved");
    soular_store::replace(&record, &encode(&version)?)?;
    assert!(error().contains("pinned release"));
    soular_store::replace(&record, &original)?;
    let image = ArtworkRelease::open_candidate(root)?.1.assets["hero"].path(root);
    for path in [
        image,
        replay_catalog_path(root, release.catalogs[&GameVersion(3)]),
    ] {
        let original = fs::read(&path)?;
        soular_store::remove_object(&path)?;
        assert!(error().contains("missing"));
        fs::write(&path, b"wrong")?;
        assert!(error().contains("SHA-256"));
        fs::write(&path, original)?;
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn a_symlinked_release_record_cannot_redirect_reads_or_publication() -> TestResult {
    let source = TemporaryDirectory::new("first-artwork")?;
    let next = TemporaryDirectory::new("changed-artwork")?;
    let checkout = TemporaryDirectory::new("artwork-rollback")?;
    let root = checkout.path();
    let first = candidate(source.path(), "old")?;
    for &build in first.builds.keys() {
        definitions(root, build, "1")?;
    }
    first.publish(source.path(), root)?;
    let pin = root.join(ARTWORK_RELEASE_PATH);
    let backup = root.join("pin");
    fs::rename(&pin, &backup)?;
    std::os::unix::fs::symlink(&backup, &pin)?;
    let replacement = candidate(next.path(), "new")?;
    assert!(ArtworkRelease::open(root).is_err());
    let error = replacement.publish(next.path(), root).unwrap_err();
    assert!(error.to_string().contains("symlink"), "{error}");
    fs::remove_file(&pin)?;
    fs::rename(&backup, &pin)?;
    assert_eq!(ArtworkRelease::open(root)?.0, first);
    replacement.publish(next.path(), root)?;
    assert_eq!(ArtworkRelease::open(root)?.0, replacement);
    Ok(())
}

#[test]
fn a_failed_first_publication_rolls_back_objects_and_records() -> TestResult {
    let source = TemporaryDirectory::new("first-candidate")?;
    let checkout = TemporaryDirectory::new("interrupted-publication")?;
    let root = checkout.path();
    let first = candidate(source.path(), "first")?;
    for &build in first.builds.keys() {
        definitions(root, build, "1")?;
    }
    let pin = root.join(ARTWORK_RELEASE_PATH);
    fs::create_dir_all(&pin)?;
    assert!(first.publish(source.path(), root).is_err());
    let stores = Stores::in_workspace(root);
    assert_eq!(stores.manifests(ManifestKind::Artwork)?, Vec::new());
    assert_eq!(
        soular_store::files(&stores.desktop_artwork())?,
        Vec::<PathBuf>::new()
    );
    fs::remove_dir(pin)?;
    first.publish(source.path(), root)?;
    assert_eq!(ArtworkRelease::open(root)?.0, first);
    Ok(())
}
