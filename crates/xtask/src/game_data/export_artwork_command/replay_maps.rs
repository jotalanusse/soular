use std::collections::{BTreeMap, btree_map::Entry};
use std::fs;
use std::path::Path;

use soular_game_data::{
    AssetsManifest, Catalog, DefinitionIcon, HeroAbilityArtwork, HeroArt, MapPlacement,
    MapPlacementData, NeutralCampSite, ObjectiveIcon, PatronPit, PatronPits, PresentationCatalog,
    PresentationMember, ReplayMapArtwork, ShopItemArtwork, Value,
};
use soular_game_data::{METERS_PER_WORLD_UNIT, manifest_path};
use soular_game_data::{decode_resource_data, english_localization, panorama_style};
use soular_ids::{GameVersion, Lane, Sha256};

use super::abilities;
use super::convert::run_converter;
use crate::error::{FileError, XtaskError};
use crate::files::{create_directory, read_text};
use crate::game_data::fetch_assets_command::{
    AssetStore, ENGLISH_HERO_LOCALIZATION, ENGLISH_ITEM_NAMES, INDEX, invalid,
};
use crate::game_data::{MINIMAP_STYLE, minimap_style_rules};

const MIDTOWN: &str = "dl_midtown";
const MINIMAP_LAYOUT: &str = "panorama/layout/hud_minimap.vxml_c";
pub(super) const GENERIC_DATA: &str = "scripts/generic_data.vdata_c";
pub(super) const NPC_UNITS: &str = "scripts/npc_units.vdata_c";
const MID_BOSS_STYLE: &str = ".map_button.mid_boss .boss_image";
const AMBER_PATRON: &str = "npc_boss_tier3";
const SAPPHIRE_PATRON: &str = "alt_npc_boss_tier3";
const NEUTRAL_TEAM: &str = "4";

#[derive(Default)]
pub(super) struct ReplayArtwork {
    pub(super) maps: BTreeMap<GameVersion, ReplayMapArtwork>,
    pub(super) shop_items: BTreeMap<GameVersion, BTreeMap<String, ShopItemArtwork>>,
    pub(super) abilities: BTreeMap<GameVersion, HeroAbilityArtwork>,
}

type BridgeBuffColors = BTreeMap<ObjectiveIcon, [u8; 3]>;

#[derive(Default)]
struct ReplayImages {
    assets: BTreeMap<String, PresentationMember>,
}

impl ReplayImages {
    fn add(&mut self, member: &PresentationMember) -> String {
        let path = member
            .path
            .split('/')
            .map(soular_game_data::artwork_key_component)
            .collect::<Vec<_>>()
            .join("/");
        let key = format!("replay/{path}/{}", member.payload_sha256);
        self.assets
            .entry(key.clone())
            .or_insert_with(|| member.clone());
        key
    }

    fn shop_items(
        &mut self,
        catalog: &PresentationCatalog,
        path: &Path,
        localization: &Path,
    ) -> Result<BTreeMap<String, ShopItemArtwork>, XtaskError> {
        let names = english_localization(&read_text(localization)?, |name| {
            catalog.bindings().definitions.contains_key(name)
        })
        .map_err(|error| invalid(localization, error.to_string()))?;
        let mut items = BTreeMap::new();
        for (name, roles) in &catalog.bindings().definitions {
            if let Some(binding) = roles.get(&DefinitionIcon::Shop) {
                let source = catalog
                    .resolve(binding, None)
                    .ok_or_else(|| invalid(path, format!("missing shop artwork for {name}")))?;
                items.insert(
                    name.clone(),
                    ShopItemArtwork {
                        icon: self.add(source),
                        name_english: names.get(name).cloned(),
                    },
                );
            }
        }
        Ok(items)
    }
}

struct MapSettings {
    lane_colors: BTreeMap<Lane, [u8; 3]>,
    lane_names: BTreeMap<Lane, String>,
    rift_radius_units: f64,
    patron_pits: PatronPits,
}

