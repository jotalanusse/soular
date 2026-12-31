use std::collections::BTreeMap;
use std::path::Path;

use soular_game_data::Value;
use soular_game_data::{
    MapPlacement, MapPlacementData, PresentationMap, PresentationPackage, payload_path,
};
use soular_game_data::{SourceError, decode_resource_data};

use crate::error::XtaskError;
use crate::files::read_bytes;
use crate::game_data::fetch_assets_command::invalid;

const BOUNDARY_CLASS: &str = "citadel_minimap_boundary";
const PLACEMENT_CLASSES: &[&str] = &[
    BOUNDARY_CLASS,
    "citadel_item_powerup_spawner",
    "citadel_trigger_idol_return",
    "citadel_trigger_teleport",
    "info_neutral_trooper_camp",
    "info_teleport_location",
    "item_crate_spawn",
    "npc_barrack_boss",
    "npc_boss_tier2",
    "npc_boss_tier3",
    "trigger_midboss_shield",
];

pub(crate) fn position(value: &Value) -> Option<[f64; 3]> {
    if let Some([x, y, z]) = value.as_array() {
        return Some([x.as_f64()?, y.as_f64()?, z.as_f64()?])
            .filter(|p| p.iter().all(|v| v.is_finite()));
    }
    let mut parts = value.as_str()?.split_ascii_whitespace();
    let mut values = [0.0_f64; 3];
    for value in &mut values {
        *value = parts.next()?.parse().ok()?;
    }
    (parts.next().is_none() && values.iter().all(|value| value.is_finite())).then_some(values)
}

pub(super) fn extract(
    root: &Path,
    packages: &BTreeMap<String, PresentationPackage>,
) -> Result<BTreeMap<String, PresentationMap>, XtaskError> {
    let mut maps = BTreeMap::new();
    for (package_name, package) in packages {
        let Some(map) = package_name
            .strip_prefix("game/citadel/maps/")
            .and_then(|path| path.strip_suffix(".vpk"))
            .filter(|path| !path.contains('/'))
        else {
            continue;
        };
        let entities = format!("maps/{map}/entities/default_ents.vents_c");
        let Some(member) = package.members.get(&entities) else {
            continue;
        };
        let path = payload_path(root, &entities, member.payload_sha256)?;
        let bytes = read_bytes(&path)?;
        let placement_data = match decode_resource_data(&bytes) {
            Ok(value) => placements(&value)
                .ok_or_else(|| invalid(&path, format!("{entities} has no entity list")))?,
            Err(SourceError::UnsupportedKv3Format) => MapPlacementData::UnsupportedFormat,
            Err(problem) => return Err(invalid(&path, format!("{entities}: {problem}"))),
        };
        maps.insert(
            map.to_owned(),
            PresentationMap {
                package: package_name.clone(),
                entities,
                placement_data,
            },
        );
    }
    Ok(maps)
}

fn placements(value: &Value) -> Option<MapPlacementData> {
    let rows = value.get("m_entityKeyValues").and_then(Value::as_array)?;
    let mut placements = Vec::new();
    for row in rows {
        let Some(entity) = row
            .get("keyValues3Data")
            .and_then(|value| value.get("values"))
        else {
            return Some(MapPlacementData::UnsupportedFormat);
        };
        let Some(class_name) = entity
            .get("classname")
            .and_then(Value::as_str)
            .filter(|name| PLACEMENT_CLASSES.contains(name))
        else {
            continue;
        };
        let Some(world_position) = entity.get("origin").and_then(position) else {
            continue;
        };
        let subclass_name = entity
            .get("subclass_name")
            .and_then(Value::as_str)
            .map(str::to_owned);
        placements.push(MapPlacement {
            class_name: class_name.to_owned(),
            subclass_name,
            world_position,
        });
    }
    let mut boundaries = placements
        .iter()
        .filter(|placement| placement.class_name == BOUNDARY_CLASS);
    let bounds = boundaries
        .next()
        .zip(boundaries.next())
        .and_then(|(first, second)| {
            boundaries.next().is_none().then(|| {
                let [x1, y1, _] = first.world_position;
                let [x2, y2, _] = second.world_position;
                [[x1.min(x2), y1.min(y2)], [x1.max(x2), y1.max(y2)]]
            })
        });
    Some(MapPlacementData::Decoded { bounds, placements })
}
