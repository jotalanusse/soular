use std::collections::{BTreeMap, BTreeSet};

use soular_definitions::{
    Emitter, GameplayCoefficients, GameplayDefinition, GameplayHero, GameplayLowHealthRule,
    GameplayScaling, GameplaySet, GameplayStore, GameplayValue, GameplayWeapon, StoredGameplay,
    VersionTable,
};
use soular_ids::Sha256;

use crate::CodegenError;

pub fn render_gameplay(
    store: &GameplayStore,
    versions: &VersionTable,
) -> Result<String, CodegenError> {
    let inputs = store.load(versions)?;
    let mut emitter = Emitter::default();
    render_names(&inputs, &mut emitter);
    render_heroes(&inputs, &mut emitter);
    render_weapons(&inputs, &mut emitter);
    render_definitions(&inputs, &mut emitter);
    render_sets(&inputs, &mut emitter);
    render_game_versions(&inputs, versions, &mut emitter);
    Ok(emitter.into_string())
}

fn render_names(inputs: &StoredGameplay, emitter: &mut Emitter) {
    let names: BTreeSet<_> = inputs
        .definitions
        .values()
        .map(|definition| definition.name.as_str())
        .chain(inputs.weapons.values().map(|weapon| weapon.name.as_str()))
        .collect();
    emitter.line("impl DefinitionName<'static> {");
    for name in names {
        if name.starts_with(|character: char| character.is_ascii_lowercase())
            && name
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
        {
            let identifier = name.to_ascii_uppercase();
            emitter.line(format_args!(
                "pub const {identifier}: Self = Self({name:?});"
            ));
        }
    }
    emitter.line("}");
}

fn render_heroes(inputs: &StoredGameplay, emitter: &mut Emitter) {
    emitter.line("static HEROES: &[Hero] = &[");
    for GameplayHero {
        id,
        name,
        name_english,
        starting_stats,
        primary_weapon,
        low_health_override,
    } in inputs.heroes.values()
    {
        let low_health_override = low_health_override.map_or_else(
            || "None".to_owned(),
            |rule| format!("Some({})", health_rule(rule)),
        );
        let primary_weapon = wrapped_name("DefinitionName", primary_weapon.as_deref());
        emitter.line(format_args!(
            "Hero {{ id: HeroId({id}), name: {name:?}, name_english: {name_english:?}, primary_weapon: {primary_weapon}, low_health_override: {low_health_override}, starting_stats: "
        ));
        render_values(starting_stats, emitter);
        emitter.line("},");
    }
    emitter.line("];");
}

fn render_weapons(inputs: &StoredGameplay, emitter: &mut Emitter) {
    emitter.line("static WEAPONS: &[Weapon] = &[");
    for GameplayWeapon {
        name,
        primary_profile,
    } in inputs.weapons.values()
    {
        emitter.line(format_args!(
            "Weapon {{ name: DefinitionName({name:?}), primary_profile: "
        ));
        if let Some(profile) = primary_profile {
            emitter.text("Some(");
            render_values(profile, emitter);
            emitter.line(")},");
        } else {
            emitter.line("None },");
        }
    }
    emitter.line("];");
}

fn render_definitions(inputs: &StoredGameplay, emitter: &mut Emitter) {
    emitter.line("static DEFINITIONS: &[Definition] = &[");
    for GameplayDefinition {
        name,
        kind,
        item_tier,
        properties,
    } in inputs.definitions.values()
    {
        let kind = wrapped_name("AbilityKind", kind.as_deref());
        let tier = wrapped_name("ItemTier", item_tier.as_deref());
        emitter.line(format_args!(
            "Definition {{ name: DefinitionName({name:?}), kind: {kind}, item_tier: {tier}, properties: &["
        ));
        for (name, property) in properties {
            let base = optional_value(property.base.as_ref());
            let street_brawl = optional_value(property.street_brawl.as_ref());
            let disabled = optional_value(property.disabled.as_ref());
            let scaling = optional_scaling(property.scaling.as_ref());
            emitter.line(format_args!(
                "Property {{ name: PropertyName({name:?}), base: {base}, street_brawl: {street_brawl}, disabled: {disabled}, scaling: {scaling} }},"
            ));
        }
        emitter.line("] },");
    }
    emitter.line("];");
}

fn render_sets(inputs: &StoredGameplay, emitter: &mut Emitter) {
    let hero_positions = positions(&inputs.heroes);
    let weapon_positions = positions(&inputs.weapons);
    let definition_positions = positions(&inputs.definitions);
    emitter.line("static SETS: &[Set] = &[");
    for GameplaySet {
        heroes,
        weapons,
        definitions,
        released_heroes,
        low_health,
    } in inputs.sets.values()
    {
        emitter.line(format_args!(
            "Set {{ low_health: {}, heroes: &[",
            health_rule(*low_health)
        ));
        for hero in heroes.values() {
            let position = hero_positions[&hero.sha256];
            emitter.line(format_args!("&HEROES[{position}],"));
        }
        emitter.line("], weapons: &[");
        for sha256 in weapons.values() {
            let position = weapon_positions[sha256];
            emitter.line(format_args!("&WEAPONS[{position}],"));
        }
        emitter.line("], definitions: &[");
        for sha256 in definitions.values() {
            let position = definition_positions[sha256];
            emitter.line(format_args!("&DEFINITIONS[{position}],"));
        }
        emitter.line("], released_heroes: &[");
        for id in released_heroes {
            emitter.line(format_args!("HeroId({id}),"));
        }
        emitter.line("] },");
    }
    emitter.line("];");
}

