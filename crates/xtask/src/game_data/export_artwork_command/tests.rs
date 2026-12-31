use std::collections::BTreeMap;

use soular_game_data::{HeroArt, PresentationKind, PresentationMember};
use soular_ids::{GameVersion, HeroId, Sha256};
use soular_test_support::TestResult;

use super::selection::insert_hud_artwork;
use super::*;
use crate::paths::workspace_root;

#[test]
fn a_preview_cannot_write_into_archives_or_replace_an_existing_directory() -> TestResult {
    let scratch = tempfile::tempdir()?;
    let workspace = scratch.path();
    let protected = workspace.join("stores/artwork");
    fs::create_dir_all(&protected)?;
    assert!(export_directory(workspace, Some(&protected.join("preview"))).is_err());
    assert!(export_directory(workspace, Some(&protected.join("../preview"))).is_err());
    assert_eq!(fs::read_dir(&protected)?.count(), 0);
    let preview = workspace.join("preview");
    let stage = export_directory(workspace, Some(&preview))?;
    assert_eq!(
        stage.path().parent(),
        Some(workspace.canonicalize()?.as_path())
    );
    fs::create_dir(&preview)?;
    assert!(export_directory(workspace, Some(&preview)).is_err());
    Ok(())
}

#[cfg(unix)]
#[test]
fn previews_refuse_symlinks_into_the_store() -> TestResult {
    let scratch = tempfile::tempdir()?;
    let workspace = scratch.path();
    fs::create_dir_all(workspace.join("stores"))?;
    std::os::unix::fs::symlink(workspace.join("stores"), workspace.join("alias"))?;
    assert!(export_directory(workspace, Some(&workspace.join("alias/preview"))).is_err());
    Ok(())
}

fn texture(name: &str) -> PresentationMember {
    PresentationMember {
        path: format!("panorama/images/{name}.vtex_c"),
        kind: PresentationKind::Texture,
        payload_sha256: Sha256::from_content(name.as_bytes()),
        archive_sha256: Sha256::from_content(b"archive"),
        archive_index: None,
        offset_bytes: 0,
        archive_size_bytes: 0,
        preload_size_bytes: 0,
        crc32: 0,
    }
}

#[test]
fn a_removed_hero_keeps_its_last_portraits_without_mixing_older_variants() -> TestResult {
    let mut selected = SelectedArtwork::new(GameVersion(3));
    let source = Path::new("assets.json");
    let active = HeroId(1);
    let removed = HeroId(2);
    let old = texture("old");
    let newer = texture("new");
    let critical = texture("critical");
    selected.collect_hero(active, "current", [(HeroArt::Card, &newer)], source)?;
    selected.collect_hero(
        removed,
        "removed",
        [(HeroArt::Card, &old), (HeroArt::CriticalCard, &critical)],
        source,
    )?;
    selected.collect_hero(
        active,
        "current",
        [(HeroArt::Card, &old), (HeroArt::CriticalCard, &critical)],
        source,
    )?;
    assert_eq!(selected.hero_art[&active].len(), 1);
    assert_eq!(
        selected.assets["heroes/current/card"].payload_sha256,
        newer.payload_sha256
    );
    assert_eq!(
        selected.assets["heroes/removed/critical-card"].payload_sha256,
        critical.payload_sha256
    );
    assert_eq!(selected.assets.len(), 3);
    Ok(())
}

#[test]
fn a_second_hud_image_preserves_the_primary_selector_key() -> TestResult {
    let primary = texture("primary");
    let alternate = texture("alternate");
    let key = "minimap/hud/camp";
    let mut assets = BTreeMap::new();
    insert_hud_artwork(
        &mut assets,
        key,
        [&primary, &alternate, &primary].into_iter(),
        Path::new("assets.json"),
    )?;
    assert_eq!(assets.len(), 2);
    assert_eq!(assets[key].path, primary.path);
    assert_eq!(assets["minimap/hud/camp/alternate"].path, alternate.path);
    Ok(())
}

#[test]
fn historical_map_revisions_keep_the_valve_name_and_distinct_bytes() -> TestResult {
    let workspace = workspace_root();
    let (_, manifest) = ArtworkRelease::open(&workspace)?;
    let tunnel = |build| &manifest.assets[&manifest.replay_maps[&GameVersion(build)].rat_tunnels];
    let before = tunnel(6711);
    let after = tunnel(6790);
    for file in [before, after] {
        assert!(file.source_path.contains("minimap_midtown_rat_tunnels_psd"));
        assert_eq!(
            file.sha256,
            Sha256::from_content(&fs::read(file.path(&workspace))?)
        );
    }
    assert_ne!(before.sha256, after.sha256);
    Ok(())
}