#[derive(Clone)]
struct FixedSites {
    shrines: Vec<[f64; 3]>,
    shrine_lanes: Vec<Lane>,
    shops: Vec<[f64; 3]>,
}

pub(super) fn collect(
    root: &Path,
    builds: impl Iterator<Item = GameVersion>,
    converter: &Path,
    scratch: &Path,
    general: &mut super::SelectedArtwork,
) -> Result<ReplayArtwork, XtaskError> {
    let mut sources = ReplayImages::default();
    let mut artwork = ReplayArtwork::default();
    let mut archive = AssetStore::new(root);
    let mut layouts = BTreeMap::new();
    let mut bridge_palettes = BTreeMap::new();
    let mut sites: BTreeMap<Sha256, FixedSites> = BTreeMap::new();
    for build in builds {
        let path = manifest_path(root, build);
        let assets =
            AssetsManifest::open(root, build).map_err(|error| invalid(&path, error.to_string()))?;
        let catalog = PresentationCatalog::open(root, build)
            .map_err(|error| invalid(&path, error.to_string()))?;
        general.collect(&catalog, &path)?;
        let localization =
            super::localization_source(&mut archive, &assets, &path, ENGLISH_HERO_LOCALIZATION)?;
        let item_names =
            super::localization_source(&mut archive, &assets, &path, ENGLISH_ITEM_NAMES)?;
        artwork.abilities.insert(
            build,
            abilities::collect(&catalog, &path, &localization, |member| sources.add(member))?,
        );
        artwork
            .shop_items
            .insert(build, sources.shop_items(&catalog, &path, &item_names)?);
        let map = catalog
            .map(MIDTOWN)
            .ok_or_else(|| invalid(&path, "missing Midtown map"))?;
        let MapPlacementData::Decoded {
            bounds: Some(bounds_units),
            placements,
        } = &map.placement_data
        else {
            return Err(invalid(&path, "Midtown has no decoded minimap bounds"));
        };
        let layout = required_member(&catalog, MINIMAP_LAYOUT, &path)?;
        let images = match layouts.entry(layout.payload_sha256) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => entry.insert(hud_images(&catalog, layout, converter, scratch)?),
        };
        let [surface, shop_tunnels, rat_tunnels] = images
            .each_ref()
            .map(|image| required_member(&catalog, image, &path).map(|member| sources.add(member)));
        let entities = catalog
            .member(&map.package, &map.entities)
            .ok_or_else(|| invalid(&path, "Midtown entities are missing"))?;
        let fixed = match sites.entry(entities.payload_sha256) {
            Entry::Occupied(entry) => entry.get().clone(),
            Entry::Vacant(entry) => entry.insert(fixed_sites(&catalog, entities)?).clone(),
        };
        let hero_portraits = catalog
            .bindings()
            .heroes
            .keys()
            .filter_map(|&hero| {
                let image = catalog.resolve(catalog.hero_art(hero, HeroArt::Minimap)?, None)?;
                Some((hero, sources.add(image)))
            })
            .collect();
        let amber_patron = patron_icon(AMBER_PATRON, &catalog, &mut sources, &path)?;
        let sapphire_patron = patron_icon(SAPPHIRE_PATRON, &catalog, &mut sources, &path)?;
        let mid_boss = mid_boss_icon(&catalog, &mut sources, &path)?;

        let settings = read_map_settings(root, build, placements, &path)?;
        artwork.maps.insert(
            build,
            ReplayMapArtwork {
                map_name: MIDTOWN.to_owned(),
                surface: surface?,
                shop_tunnels: shop_tunnels?,
                rat_tunnels: rat_tunnels?,
                bounds_units: *bounds_units,
                shrine_positions_units: fixed.shrines,
                lane_colors: settings.lane_colors,
                lane_names: settings.lane_names,
                shrine_lanes: fixed.shrine_lanes,
                hero_portraits,
                amber_patron,
                sapphire_patron,
                mid_boss,
                objective_icons: objective_icons(&catalog, &mut sources, &path)?,
                bridge_buff_colors: bridge_colors(&catalog, &path, &mut bridge_palettes)?,
                rift_radius_units: Some(settings.rift_radius_units),
                patron_pits: Some(settings.patron_pits),
                neutral_camps: neutral_camps(placements),
                shop_positions_units: fixed.shops,
                bridge_buff_positions_units: placements
                    .iter()
                    .filter(|site| site.class_name == "citadel_item_powerup_spawner")
                    .map(|site| site.world_position)
                    .collect(),
            },
        );
    }
    general.assets.extend(sources.assets);
    Ok(artwork)
}

