use std::collections::BTreeMap;
use std::path::Path;

use soular_game_data::package_path;
use soular_game_data::{
    DefinitionIcon, HeroArt, PresentationBinding, PresentationBindings, PresentationPackage,
    PresentationTarget, payload_path,
};
use soular_game_data::{
    HEROES_RESOURCE_PATH, decode_resource_data, decode_vdata, external_references, panorama_style,
};
use soular_ids::{HeroId, Sha256};

use crate::error::{FileError, XtaskError};
use crate::files::read_bytes;
use crate::game_data::fetch_assets_command::{INDEX, invalid};
use crate::game_data::{MINIMAP_STYLE, minimap_style_rules};

const DEFINITION_FIELDS: &[(&str, &[(DefinitionIcon, &str)])] = &[
    (
        "scripts/abilities.vdata_c",
        &[
            (DefinitionIcon::Ability, "m_strAbilityImage"),
            (DefinitionIcon::Shop, "m_strShopIconLarge"),
        ],
    ),
    (
        "scripts/npc_units.vdata_c",
        &[(DefinitionIcon::Unit, "m_strCustomUnitIcon")],
    ),
    (
        "scripts/misc.vdata_c",
        &[(DefinitionIcon::Ping, "m_strPingIcon")],
    ),
];

pub(in crate::game_data) fn compiled_path(authored: &str) -> Option<String> {
    let authored = authored.replace('\\', "/").to_ascii_lowercase();
    let path = authored.strip_prefix("s2r://").unwrap_or(&authored);
    if let Some(image) = path.strip_prefix("file://{images}/") {
        let (stem, extension) = image.rsplit_once('.')?;
        if extension == "svg" {
            return Some(format!("panorama/images/{stem}.vsvg_c"));
        }
        return Some(format!("panorama/images/{stem}_{extension}.vtex_c"));
    }
    let (_, extension) = path.rsplit_once('.')?;
    match extension {
        "vmap" | "vtex" | "vsvg" => Some(format!("{path}_c")),
        "vmap_c" | "vtex_c" | "vsvg_c" => Some(path.to_owned()),
        _ => None,
    }
}

pub(super) fn extract(
    root: &Path,
    package_hashes: &BTreeMap<String, Sha256>,
) -> Result<PresentationBindings, XtaskError> {
    let mut packages = BTreeMap::new();
    for (name, &hash) in package_hashes {
        let path = package_path(root, name, hash)?;
        let bytes = read_bytes(&path)?;
        if Sha256::from_content(&bytes) != hash {
            return Err(invalid(&path, "package object fails its SHA-256 check"));
        }
        let package: PresentationPackage = serde_json::from_slice(&bytes)
            .map_err(|source| FileError::InvalidJson { path, source })?;
        packages.insert(name.clone(), package);
    }
    let main = &packages[INDEX];
    let mut bindings = PresentationBindings::default();
    let read_definition = |name: &str| -> Result<Vec<u8>, XtaskError> {
        let member = main
            .members
            .get(name)
            .ok_or_else(|| invalid(root, format!("{name} is missing")))?;
        Ok(read_bytes(&payload_path(
            root,
            name,
            member.payload_sha256,
        )?)?)
    };
    let heroes = read_definition(HEROES_RESOURCE_PATH)?;
    let values = decode_vdata(&heroes)
        .map_err(|problem| invalid(root, format!("{HEROES_RESOURCE_PATH}: {problem}")))?;
    for (name, hero) in values.as_object().into_iter().flatten() {
        let Some(id) = hero
            .get("m_HeroID")
            .and_then(soular_game_data::Value::as_u32)
        else {
            continue;
        };
        let roles = field_bindings(&packages, HEROES_RESOURCE_PATH, hero, HeroArt::FIELDS);
        if !roles.is_empty() && bindings.heroes.insert(HeroId(id), roles).is_some() {
            return Err(invalid(root, format!("duplicate hero ID {id} ({name})")));
        }
    }
    for &(path, fields) in DEFINITION_FIELDS {
        let bytes = read_definition(path)?;
        let values =
            decode_vdata(&bytes).map_err(|problem| invalid(root, format!("{path}: {problem}")))?;
        for (name, definition) in values.as_object().into_iter().flatten() {
            let entries = field_bindings(&packages, path, definition, fields);
            if !entries.is_empty() {
                bindings
                    .definitions
                    .entry(name.clone())
                    .or_default()
                    .extend(entries);
            }
        }
    }
    for (path, member) in &main.members {
        let Some(name) = path
            .strip_prefix("materials/minimap/")
            .and_then(|name| name.strip_suffix(".vmat_c"))
        else {
            continue;
        };
        let bytes = read_bytes(&payload_path(root, path, member.payload_sha256)?)?;
        let authored = minimap_color(&bytes, path, root)?;
        if let Some((field, authored)) = authored {
            bindings
                .minimaps
                .insert(name.to_owned(), binding(&packages, path, field, authored));
        }
    }
    bindings.minimap_styles = minimap_styles(root, &packages)?;
    bindings.maps = super::maps::extract(root, &packages)?;
    Ok(bindings)
}

