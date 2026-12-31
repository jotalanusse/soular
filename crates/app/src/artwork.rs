mod cache;
pub(crate) mod failure;
mod raster;
mod replay_glyph;
pub(crate) mod resize;

use std::borrow::Cow;
use std::sync::LazyLock;

use gpui_kit::{
    AssetSource, Result, SharedString,
    assets::{Assets, icon_assets},
};

use soular_game_data::{
    DesktopIcon, HeroAbilityArtwork, HeroArt, ReplayArtworkCatalog, ReplayMapArtwork,
    SignatureAbilityArtwork,
};
use soular_ids::{GameVersion, HeroId, StringToken};

pub(crate) use cache::CacheStats;
pub(crate) use raster::{Tone, icon, portrait_image, terrain};
pub(crate) use replay_glyph::ReplayGlyph;

include!(concat!(env!("OUT_DIR"), "/artwork.rs"));

icon_assets!(
    AppIcons,
    [
        Info,
        ArrowUp,
        ArrowDown,
        Activity,
        Layers,
        ListFilter,
        Library,
        Archive,
        Contact,
        Settings,
        Users,
        FilePlay,
        Crosshair,
        WandSparkles,
        Footprints,
        Heart,
        RotateCcw,
        Lock,
        Trash,
        Zap,
        X,
    ]
);

#[derive(PartialEq)]
pub(crate) struct PortraitArtwork {
    pub(crate) path: &'static str,
    pub(crate) aspect_ratio: f32,
}

impl PortraitArtwork {
    const fn new(path: &'static str, width: f32, height: f32) -> Self {
        Self {
            path,
            aspect_ratio: width / height,
        }
    }
}

pub(crate) struct ShopItemImage {
    pub(crate) id: StringToken,
    pub(crate) definition: String,
    pub(crate) name_english: Option<String>,
    pub(crate) path: &'static str,
}

pub(crate) struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if path.starts_with("artwork/") {
            Ok(artwork(path).map(|image| Cow::Borrowed(image.bytes)))
        } else if path.starts_with("replay-icons/") {
            Ok(ReplayGlyph::ALL
                .iter()
                .find(|icon| icon.path() == path)
                .map(|icon| Cow::Borrowed(icon.bytes())))
        } else if let Some(bytes) = AppIcons.load(path)? {
            Ok(Some(bytes))
        } else {
            Assets.load(path)
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut paths = Assets.list(path)?;
        paths.extend(AppIcons.list(path)?);
        paths.extend(
            ReplayGlyph::ALL
                .iter()
                .map(|icon| icon.path())
                .filter(|key| key.starts_with(path))
                .map(SharedString::from),
        );
        paths.extend(
            ARTWORK
                .iter()
                .filter(|(key, _)| key.starts_with(path))
                .map(|(key, _)| SharedString::from(*key)),
        );
        Ok(paths)
    }
}

type Catalog = LazyLock<Option<ReplayArtwork>>;

struct ReplayArtwork {
    map: ReplayMapArtwork,
    abilities: HeroAbilityArtwork,
    items: Vec<ShopItemImage>,
}

impl ReplayArtwork {
    fn read(bytes: &[u8]) -> Option<Self> {
        let catalog: ReplayArtworkCatalog = serde_json::from_slice(bytes).ok()?;
        let mut items = Vec::with_capacity(catalog.shop_items.len());
        for (definition, item) in catalog.shop_items {
            items.push(ShopItemImage {
                id: StringToken::from_name(&definition),
                definition,
                name_english: item.name_english,
                path: map_image(&item.icon)?,
            });
        }
        items.sort_unstable_by_key(|image| image.id);
        Some(Self {
            map: catalog.map,
            abilities: catalog.signature_abilities,
            items,
        })
    }
}

struct EmbeddedArtwork {
    path: &'static str,
    is_vector: bool,
    bytes: &'static [u8],
}

pub(crate) fn shop_item_images(build: GameVersion) -> &'static [ShopItemImage] {
    replay_artwork(build).map_or(&[], |catalog| catalog.items.as_slice())
}

pub(crate) fn vector_image(key: &str) -> Option<&'static str> {
    let image = artwork(&format!("artwork/{key}"))?;
    image.is_vector.then_some(image.path)
}

pub(crate) fn desktop_icon(icon: DesktopIcon) -> Option<&'static str> {
    vector_image(icon.key())
}