fn patron_icon(
    name: &str,
    catalog: &PresentationCatalog,
    sources: &mut ReplayImages,
    path: &Path,
) -> Result<String, XtaskError> {
    catalog
        .definition_icon(name, DefinitionIcon::Unit)
        .and_then(|binding| catalog.resolve(binding, None))
        .map(|member| sources.add(member))
        .ok_or_else(|| invalid(path, format!("missing Patron icon {name}")))
}

fn mid_boss_icon(
    catalog: &PresentationCatalog,
    sources: &mut ReplayImages,
    path: &Path,
) -> Result<String, XtaskError> {
    catalog
        .minimap_style(MID_BOSS_STYLE)
        .and_then(|bindings| {
            bindings
                .iter()
                .find_map(|binding| catalog.resolve(binding, None))
        })
        .map(|member| sources.add(member))
        .ok_or_else(|| invalid(path, "missing Mid Boss icon"))
}

fn objective_icons(
    catalog: &PresentationCatalog,
    sources: &mut ReplayImages,
    path: &Path,
) -> Result<BTreeMap<ObjectiveIcon, String>, XtaskError> {
    ObjectiveIcon::ALL
        .into_iter()
        .map(|icon| {
            let member = catalog
                .objective_icon(icon)
                .ok_or_else(|| invalid(path, format!("missing unique objective icon {icon:?}")))?;
            Ok((icon, sources.add(member)))
        })
        .collect()
}

fn bridge_colors(
    catalog: &PresentationCatalog,
    manifest: &Path,
    palettes: &mut BTreeMap<Sha256, BridgeBuffColors>,
) -> Result<BridgeBuffColors, XtaskError> {
    let member = required_member(catalog, MINIMAP_STYLE, manifest)?;
    let entry = match palettes.entry(member.payload_sha256) {
        Entry::Occupied(entry) => return Ok(entry.get().clone()),
        Entry::Vacant(entry) => entry,
    };
    let path = Path::new(&member.path);
    let bytes = catalog
        .read(member)
        .map_err(|error| invalid(path, error.to_string()))?;
    let source = panorama_style(&bytes).map_err(|error| invalid(path, error.to_string()))?;
    let colors = ObjectiveIcon::BRIDGE_BUFFS
        .into_iter()
        .map(|icon| {
            let color = minimap_style_rules(source)
                .filter(|(selector, _)| *selector == icon.minimap_selector())
                .flat_map(|(_, declarations)| declarations.split(';'))
                .filter_map(|declaration| declaration.split_once(':'))
                .filter(|(property, _)| property.trim() == "wash-color")
                .map(|(_, value)| value.trim())
                .last()
                .and_then(|value| value.strip_prefix('#'))
                .filter(|hex| hex.len() == 6)
                .and_then(|hex| u32::from_str_radix(hex, 16).ok())
                .ok_or_else(|| invalid(path, format!("missing RGB wash color for {icon:?}")))?;
            let [_, red, green, blue] = color.to_be_bytes();
            Ok((icon, [red, green, blue]))
        })
        .collect::<Result<_, XtaskError>>()?;
    Ok(entry.insert(colors).clone())
}

