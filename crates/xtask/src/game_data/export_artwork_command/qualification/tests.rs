use soular_game_data::ArtworkRelease;
use soular_store::Stores;
use soular_test_support::TestResult;

use super::*;
use crate::error::GameDataError;
use crate::game_data::verify_artwork;
use crate::paths::{workspace_root, workspace_stores};

#[test]
#[ignore = "requires the supported game archives and the pinned desktop artwork"]
fn pinned_artwork_matches_all_supported_game_sources() -> TestResult {
    verify_artwork(&workspace_root(), None, &mut std::io::sink())?;
    Ok(())
}

#[test]
#[ignore = "requires archived build 6864 and prepared artwork"]
fn shoulder_charge_rejects_the_valid_siphon_life_icon() -> TestResult {
    let workspace = workspace_root();
    let (_, mut manifest) = ArtworkRelease::open(&workspace)?;
    let build = GameVersion(6864);
    let stores = Stores::in_workspace(&workspace);
    let verify_build =
        |manifest: &ArtworkManifest| verify(stores.root(), manifest, std::iter::once(build));
    verify_build(&manifest)?;
    let slots = manifest
        .signature_abilities
        .get_mut(&build)
        .and_then(|heroes| heroes.get_mut(&HeroId(6)))
        .ok_or("missing Abrams")?;
    let other = slots[0]
        .as_ref()
        .and_then(|slot| slot.icon.clone())
        .ok_or("missing Siphon Life")?;
    assert!(manifest.assets.contains_key(&other));
    slots[1].as_mut().ok_or("missing Shoulder Charge")?.icon = Some(other);
    let error = verify_build(&manifest)
        .err()
        .ok_or("accepted the other ability's artwork")?;
    let XtaskError::GameData(GameDataError::InvalidGameFile { problem, .. }) = error else {
        return Err(error.into());
    };
    assert!(
        problem.contains("build 6864 hero_atlas slot 2 citadel_ability_bull_charge"),
        "{problem}"
    );
    assert!(
        problem.contains("expected panorama/images/hud/abilities/bull_charge_psd.vtex_c"),
        "{problem}"
    );
    assert!(
        problem.contains("found panorama/images/hud/abilities/bull_drain_psd.vtex_c"),
        "{problem}"
    );
    Ok(())
}

#[test]
#[ignore = "requires archived build 6864 and prepared artwork"]
fn shop_item_with_the_right_icon_and_wrong_name_is_rejected() -> TestResult {
    let workspace = workspace_root();
    let (_, mut manifest) = ArtworkRelease::open(&workspace)?;
    let build = GameVersion(6864);
    let stores = Stores::in_workspace(&workspace);
    let items = manifest
        .shop_items
        .get_mut(&build)
        .ok_or("missing shop items")?;
    let item = items
        .get_mut("upgrade_medic_bullets")
        .ok_or("missing Restorative Shot")?;
    assert_eq!(item.name_english.as_deref(), Some("Restorative Shot"));
    item.name_english = Some("Extra Regen".to_owned());
    let error = verify(stores.root(), &manifest, std::iter::once(build))
        .err()
        .ok_or("accepted another item's name")?;
    let XtaskError::GameData(GameDataError::InvalidGameFile { problem, .. }) = error else {
        return Err(error.into());
    };
    assert_eq!(
        problem,
        "wrong English shop item name for upgrade_medic_bullets in build 6864"
    );
    Ok(())
}

#[test]
#[ignore = "requires presentation archives on both sides of the 6757 art change"]
fn pocket_and_warp_stone_follow_the_6757_artwork_revision() -> TestResult {
    let stores = workspace_stores();
    let root = stores.root();
    let workspace = workspace_root();
    let (_, manifest) = ArtworkRelease::open(&workspace)?;
    for (version, portrait, shop) in [
        (
            6753,
            "ea7aeb3b879acdc8bafc45406d15e2a510028fe0cae4bd84cdddb5b94973296a",
            "5647d82bacf6e4da7d3788254005a3a402edd89259587c37a1145bf737569219",
        ),
        (
            6757,
            "7ff0d992b7b93debc1249b898384339c6de71d9f6635da977ebfd5d6bc88d552",
            "3afb5c17eb0a74fb91e7095ca2d9bafe5b8e8ed281b2a56a0ba3775fba52dfda",
        ),
    ] {
        let version = GameVersion(version);
        let catalog = PresentationCatalog::open(root, version)?;
        let exported = manifest
            .shop_items
            .get(&version)
            .and_then(|items| items.get("upgrade_warp_stone"))
            .and_then(|item| manifest.assets.get(&item.icon))
            .ok_or("missing exported Warp Stone")?;
        assert_eq!(
            exported.source_sha256.to_string(),
            shop,
            "{version} exported Warp Stone"
        );
        for (binding, expected) in [
            (
                catalog.hero_art(HeroId(50), HeroArt::CriticalCard),
                portrait,
            ),
            (
                catalog.definition_icon("upgrade_warp_stone", DefinitionIcon::Shop),
                shop,
            ),
        ] {
            let member = binding
                .and_then(|value| catalog.resolve(value, None))
                .ok_or("missing authored artwork")?;
            assert_eq!(
                soular_ids::Sha256::from_content(&catalog.read(member)?).to_string(),
                expected,
                "{version} {}",
                member.path
            );
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires the source archives on both sides of a VPK shard move"]
fn the_weak_camp_keeps_its_image_when_the_vpk_shard_changes() -> TestResult {
    let workspace = workspace_root();
    let stores = Stores::in_workspace(&workspace);
    let root = stores.root();
    let (_, manifest) = ArtworkRelease::open(&workspace)?;
    let role = ObjectiveIcon::WeakCamp;
    let original = &manifest.replay_maps[&GameVersion(6711)].objective_icons[&role];
    for (version, shard) in [(6711, 320), (6864, 227)] {
        let build = GameVersion(version);
        let catalog = PresentationCatalog::open(root, build)?;
        let [binding] = catalog
            .minimap_style(role.minimap_selector())
            .ok_or("missing weak camp")?
        else {
            return Err("ambiguous weak camp".into());
        };
        let member = catalog.resolve(binding, None).ok_or("missing camp image")?;
        assert_eq!(member.archive_index, Some(shard));
        let key = &manifest.replay_maps[&build].objective_icons[&role];
        let file = &manifest.assets[key];
        assert_eq!(key, original);
        assert_eq!(file.source_path, member.path);
        assert_eq!(
            file.source_sha256,
            soular_ids::Sha256::from_content(&catalog.read(member)?)
        );
    }
    Ok(())
}