fn minimap_styles(
    root: &Path,
    packages: &BTreeMap<String, PresentationPackage>,
) -> Result<BTreeMap<String, Vec<PresentationBinding>>, XtaskError> {
    let Some(member) = packages[INDEX].members.get(MINIMAP_STYLE) else {
        return Ok(BTreeMap::new());
    };
    let path = payload_path(root, MINIMAP_STYLE, member.payload_sha256)?;
    let bytes = read_bytes(&path)?;
    let source = panorama_style(&bytes).map_err(|problem| invalid(&path, problem.to_string()))?;
    let mut styles = BTreeMap::<String, Vec<PresentationBinding>>::new();
    for (selector, declarations) in minimap_style_rules(source) {
        let urls = declarations.split(';').filter_map(|declaration| {
            let (property, value) = declaration.split_once(':')?;
            let authored = value.trim().strip_prefix("url(\"")?.strip_suffix("\")")?;
            (property.trim() == "background-image" && authored.starts_with("s2r://"))
                .then_some(authored)
        });
        for authored in urls {
            let bindings = styles.entry(selector.to_owned()).or_default();
            if !bindings.iter().any(|entry| entry.authored_path == authored) {
                bindings.push(binding(packages, MINIMAP_STYLE, selector, authored));
            }
        }
    }
    Ok(styles)
}

fn field_bindings<Role: Copy + Ord>(
    packages: &BTreeMap<String, PresentationPackage>,
    path: &str,
    value: &soular_game_data::Value,
    fields: &[(Role, &str)],
) -> BTreeMap<Role, PresentationBinding> {
    fields
        .iter()
        .filter_map(|&(role, field)| {
            let authored = value
                .get(field)?
                .as_str()
                .filter(|value| !value.is_empty())?;
            Some((role, binding(packages, path, field, authored)))
        })
        .collect()
}

fn binding(
    packages: &BTreeMap<String, PresentationPackage>,
    declaring_member: &str,
    field: &str,
    authored: &str,
) -> PresentationBinding {
    let target = compiled_path(authored).and_then(|member| {
        let scene = member
            .strip_suffix(".vmap_c")
            .map(|stem| format!("game/citadel/{stem}.vpk"));
        let names = scene
            .as_deref()
            .into_iter()
            .chain([INDEX, "game/core/pak01_dir.vpk"]);
        for package in names {
            if packages
                .get(package)
                .is_some_and(|package| package.members.contains_key(&member))
            {
                return Some(PresentationTarget {
                    package: package.to_owned(),
                    member,
                });
            }
        }
        None
    });
    PresentationBinding {
        declaring_member: declaring_member.to_owned(),
        field: field.to_owned(),
        authored_path: authored.to_owned(),
        target,
    }
}

fn minimap_color<'data>(
    bytes: &'data [u8],
    path: &str,
    root: &Path,
) -> Result<Option<(&'static str, &'data str)>, XtaskError> {
    let references = external_references(bytes)
        .map_err(|problem| invalid(root, format!("{path}: {problem}")))?;
    if let Ok(value) = decode_resource_data(bytes)
        && let Some(soular_game_data::Value::Array(textures)) = value.get("m_textureParams")
        && let Some(color) = textures.iter().find_map(|texture| {
            (texture.get("m_name")?.as_str()? == "g_tColor")
                .then(|| texture.get("m_pValue")?.as_str())
                .flatten()
        })
    {
        return Ok(references
            .into_iter()
            .find(|reference| *reference == color)
            .map(|reference| ("g_tColor", reference)));
    }
    let mut textures = references.into_iter().filter(|path| {
        Path::new(path)
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("vtex"))
    });
    let Some(reference) = textures.next() else {
        return Ok(None);
    };
    Ok(textures.next().is_none().then_some(("RERL", reference)))
}
