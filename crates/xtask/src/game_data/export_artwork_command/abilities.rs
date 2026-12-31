use std::path::Path;

use soular_game_data::{
    ABILITIES_RESOURCE_PATH, HEROES_RESOURCE_PATH, decode_vdata, english_localization,
};
use soular_game_data::{
    AbilityDefinitions, DefinitionIcon, HeroAbilityArtwork, PresentationCatalog,
    PresentationMember, PropertyValue, SignatureAbilityArtwork, Value,
};
use soular_ids::HeroId;

use crate::error::XtaskError;
use crate::files::read_text;
use crate::game_data::fetch_assets_command::{INDEX, invalid};

const SIGNATURE_SLOTS: [&str; 4] = [
    "ESlot_Signature_1",
    "ESlot_Signature_2",
    "ESlot_Signature_3",
    "ESlot_Signature_4",
];

pub(super) fn collect(
    catalog: &PresentationCatalog,
    manifest: &Path,
    localization: &Path,
    mut bundle_key: impl FnMut(&PresentationMember) -> String,
) -> Result<HeroAbilityArtwork, XtaskError> {
    let heroes = vdata(catalog, manifest, HEROES_RESOURCE_PATH)?;
    let abilities = vdata(catalog, manifest, ABILITIES_RESOURCE_PATH)?;
    let abilities = AbilityDefinitions::from_vdata(&abilities)
        .ok_or_else(|| invalid(manifest, "invalid ability definitions"))?;
    let names = english_localization(&read_text(localization)?, |key| {
        abilities.get(key).is_some()
    })
    .map_err(|error| invalid(localization, error.to_string()))?;
    let heroes = heroes
        .as_object()
        .ok_or_else(|| invalid(manifest, "invalid hero definitions"))?;
    Ok(heroes
        .values()
        .filter_map(|hero| {
            let id = HeroId(hero.get("m_HeroID")?.as_u32()?);
            let bindings = hero.get("m_mapBoundAbilities")?;
            let slots = SIGNATURE_SLOTS.map(|slot| {
                let name = bindings.get(slot)?.as_str()?;
                let definition = abilities.get(name)?;
                let has_cooldown = ["AbilityCooldown", "AbilityCooldownBetweenCharge"]
                    .into_iter()
                    .any(|property| {
                        matches!(definition.property(property).and_then(|property| property.base()),
                            Some(PropertyValue::Number(seconds)) if seconds > 0.0)
                    });
                let icon = catalog
                    .definition_icon(name, DefinitionIcon::Ability)
                    .and_then(|binding| catalog.resolve(binding, None))
                    .map(&mut bundle_key);
                Some(SignatureAbilityArtwork {
                    definition: name.to_owned(),
                    name_english: names.get(name).cloned(),
                    icon,
                    has_cooldown,
                })
            });
            Some((id, slots))
        })
        .collect())
}

fn vdata(
    catalog: &PresentationCatalog,
    manifest: &Path,
    resource: &str,
) -> Result<Value, XtaskError> {
    let member = catalog
        .member(INDEX, resource)
        .ok_or_else(|| invalid(manifest, format!("missing {resource}")))?;
    let bytes = catalog
        .read(member)
        .map_err(|error| invalid(manifest, error.to_string()))?;
    decode_vdata(&bytes).map_err(|error| invalid(manifest, error.to_string()))
}