pub(crate) fn portrait(hero: HeroId, role: HeroArt) -> Option<&'static PortraitArtwork> {
    PORTRAITS
        .binary_search_by_key(&(hero, role), |(identity, _)| *identity)
        .ok()
        .map(|index| &PORTRAITS[index].1)
}

pub(crate) fn hero_card(hero: HeroId) -> Option<&'static PortraitArtwork> {
    portrait(hero, HeroArt::Card).or_else(|| portrait(hero, HeroArt::SmallPortrait))
}

pub(crate) fn signature_ability_artwork(
    game_version: GameVersion,
    hero: HeroId,
) -> Option<&'static [Option<SignatureAbilityArtwork>; soular_analysis::SIGNATURE_SLOT_COUNT]> {
    replay_artwork(game_version)?.abilities.get(&hero)
}

pub(crate) fn has_replay_artwork(game_version: GameVersion) -> bool {
    replay_artwork(game_version).is_some()
}

pub(crate) fn artwork_path(path: &str) -> Option<&'static str> {
    artwork(path).map(|image| image.path)
}

pub(crate) fn replay_map_artwork(
    game_version: GameVersion,
    name: &str,
) -> Option<&'static ReplayMapArtwork> {
    let map = &replay_artwork(game_version)?.map;
    map.matches_map(name).then_some(map)
}

pub(crate) fn map_image(key: &str) -> Option<&'static str> {
    artwork_path(&format!("artwork/{key}"))
}

fn replay_artwork(version: GameVersion) -> Option<&'static ReplayArtwork> {
    let index = REPLAY_CATALOGS
        .binary_search_by_key(&version, |(build, _)| *build)
        .ok()?;
    let catalog = REPLAY_CATALOGS[index].1.as_ref();
    if catalog.is_none() {
        failure::CATALOG.report();
    }
    catalog
}