fn neutral_camps(placements: &[MapPlacement]) -> Vec<NeutralCampSite> {
    placements
        .iter()
        .filter(|site| site.class_name == "info_neutral_trooper_camp")
        .filter_map(|site| {
            let icon = match site.subclass_name.as_deref()? {
                "neutral_camp_weak" => ObjectiveIcon::WeakCamp,
                "neutral_camp_medium" => ObjectiveIcon::MediumCamp,
                "neutral_camp_strong" => ObjectiveIcon::StrongCamp,
                "neutral_camp_vaults" => ObjectiveIcon::SinnersSacrifice,
                _ => return None,
            };
            Some(NeutralCampSite {
                icon,
                position_units: site.world_position,
            })
        })
        .collect()
}

fn required_member<'catalog>(
    catalog: &'catalog PresentationCatalog,
    name: &str,
    path: &Path,
) -> Result<&'catalog PresentationMember, XtaskError> {
    catalog
        .member(INDEX, name)
        .ok_or_else(|| invalid(path, format!("missing {name}")))
}

fn hud_images(
    catalog: &PresentationCatalog,
    member: &PresentationMember,
    converter: &Path,
    scratch: &Path,
) -> Result<[String; 3], XtaskError> {
    let directory = scratch.join("hud").join(member.payload_sha256.to_string());
    let input = directory.join("input");
    let decoded = directory.join("decoded");
    create_directory(&decoded)?;
    let source = catalog
        .read(member)
        .map_err(|error| invalid(Path::new(&member.path), error.to_string()))?;
    soular_store::replace(&input.join("hud_minimap.vxml_c"), &source)?;
    run_converter(converter, &directory, &input, &decoded)?;
    let path = decoded.join("hud_minimap.xml");
    let xml = fs::read_to_string(&path).map_err(|source| FileError::FileUnreadable {
        path: path.clone(),
        source,
    })?;
    let document =
        roxmltree::Document::parse(&xml).map_err(|error| invalid(&path, error.to_string()))?;
    let backgrounds = document
        .descendants()
        .find(|node| node.attribute("id") == Some("MinimapBackgroundTest"))
        .ok_or_else(|| invalid(&path, "minimap background panel is missing"))?;
    let source_for = |role| {
        let mut matches = backgrounds.children().filter(|node| {
            node.has_tag_name("Image")
                && node.attribute("class").is_some_and(|classes| {
                    classes.split_ascii_whitespace().any(|class| class == role)
                })
        });
        let source = matches
            .next()
            .and_then(|node| node.attribute("src"))
            .and_then(|src| src.strip_prefix("s2r://"))
            .filter(|src| {
                Path::new(src)
                    .extension()
                    .is_some_and(|extension| extension.eq_ignore_ascii_case("vtex"))
                    && matches.next().is_none()
            });
        source
            .map(|src| format!("{src}_c"))
            .ok_or_else(|| invalid(&path, format!("invalid HUD image binding {role}")))
    };
    Ok([
        source_for("backgroundImage1")?,
        source_for("backgroundImage2")?,
        source_for("backgroundImage3")?,
    ])
}

fn read_map_settings(
    root: &Path,
    build: GameVersion,
    placements: &[MapPlacement],
    path: &Path,
) -> Result<MapSettings, XtaskError> {
    let catalog = Catalog::open(root, build).map_err(|error| invalid(path, error.to_string()))?;
    let value = catalog
        .resource(GENERIC_DATA)
        .map_err(|error| invalid(path, error.to_string()))?
        .ok_or_else(|| invalid(path, format!("missing {GENERIC_DATA}")))?;
    let lanes = value
        .get("m_LaneInfo")
        .and_then(Value::as_array)
        .ok_or_else(|| invalid(path, "missing m_LaneInfo"))?;
    let mut colors = BTreeMap::new();
    let mut names = BTreeMap::new();
    for (index, lane) in lanes.iter().enumerate() {
        let Some(color) = lane.get("m_MinimapColor") else {
            continue;
        };
        let rgb = color
            .as_array()
            .and_then(|components| {
                let [red, green, blue] = components else {
                    return None;
                };
                let byte = |value: &Value| u8::try_from(value.as_u32()?).ok();
                Some([byte(red)?, byte(green)?, byte(blue)?])
            })
            .ok_or_else(|| invalid(path, "invalid lane minimap color"))?;
        let index =
            Lane(i16::try_from(index).map_err(|_| invalid(path, "lane index out of range"))?);
        colors.insert(index, rgb);
        if let Some(name) = lane
            .get("m_strLaneName")
            .and_then(Value::as_str)
            .and_then(|label| label.strip_prefix("#Citadel_LaneName"))
            .filter(|name| !name.is_empty())
        {
            names.insert(index, name.to_owned());
        }
    }
    let rift_radius_units = value
        .get("m_KothParams")
        .and_then(|params| params.get("m_flKothRadius"))
        .and_then(Value::as_f64)
        .map(|meters| meters / METERS_PER_WORLD_UNIT)
        .filter(|radius| radius.is_finite() && *radius > 0.0)
        .ok_or_else(|| invalid(path, "missing or invalid m_KothParams.m_flKothRadius"))?;
    Ok(MapSettings {
        lane_colors: colors,
        lane_names: names,
        rift_radius_units,
        patron_pits: patron_pits(&catalog, placements, path)?,
    })
}