fn render_game_versions(inputs: &StoredGameplay, versions: &VersionTable, emitter: &mut Emitter) {
    let set_positions = positions(&inputs.sets);
    emitter.line("static GAME_VERSIONS: &[Gameplay] = &[");
    for (version, entry) in versions.entries() {
        let Some(manifest) = inputs.game_versions.get(version) else {
            continue;
        };
        let position = set_positions[&manifest.set_sha256];
        let provenance = &manifest.provenance;
        let revision = provenance.source_revision;
        let revision = format!("0x{:04x}_{:04x}", revision >> 16, revision & 0xffff);
        let content = provenance.content_manifest_id.to_string();
        let library = entry.library_manifest_id.to_string();
        let heroes = provenance.heroes_resource_sha256.as_bytes();
        let abilities = provenance.abilities_resource_sha256.as_bytes();
        emitter.line(format_args!(
            "Gameplay {{ game_version: GameVersion({version}), set: &SETS[{position}], source: GameplaySource {{
                revision: {revision}, content_manifest_id: {content:?}, library_manifest_id: {library:?},
                heroes_resource_sha256: Sha256::from_bytes({heroes:?}),
                abilities_resource_sha256: Sha256::from_bytes({abilities:?}),
            }} }},"
        ));
    }
    emitter.line("];");
}

fn render_values(values: &BTreeMap<String, GameplayValue>, emitter: &mut Emitter) {
    emitter.line("&[");
    for (key, value) in values {
        let value = value_expression(value);
        emitter.line(format_args!("({key:?}, {value}),"));
    }
    emitter.line("]");
}

fn optional_value(value: Option<&GameplayValue>) -> String {
    value.map_or_else(
        || "None".to_owned(),
        |value| format!("Some({})", value_expression(value)),
    )
}

fn value_expression(value: &GameplayValue) -> String {
    let (variant, argument) = match value {
        GameplayValue::Boolean(value) => ("Boolean", value.to_string()),
        GameplayValue::Number(number) => ("Number", float_literal(*number)),
        GameplayValue::Meters(meters) => ("Meters", float_literal(*meters)),
        GameplayValue::Text(text) => ("Text", format!("{text:?}")),
        GameplayValue::Source(_) => return "AuthoredValue::Other".to_owned(),
    };
    format!("AuthoredValue::{variant}({argument})")
}

fn optional_scaling(scaling: Option<&GameplayScaling>) -> String {
    let Some(scaling) = scaling else {
        return "None".to_owned();
    };
    let payload = match scaling {
        GameplayScaling::SingleStat { stat, coefficients } => {
            let coefficients = coefficients_expression(coefficients);
            format!(
                "SingleStat(SingleStatScaling {{ stat: {stat:?}, coefficients: {coefficients} }})"
            )
        }
        GameplayScaling::HealingBoon(coefficients) => {
            format!("HealingBoon({})", coefficients_expression(coefficients))
        }
        GameplayScaling::HealingSpirit(coefficients) => {
            format!("HealingSpirit({})", coefficients_expression(coefficients))
        }
        GameplayScaling::Other { class, .. } => format!("Other {{ class: {class:?} }}"),
    };
    format!("Some(AuthoredScaling::{payload})")
}

fn coefficients_expression(coefficients: &GameplayCoefficients) -> String {
    let optional_float = |value: Option<f64>| {
        value.map_or_else(
            || "None".to_owned(),
            |number| format!("Some({})", float_literal(number)),
        )
    };
    let normal = optional_float(coefficients.normal);
    let street_brawl = optional_float(coefficients.street_brawl);
    format!("ScaleCoefficients {{ normal: {normal}, street_brawl: {street_brawl} }}")
}

fn float_literal(number: f64) -> String {
    let text = format!("{number:?}");
    let (mantissa, exponent) = text
        .find('e')
        .map_or((text.as_str(), ""), |at| text.split_at(at));
    let (integer, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let (sign, integer) = integer
        .strip_prefix('-')
        .map_or(("", integer), |digits| ("-", digits));
    let groups = |digits: &[u8]| {
        digits
            .chunks(3)
            .map(|group| String::from_utf8_lossy(group).into_owned())
            .collect::<Vec<_>>()
    };
    let reversed: Vec<u8> = integer.bytes().rev().collect();
    let integer: String = groups(&reversed).join("_").chars().rev().collect();
    let point = if fraction.is_empty() { "" } else { "." };
    let fraction = groups(fraction.as_bytes()).join("_");
    format!("{sign}{integer}{point}{fraction}{exponent}")
}

fn wrapped_name(constructor: &str, value: Option<&str>) -> String {
    value.map_or_else(
        || "None".to_owned(),
        |name| format!("Some({constructor}({name:?}))"),
    )
}

fn positions<T>(records: &BTreeMap<Sha256, T>) -> BTreeMap<Sha256, usize> {
    records.keys().copied().zip(0..).collect()
}

fn health_rule(rule: GameplayLowHealthRule) -> String {
    let [min, max, start, end] = rule.values();
    format!(
        "LowHealthRule {{ min_health: {min:?}, max_health: {max:?}, fraction_at_min: {start:?}, fraction_at_max: {end:?} }}"
    )
}