fn artwork(path: &str) -> Option<&'static EmbeddedArtwork> {
    ARTWORK
        .binary_search_by_key(&path, |(key, _)| *key)
        .ok()
        .map(|index| ARTWORK[index].1)
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use gpui_kit::assets::IconName;

    use soular_game_data::{Gameplay, ObjectiveIcon};
    use soular_test_support::TestResult;

    use super::*;

    fn replay_maps() -> impl Iterator<Item = (GameVersion, &'static ReplayMapArtwork)> {
        REPLAY_CATALOGS
            .iter()
            .filter_map(|&(version, _)| Some((version, &replay_artwork(version)?.map)))
    }

    #[test]
    fn signature_ability_artwork_covers_each_released_hero_slot() -> TestResult {
        for game_version in Gameplay::game_versions() {
            let catalog =
                Gameplay::from_game_version(game_version).ok_or("missing gameplay catalog")?;
            for hero in catalog.released_heroes() {
                let slots =
                    signature_ability_artwork(game_version, hero.id()).ok_or_else(|| {
                        format!(
                            "{game_version}: missing signature slots for {}",
                            hero.name()
                        )
                    })?;
                for slot in slots {
                    let ability = slot.as_ref().ok_or("missing signature slot")?;
                    assert!(
                        ability
                            .name_english
                            .as_ref()
                            .is_some_and(|name| !name.trim().is_empty()),
                        "{game_version}, {} has no English name",
                        ability.definition
                    );
                    assert!(
                        ability.icon.as_deref().and_then(map_image).is_some(),
                        "{game_version}, {}",
                        ability.definition
                    );
                }
            }
        }
        let atlas = signature_ability_artwork(GameVersion(6861), HeroId(6))
            .ok_or("missing Abrams abilities")?;
        let passive = atlas[2].as_ref().ok_or("missing Abrams ability 3")?;
        assert_eq!(passive.definition, "citadel_ability_passive_beefy");
        assert_eq!(passive.name_english.as_deref(), Some("Infernal Resilience"));
        assert!(!passive.has_cooldown);
        Ok(())
    }

    #[test]
    fn shared_item_icons_keep_distinct_names_and_historical_revisions() -> TestResult {
        let item = |version, definition: &str| {
            let id = StringToken::from_name(definition);
            let items = shop_item_images(GameVersion(version));
            let index = items.binary_search_by_key(&id, |item| item.id).ok()?;
            items.get(index)
        };
        let armor = item(6753, "upgrade_bullet_armor").ok_or("missing Bullet Armor")?;
        let resilience =
            item(6753, "upgrade_improved_bullet_armor").ok_or("missing Bullet Resilience")?;
        assert_eq!(armor.name_english.as_deref(), Some("Bullet Armor"));
        assert_eq!(
            resilience.name_english.as_deref(),
            Some("Bullet Resilience")
        );
        assert_eq!(armor.path, resilience.path);
        let old = item(6753, "upgrade_warp_stone").ok_or("missing original Warp Stone")?;
        let new = item(6757, "upgrade_warp_stone").ok_or("missing revised Warp Stone")?;
        assert_eq!(old.name_english, new.name_english);
        assert_ne!(old.path, new.path);
        assert!(shop_item_images(GameVersion(0)).is_empty());
        Ok(())
    }

    #[test]
    fn replay_map_publishes_the_authored_bridge_buff_palette() -> TestResult {
        for (game_version, map) in replay_maps() {
            assert_eq!(
                map.bridge_buff_colors.len(),
                ObjectiveIcon::BRIDGE_BUFFS.len()
            );
            for icon in ObjectiveIcon::BRIDGE_BUFFS {
                assert!(
                    map.bridge_buff_colors.contains_key(&icon),
                    "{game_version}: {icon:?}"
                );
                let image = map
                    .objective_icon(icon)
                    .and_then(vector_image)
                    .ok_or("missing bridge buff artwork")?;
                let bytes = artwork(image).ok_or("missing bridge buff bytes")?.bytes;
                assert!(
                    std::str::from_utf8(bytes)?.contains("<svg"),
                    "{game_version}: {icon:?}"
                );
            }
            if game_version == GameVersion(6864) {
                assert_eq!(
                    map.bridge_buff_colors,
                    BTreeMap::from([
                        (ObjectiveIcon::CastingBuff, [225, 166, 255]),
                        (ObjectiveIcon::GunBuff, [255, 204, 128]),
                        (ObjectiveIcon::MovementBuff, [153, 255, 221]),
                        (ObjectiveIcon::SurvivalBuff, [215, 255, 154]),
                    ])
                );
            }
        }
        Ok(())
    }

    #[test]
    fn camp_and_shop_assets_preserve_their_distinct_source_colors() -> TestResult {
        const CAMP_PIXEL: [u8; 4] = [143, 179, 164, 255];
        const SHOP_PIXEL: [u8; 4] = [173, 255, 187, 255];
        let mut checked = BTreeSet::new();
        for (version, map) in replay_maps() {
            for (role, pixel) in [
                (ObjectiveIcon::WeakCamp, CAMP_PIXEL),
                (ObjectiveIcon::MediumCamp, CAMP_PIXEL),
                (ObjectiveIcon::StrongCamp, CAMP_PIXEL),
                (ObjectiveIcon::Shop, SHOP_PIXEL),
            ] {
                let path = map
                    .objective_icon(role)
                    .and_then(map_image)
                    .ok_or_else(|| format!("{version}: missing {role:?} minimap icon"))?;
                if checked.insert((path, pixel)) {
                    let asset = artwork(path).ok_or("missing bundled artwork")?;
                    let pixels = image::load_from_memory(asset.bytes)?.to_rgba8();
                    assert!(
                        pixels.pixels().any(|source| source.0 == pixel),
                        "{version}: {path} lacks the original {role:?} color"
                    );
                }
            }
        }
        Ok(())
    }

    #[test]
    fn patron_pits_have_valid_world_geometry_for_each_map() -> TestResult {
        assert!(!REPLAY_CATALOGS.is_empty());
        for (game_version, map) in replay_maps() {
            let pits = map
                .patron_pits
                .as_ref()
                .ok_or("missing authored Patron pits")?;
            for pit in [&pits.amber, &pits.sapphire] {
                assert!(
                    pit.radius_units.is_finite() && pit.radius_units > 0.0,
                    "{game_version}"
                );
                let [x, y, z] = pit.position_units;
                let [[left, bottom], [right, top]] = map.bounds_units;
                assert!((left..=right).contains(&x), "{game_version}: Patron x");
                assert!((bottom..=top).contains(&y), "{game_version}: Patron y");
                assert!(z.is_finite(), "{game_version}: Patron z");
            }
            assert_ne!(
                pits.amber.position_units.map(f64::to_bits),
                pits.sapphire.position_units.map(f64::to_bits),
                "{game_version}: distinct Patron pits"
            );
        }
        Ok(())
    }

    #[test]
    fn every_released_hero_has_a_lineup_card_and_a_small_portrait_in_every_catalog() -> TestResult {
        let mut missing = Vec::new();
        for game_version in Gameplay::game_versions() {
            let catalog =
                Gameplay::from_game_version(game_version).ok_or("missing gameplay catalog")?;
            for hero in catalog.released_heroes() {
                if hero_card(hero.id()).is_none() {
                    missing.push(format!("{game_version}: {} card", hero.name()));
                }
                if portrait(hero.id(), HeroArt::SmallPortrait).is_none() {
                    missing.push(format!("{game_version}: {} small portrait", hero.name()));
                }
            }
        }
        assert!(missing.is_empty(), "{missing:#?}");
        Ok(())
    }

    #[test]
    fn every_supported_build_resolves_its_map_and_released_hero_assets() -> TestResult {
        let expected = Gameplay::game_versions().collect::<BTreeSet<_>>();
        assert_eq!(
            replay_maps()
                .map(|(build, _)| build)
                .collect::<BTreeSet<_>>(),
            expected
        );
        let mut checked = BTreeSet::new();
        for (game_version, map) in replay_maps() {
            assert_eq!(replay_map_artwork(game_version, "start"), Some(map));
            assert!(replay_map_artwork(game_version, "unknown").is_none());
            assert!(
                map.bounds_units[0]
                    .into_iter()
                    .zip(map.bounds_units[1])
                    .all(|(left, right)| left.is_finite() && right.is_finite() && left < right),
                "{game_version}: map bounds"
            );
            assert!(
                !map.shrine_positions_units.is_empty(),
                "{game_version}: Shrine placements"
            );
            assert!(
                map.rift_radius_units
                    .is_some_and(|radius| radius.is_finite() && radius > 0.0),
                "{game_version}: authored Rift radius"
            );
            assert!(
                ObjectiveIcon::ALL
                    .into_iter()
                    .all(|icon| map.objective_icon(icon).is_some()),
                "{game_version}: objective icon coverage"
            );
            assert_eq!(
                map.shop_positions_units.len(),
                2,
                "{game_version}: neutral shops"
            );
            assert_eq!(
                map.bridge_buff_positions_units.len(),
                2,
                "{game_version}: bridge buff sites"
            );
            for icon in [
                ObjectiveIcon::WeakCamp,
                ObjectiveIcon::MediumCamp,
                ObjectiveIcon::StrongCamp,
                ObjectiveIcon::SinnersSacrifice,
            ] {
                assert!(
                    map.neutral_camps.iter().any(|site| site.icon == icon),
                    "{game_version}: {icon:?} sites"
                );
            }
            assert_eq!(
                map.shrine_positions_units.len(),
                map.shrine_lanes.len(),
                "{game_version}: Shrine lanes"
            );
            for &lane in &map.shrine_lanes {
                assert!(
                    map.lane_name(lane).is_some(),
                    "{game_version}: authored Shrine lane name"
                );
            }
            for hero in Gameplay::from_game_version(game_version)
                .ok_or("missing gameplay catalog")?
                .released_heroes()
            {
                assert!(
                    map.hero_portraits.contains_key(&hero.id()),
                    "{game_version}: portrait for {}",
                    hero.name()
                );
            }
            for key in map.asset_keys().filter(|key| checked.insert(*key)) {
                let image = AppAssets
                    .load(map_image(key).ok_or("missing map asset key")?)?
                    .ok_or("missing map asset bytes")?;
                assert!(
                    image.starts_with(b"\x89PNG\r\n\x1a\n")
                        || (map.objective_icons.values().any(|value| value == key)
                            && std::str::from_utf8(&image).is_ok_and(|text| text.contains("<svg"))),
                    "{game_version}: {key} is a PNG or an authored objective SVG"
                );
                if key == map.surface || key == map.shop_tunnels || key == map.rat_tunnels {
                    let width = image.get(16..20).ok_or("missing PNG width")?;
                    let height = image.get(20..24).ok_or("missing PNG height")?;
                    assert_ne!(width, [0, 0, 0, 0], "{game_version}: {key} has a width");
                    assert_eq!(width, height, "{game_version}: {key} is square");
                }
            }
        }
        Ok(())
    }

    #[test]
    fn bundled_replay_icons_paint_distinct_masks_at_chart_and_map_sizes() -> TestResult {
        use gpui::{DevicePixels, SvgRenderer, SvgSize, size};

        let renderer = SvgRenderer::new(std::sync::Arc::new(AppAssets));
        let paths = AppAssets.list("replay-icons/")?;
        assert_eq!(paths.len(), ReplayGlyph::ALL.len());
        for side in [8, 12, 16, 20, 32] {
            let mut masks = BTreeSet::new();
            let size = size(DevicePixels(side), DevicePixels(side));
            for path in &paths {
                let bytes = AppAssets.load(path)?.ok_or("missing replay SVG")?;
                let parsed = renderer.parse_svg(&bytes)?;
                let image = renderer.render_parsed(&parsed, SvgSize::Size(size))?;
                assert_eq!(image.size(0), size);
                let mask: Vec<_> = image
                    .as_bytes(0)
                    .ok_or("missing frame")?
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|pixel| pixel[3])
                    .collect();
                assert!(
                    mask.contains(&0) && mask.iter().any(|&alpha| alpha > 0),
                    "{path} at {side}px"
                );
                assert!(
                    masks.insert(mask),
                    "duplicate replay glyph at {side}px: {path}"
                );
            }
        }
        Ok(())
    }

    #[test]
    fn app_assets_load_the_bundled_artwork_and_kit_icons() -> TestResult {
        let assets = AppAssets;
        let icon = IconName::Check.path();
        assert_eq!(assets.load(&icon)?, Assets.load(&icon)?);
        for icon in [
            IconName::ArrowUp,
            IconName::ArrowDown,
            IconName::ChevronLeft,
            IconName::ChevronRight,
            IconName::Info,
            IconName::CircleCheck,
            IconName::TriangleAlert,
            IconName::CircleX,
            IconName::Close,
            IconName::X,
            IconName::Trash,
            IconName::Ellipsis,
            IconName::FolderOpen,
            IconName::Inbox,
            IconName::Zap,
            IconName::Layers,
            IconName::ListFilter,
            IconName::FilePlay,
            IconName::Play,
            IconName::Pause,
            IconName::RotateCcw,
            IconName::RotateCw,
        ] {
            assert!(assets.load(&icon.path())?.is_some());
        }
        let paths = assets.list("artwork/")?;
        assert_eq!(paths.len(), ARTWORK.len());
        for &(key, image) in ARTWORK {
            assert_eq!(assets.load(key)?.as_deref(), Some(image.bytes));
            let canonical = artwork(image.path).ok_or("missing shared image")?;
            assert!(std::ptr::eq(image, canonical), "{key}");
        }
        assert_eq!(assets.load("artwork/unavailable")?, None);
        Ok(())
    }

    #[test]
    fn hero_portraits_choose_each_surface_and_preserve_unknown_heroes() -> TestResult {
        assert_eq!(
            portrait(HeroId(6), HeroArt::SmallPortrait).map(|art| art.path),
            Some(map_image("heroes/hero_atlas/small-portrait").ok_or("missing small portrait")?)
        );
        assert_eq!(
            hero_card(HeroId(6)).map(|art| art.path),
            Some(map_image("heroes/hero_atlas/card").ok_or("missing hero card")?)
        );
        assert!(portrait(HeroId(u32::MAX), HeroArt::SmallPortrait).is_none());
        assert!(hero_card(HeroId(u32::MAX)).is_none());
        Ok(())
    }

    #[test]
    fn portrait_layouts_match_bundled_card_and_small_portrait_dimensions() -> TestResult {
        for (_, art) in PORTRAITS {
            let image = artwork(art.path).ok_or("missing portrait bytes")?;
            if !image.is_vector {
                let (width, height) = image::ImageReader::new(std::io::Cursor::new(image.bytes))
                    .with_guessed_format()?
                    .into_dimensions()?;
                let ratio = f64::from(width) / f64::from(height);
                assert!(
                    (f64::from(art.aspect_ratio) - ratio).abs() <= ratio * f64::from(f32::EPSILON),
                    "{}",
                    art.path
                );
            }
        }
        Ok(())
    }
}