fn patron_pits(
    catalog: &Catalog,
    placements: &[MapPlacement],
    path: &Path,
) -> Result<PatronPits, XtaskError> {
    let units = catalog
        .resource(NPC_UNITS)
        .map_err(|error| invalid(path, error.to_string()))?
        .ok_or_else(|| invalid(path, format!("missing {NPC_UNITS}")))?;
    let pit = |subclass: &str| {
        let mut spawns = placements.iter().filter(|placement| {
            placement.class_name == AMBER_PATRON
                && placement.subclass_name.as_deref() == Some(subclass)
        });
        let spawn = spawns
            .next()
            .filter(|_| spawns.next().is_none())
            .ok_or_else(|| invalid(path, format!("expected one Midtown spawn for {subclass}")))?;
        let modifier = units
            .get(subclass)
            .and_then(|unit| unit.get("m_Phase1Modifier"))
            .ok_or_else(|| invalid(path, format!("missing phase-one modifier for {subclass}")))?;
        if modifier.get("m_flForwardOffset").and_then(Value::as_f64) != Some(0.0) {
            return Err(invalid(
                path,
                format!("missing or unsupported Patron pit forward offset for {subclass}"),
            ));
        }
        let radius_units = modifier
            .get("m_flPitRadius")
            .and_then(Value::as_f64)
            .filter(|radius| radius.is_finite() && *radius > 0.0)
            .ok_or_else(|| invalid(path, format!("invalid Patron pit radius for {subclass}")))?;
        Ok(PatronPit {
            position_units: spawn.world_position,
            radius_units,
        })
    };
    Ok(PatronPits {
        amber: pit(AMBER_PATRON)?,
        sapphire: pit(SAPPHIRE_PATRON)?,
    })
}

fn fixed_sites(
    catalog: &PresentationCatalog,
    member: &PresentationMember,
) -> Result<FixedSites, XtaskError> {
    let path = Path::new(&member.path);
    let bytes = catalog
        .read(member)
        .map_err(|error| invalid(path, error.to_string()))?;
    let value = decode_resource_data(&bytes).map_err(|error| invalid(path, error.to_string()))?;
    authored_sites(&value, path)
}

