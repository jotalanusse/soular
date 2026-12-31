use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use soular_definitions::GameplayLowHealthRule;
use soular_game_data::Value;
use soular_schema_builder::{LibraryImage, hero_float_defaults};

use super::invalid;
use crate::error::XtaskError;

pub(super) fn native_rule(server: &Path) -> Result<GameplayLowHealthRule, XtaskError> {
    let image = LibraryImage::open(server).map_err(|e| invalid(server, e.to_string()))?;
    let values = hero_float_defaults(&image, GameplayLowHealthRule::FIELDS)
        .map_err(|e| invalid(server, e.to_string()))?;
    GameplayLowHealthRule::from_values(values)
        .ok_or_else(|| invalid(server, "invalid native low-health thresholds"))
}

pub(super) fn hero_rule(
    name: &str,
    definitions: &BTreeMap<String, Value>,
    defaults: GameplayLowHealthRule,
    path: &Path,
) -> Result<Option<GameplayLowHealthRule>, XtaskError> {
    let mut values = [None; 4];
    let mut visited = BTreeSet::new();
    let mut next = Some(name);
    while let Some(parent) = next {
        if !visited.insert(parent) {
            return Err(invalid(
                path,
                format!("cyclic hero inheritance at {parent}"),
            ));
        }
        let raw = definitions
            .get(parent)
            .ok_or_else(|| invalid(path, format!("missing hero {parent}")))?;
        for (slot, key) in values.iter_mut().zip(GameplayLowHealthRule::FIELDS) {
            if slot.is_none()
                && let Some(value) = raw.get(key)
            {
                let value = value
                    .as_f64()
                    .ok_or_else(|| invalid(path, format!("invalid {parent}.{key}")))?;
                #[expect(
                    clippy::cast_possible_truncation,
                    reason = "the hero schema declares these fields float32"
                )]
                {
                    *slot = Some(value as f32);
                }
            }
        }
        next = raw
            .get("_base")
            .map(|v| v.as_str().ok_or_else(|| invalid(path, "invalid hero base")))
            .transpose()?;
    }
    let default_values = defaults.values();
    let rule = GameplayLowHealthRule::from_values(std::array::from_fn(|i| {
        values[i].unwrap_or(default_values[i])
    }))
    .ok_or_else(|| invalid(path, format!("invalid low-health rule for {name}")))?;
    Ok((rule != defaults).then_some(rule))
}