fn authored_sites(entities: &Value, path: &Path) -> Result<FixedSites, XtaskError> {
    let rows = entities
        .get("m_entityKeyValues")
        .and_then(Value::as_array)
        .ok_or_else(|| invalid(path, "missing map entities"))?;
    let mut shrines = Vec::new();
    let mut shrine_lanes = Vec::new();
    let mut shops = Vec::new();
    for values in rows
        .iter()
        .filter_map(|entry| entry.get("keyValues3Data")?.get("values"))
    {
        let class = values.get("classname").and_then(Value::as_str);
        if class == Some("destroyable_building")
            && values
                .get("model")
                .and_then(Value::as_str)
                .is_some_and(|model| model.starts_with("models/npc/shrine_"))
        {
            let position = values
                .get("origin")
                .and_then(super::super::import_presentation_command::map_position)
                .ok_or_else(|| invalid(path, "invalid Shrine position"))?;
            let lane = values
                .get("LaneNum")
                .and_then(Value::as_str)
                .and_then(|lane| lane.parse().ok())
                .map(Lane)
                .ok_or_else(|| invalid(path, "invalid Shrine lane"))?;
            shrines.push(position);
            shrine_lanes.push(lane);
        } else if class == Some("trigger_item_shop")
            && values.get("teamnumber").and_then(Value::as_str) == Some(NEUTRAL_TEAM)
        {
            let position = values
                .get("origin")
                .and_then(super::super::import_presentation_command::map_position)
                .ok_or_else(|| invalid(path, "invalid neutral shop position"))?;
            shops.push(position);
        }
    }
    if shrines.is_empty() {
        return Err(invalid(path, "no authored Shrine positions"));
    }
    if shops.is_empty() {
        return Err(invalid(path, "no authored neutral shop"));
    }
    Ok(FixedSites {
        shrines,
        shrine_lanes,
        shops,
    })
}

#[cfg(test)]
mod tests {
    use soular_test_support::TestResult;

    use super::*;

    fn entity(values: &[(&str, &str)]) -> Value {
        let values = values
            .iter()
            .map(|&(key, value)| (key.to_owned(), Value::String(value.to_owned())))
            .collect();
        let data = BTreeMap::from([("values".to_owned(), Value::Object(values))]);
        Value::Object(BTreeMap::from([(
            "keyValues3Data".to_owned(),
            Value::Object(data),
        )]))
    }

    #[test]
    fn replay_keys_follow_revisions_and_keep_the_authored_path_for_shared_images() {
        let original = PresentationMember {
            path: "panorama/winter/item.vtex_c".to_owned(),
            kind: soular_game_data::PresentationKind::Texture,
            payload_sha256: Sha256::from_content(b"winter"),
            archive_sha256: Sha256::from_content(b"package"),
            archive_index: None,
            offset_bytes: 0,
            archive_size_bytes: 0,
            preload_size_bytes: 0,
            crc32: 0,
        };
        let revised = PresentationMember {
            payload_sha256: Sha256::from_content(b"revised"),
            ..original.clone()
        };
        let alias = PresentationMember {
            path: "panorama/regular/item.vtex_c".to_owned(),
            ..original.clone()
        };
        let mut sources = ReplayImages::default();
        let key = sources.add(&original);
        let revision = sources.add(&revised);
        let shared = sources.add(&alias);
        assert_ne!(key, revision);
        assert_ne!(key, shared);
        assert_eq!(sources.assets[&shared].path, alias.path);
        assert_eq!(sources.add(&original), key);
        assert_eq!(sources.assets.len(), 3);

        let mut reversed = ReplayImages::default();
        assert_eq!(reversed.add(&alias), shared);
        assert_eq!(reversed.add(&revised), revision);
        assert_eq!(reversed.add(&original), key);
    }

    #[test]
    fn every_neutral_shop_of_the_map_is_exported() -> TestResult {
        let shop = |team, origin| {
            entity(&[
                ("classname", "trigger_item_shop"),
                ("teamnumber", team),
                ("origin", origin),
            ])
        };
        let rows = vec![
            entity(&[
                ("classname", "destroyable_building"),
                ("model", "models/npc/shrine_amber.vmdl"),
                ("origin", "0 0 0"),
                ("LaneNum", "1"),
            ]),
            shop("4", "1 0 0"),
            shop("2", "9 0 0"),
            shop("4", "2 0 0"),
            shop("4", "3 0 0"),
        ];
        let entities = Value::Object(BTreeMap::from([(
            "m_entityKeyValues".to_owned(),
            Value::Array(rows),
        )]));
        let sites = authored_sites(&entities, Path::new("default_ents.vents_c"))?;
        assert_eq!(
            sites.shops,
            [[1.0, 0.0, 0.0], [2.0, 0.0, 0.0], [3.0, 0.0, 0.0]]
        );
        Ok(())
    }
}
