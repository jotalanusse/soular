#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::Path;

use soular_definitions::{GameplaySet, GameplayStore, VersionTable};
use soular_game_data::{ABILITIES_RESOURCE_PATH, HEROES_RESOURCE_PATH, english_localization};
use soular_game_data::{
    ArtworkManifest, AssetsManifest, Catalog, DefinitionIcon, DesktopIcon, HeroArt, ObjectiveIcon,
    PresentationBinding, PresentationCatalog, PresentationMember, Value, hero_artwork_key,
    manifest_path,
};
use soular_ids::{GameVersion, HeroId};

use crate::error::XtaskError;
use crate::files::{read_text, write_line};
use crate::game_data::fetch_assets_command::{
    AssetStore, ENGLISH_HERO_LOCALIZATION, ENGLISH_ITEM_NAMES, INDEX, invalid,
};
use crate::game_data::import_presentation_command::compiled_path;

#[derive(Default)]
pub(in crate::game_data) struct Coverage {
    builds: usize,
    heroes: usize,
    slots: usize,
    objectives: usize,
    shop_items: usize,
    absent_variants: Vec<String>,
}

impl Coverage {
    pub(in crate::game_data) fn report(&self, output: &mut impl Write) -> Result<(), XtaskError> {
        for absence in &self.absent_variants {
            write_line(output, &format!("unauthored alternate: {absence}"))?;
        }
        write_line(
            output,
            &format!(
                "{} builds, {} released hero records, {} signature slots, {} objective icons, {} shop item bindings, {} unauthored alternates verified",
                self.builds,
                self.heroes,
                self.slots,
                self.objectives,
                self.shop_items,
                self.absent_variants.len()
            ),
        )
    }
}

struct BuildArtwork<'a> {
    build: GameVersion,
    path: &'a Path,
    manifest: &'a ArtworkManifest,
    presentation: &'a PresentationCatalog,
}

impl BuildArtwork<'_> {
    fn heroes(
        &self,
        gameplay: &GameplaySet,
        heroes: &Value,
        abilities: &Value,
        names: &BTreeMap<String, String>,
        coverage: &mut Coverage,
    ) -> Result<(), XtaskError> {
        let sources = heroes
            .as_object()
            .ok_or_else(|| invalid(self.path, "invalid hero definitions"))?;
        if gameplay.released_heroes.is_empty() {
            return Err(invalid(self.path, "source has no released heroes"));
        }
        for &id in &gameplay.released_heroes {
            if !self
                .manifest
                .hero_art
                .get(&id)
                .is_some_and(|roles| roles.contains_key(&HeroArt::SmallPortrait))
            {
                return Err(invalid(
                    self.path,
                    format!(
                        "general artwork has no small portrait for released hero {id} in build {}",
                        self.build
                    ),
                ));
            }
            let name = gameplay
                .heroes
                .get(&id)
                .map(|hero| hero.name.as_str())
                .ok_or_else(|| invalid(self.path, format!("released hero {id} has no record")))?;
            let hero = sources
                .get(name)
                .ok_or_else(|| invalid(self.path, format!("{name} has no hero definition")))?;
            self.portraits(id, name, hero, coverage)?;
            coverage.slots += self.slots(id, name, hero, abilities, names)?;
        }
        coverage.heroes += gameplay.released_heroes.len();
        Ok(())
    }

    fn portraits(
        &self,
        id: HeroId,
        name: &str,
        hero: &Value,
        coverage: &mut Coverage,
    ) -> Result<(), XtaskError> {
        let map = self
            .manifest
            .replay_maps
            .get(&self.build)
            .ok_or_else(|| invalid(self.path, "missing replay map"))?;
        for &(role, field) in HeroArt::FIELDS {
            if !role.needs_portrait_layout() && role != HeroArt::Minimap {
                continue;
            }
            let label = format!("{name} {role:?}");
            let uri = hero
                .get(field)
                .and_then(Value::as_str)
                .filter(|uri| !uri.is_empty());
            let binding = self.presentation.hero_art(id, role);
            let key = self
                .manifest
                .hero_art
                .get(&id)
                .and_then(|roles| roles.get(&role));
            let Some(uri) = uri else {
                if matches!(role, HeroArt::CriticalCard | HeroArt::GloatCard)
                    && binding.is_none()
                    && (self.build != self.manifest.game_version || key.is_none())
                {
                    coverage
                        .absent_variants
                        .push(format!("{} {name} {role:?}", self.build));
                    continue;
                }
                return Err(invalid(
                    self.path,
                    format!("{label}: missing or conflicting authored field {field}"),
                ));
            };
            let member = self.authored(&label, field, uri, binding)?;
            if self.build == self.manifest.game_version {
                self.image(&label, member, key.map(String::as_str))?;
            }
            if role == HeroArt::Minimap {
                self.image(
                    &label,
                    member,
                    map.hero_portraits.get(&id).map(String::as_str),
                )?;
            }
        }
        Ok(())
    }

    fn slots(
        &self,
        id: HeroId,
        name: &str,
        hero: &Value,
        abilities: &Value,
        names: &BTreeMap<String, String>,
    ) -> Result<usize, XtaskError> {
        let slots = self
            .manifest
            .signature_abilities
            .get(&self.build)
            .and_then(|heroes| heroes.get(&id))
            .ok_or_else(|| invalid(self.path, format!("{name}: missing signature slots")))?;
        for (index, actual) in slots.iter().enumerate() {
            let slot = index + 1;
            let field = format!("ESlot_Signature_{slot}");
            let label = format!("build {} {name} slot {slot}", self.build);
            let definition = hero
                .get("m_mapBoundAbilities")
                .and_then(|bindings| bindings.get(&field))
                .and_then(Value::as_str)
                .ok_or_else(|| invalid(self.path, format!("{label}: no authored {field}")))?;
            let actual = actual
                .as_ref()
                .ok_or_else(|| invalid(self.path, format!("{label}: missing {definition}")))?;
            if actual.definition != definition
                || actual.name_english.as_ref() != names.get(definition)
                || actual.name_english.is_none()
            {
                return Err(invalid(
                    self.path,
                    format!(
                        "{label}: expected {definition} and its English localization, found {actual:?}"
                    ),
                ));
            }
            let field = "m_strAbilityImage";
            let uri = abilities
                .get(definition)
                .and_then(|entry| entry.get(field))
                .and_then(Value::as_str)
                .filter(|uri| !uri.is_empty())
                .ok_or_else(|| {
                    invalid(self.path, format!("{label}: {definition} has no {field}"))
                })?;
            let label = format!("{label} {definition}");
            let member = self.authored(
                &label,
                field,
                uri,
                self.presentation
                    .definition_icon(definition, DefinitionIcon::Ability),
            )?;
            self.image(&label, member, actual.icon.as_deref())?;
        }
        Ok(slots.len())
    }

    fn objectives(&self, coverage: &mut Coverage) -> Result<(), XtaskError> {
        let map = self
            .manifest
            .replay_maps
            .get(&self.build)
            .ok_or_else(|| invalid(self.path, "missing map"))?;
        for role in ObjectiveIcon::ALL {
            let selector = role.minimap_selector();
            let Some([binding]) = self.presentation.minimap_style(selector) else {
                return Err(invalid(
                    self.path,
                    format!("expected one authored image for {selector}"),
                ));
            };
            let member =
                self.authored(selector, selector, &binding.authored_path, Some(binding))?;
            self.image(
                selector,
                member,
                map.objective_icons.get(&role).map(String::as_str),
            )?;
            if ObjectiveIcon::BRIDGE_BUFFS.contains(&role) {
                let key = &map.objective_icons[&role];
                if !map.bridge_buff_colors.contains_key(&role)
                    || self.manifest.assets[key].extension() != "svg"
                {
                    return Err(invalid(
                        self.path,
                        format!("{selector} requires a tint color and a vector image"),
                    ));
                }
            }
            coverage.objectives += 1;
        }
        Ok(())
    }

    fn latest_bindings(
        &self,
        heroes: &Value,
        checked_heroes: &mut BTreeSet<HeroId>,
        checked_definitions: &mut BTreeSet<String>,
    ) -> Result<(), XtaskError> {
        let bindings = self.presentation.bindings();
        for (name, hero) in heroes
            .as_object()
            .ok_or_else(|| invalid(self.path, "invalid hero definitions"))?
        {
            let Some(id) = hero.get("m_HeroID").and_then(Value::as_u32).map(HeroId) else {
                continue;
            };
            let Some(roles) = bindings.heroes.get(&id) else {
                continue;
            };
            if !checked_heroes.insert(id) {
                continue;
            }
            let mut expected = BTreeMap::new();
            for (&role, binding) in roles {
                if let Some(key) = hero_artwork_key(name, role)
                    && let Some(member) = self.presentation.resolve(binding, None)
                {
                    self.image(&key, member, Some(&key))?;
                    expected.insert(role, key);
                }
            }
            if self.manifest.hero_art.get(&id) != Some(&expected) {
                return Err(invalid(
                    self.path,
                    format!("{name}: portrait roles differ from build {}", self.build),
                ));
            }
        }
        for (name, roles) in &bindings.definitions {
            if checked_definitions.contains(name) {
                continue;
            }
            checked_definitions.insert(name.clone());
            for (&role, binding) in roles {
                if let Some(member) = self.presentation.resolve(binding, None) {
                    let key = role.artwork_key(name);
                    self.image(&key, member, Some(&key))?;
                }
            }
        }
        Ok(())
    }

    fn general_images(&self) -> Result<(), XtaskError> {
        for icon in DesktopIcon::ALL {
            let member = self
                .presentation
                .member(INDEX, icon.member())
                .ok_or_else(|| invalid(self.path, format!("missing {}", icon.member())))?;
            let key = icon.key();
            self.image(key, member, Some(key))?;
            if self.manifest.assets[key].extension() != "svg" {
                return Err(invalid(
                    self.path,
                    format!("{key} requires a tintable vector"),
                ));
            }
        }
        Ok(())
    }

    fn shop_items(
        &self,
        abilities: &Value,
        names: &BTreeMap<String, String>,
    ) -> Result<usize, XtaskError> {
        let items = self
            .manifest
            .shop_items
            .get(&self.build)
            .ok_or_else(|| invalid(self.path, "missing shop items"))?;
        let mut authored_items = 0;
        for (name, data) in abilities
            .as_object()
            .ok_or_else(|| invalid(self.path, "invalid ability definitions"))?
        {
            let Some(uri) = data
                .get("m_strShopIconLarge")
                .and_then(Value::as_str)
                .filter(|uri| !uri.is_empty())
            else {
                continue;
            };
            let member = self.authored(
                name,
                "m_strShopIconLarge",
                uri,
                self.presentation
                    .definition_icon(name, DefinitionIcon::Shop),
            )?;
            let key = DefinitionIcon::Shop.artwork_key(name);
            if self.build == self.manifest.game_version {
                self.image(name, member, Some(&key))?;
            }
            let item = items
                .get(name)
                .ok_or_else(|| invalid(self.path, format!("missing item {name}")))?;
            self.image(name, member, Some(&item.icon))?;
            if item.name_english.as_ref() != names.get(name) {
                return Err(invalid(
                    self.path,
                    format!(
                        "wrong English shop item name for {name} in build {}",
                        self.build
                    ),
                ));
            }
            authored_items += 1;
        }
        if items.len() != authored_items {
            return Err(invalid(
                self.path,
                format!("unexpected shop item in build {}", self.build),
            ));
        }
        Ok(authored_items)
    }

    fn authored(
        &self,
        label: &str,
        field: &str,
        uri: &str,
        binding: Option<&PresentationBinding>,
    ) -> Result<&PresentationMember, XtaskError> {
        let member = binding
            .filter(|binding| binding.field == field && binding.authored_path == uri)
            .and_then(|binding| self.presentation.resolve(binding, None))
            .filter(|member| compiled_path(uri).as_deref() == Some(member.path.as_str()));
        member.ok_or_else(|| {
            invalid(
                self.path,
                format!(
                    "{label}: cannot resolve {field} {uri} in the archived presentation packages"
                ),
            )
        })
    }

    fn image(
        &self,
        label: &str,
        expected: &PresentationMember,
        key: Option<&str>,
    ) -> Result<(), XtaskError> {
        let actual = key.and_then(|key| self.manifest.assets.get(key));
        if actual.is_some_and(|file| {
            file.source_path == expected.path && file.source_sha256 == expected.payload_sha256
        }) {
            return Ok(());
        }
        let found = actual.map_or("missing artwork", |file| file.source_path.as_str());
        Err(invalid(
            self.path,
            format!(
                "{label}: expected {} ({}), found {found} at {}",
                expected.path,
                expected.payload_sha256,
                key.unwrap_or("<absent>")
            ),
        ))
    }
}

pub(in crate::game_data) fn verify(
    root: &Path,
    manifest: &ArtworkManifest,
    builds: impl Iterator<Item = GameVersion>,
) -> Result<Coverage, XtaskError> {
    let mut archive = AssetStore::new(root);
    let mut coverage = Coverage::default();
    let gameplay = GameplayStore::new(root).load(&VersionTable::from_directory(root)?)?;
    let builds = builds.collect::<BTreeSet<_>>();
    let check_general = builds.contains(&manifest.game_version);
    let mut checked_heroes = BTreeSet::new();
    let mut checked_definitions = BTreeSet::new();
    for build in builds.into_iter().rev() {
        let path = manifest_path(root, build);
        let released = gameplay
            .game_versions
            .get(&build)
            .and_then(|manifest| gameplay.sets.get(&manifest.set_sha256))
            .ok_or_else(|| invalid(&path, "no exported gameplay set"))?;
        let archive_manifest =
            AssetsManifest::open(root, build).map_err(|e| invalid(&path, e.to_string()))?;
        let english = super::localization_source(
            &mut archive,
            &archive_manifest,
            &path,
            ENGLISH_HERO_LOCALIZATION,
        )?;
        let item_names =
            super::localization_source(&mut archive, &archive_manifest, &path, ENGLISH_ITEM_NAMES)?;
        let catalog = Catalog::open(root, build).map_err(|e| invalid(&path, e.to_string()))?;
        let heroes = resource(&catalog, HEROES_RESOURCE_PATH, &path)?;
        let abilities = resource(&catalog, ABILITIES_RESOURCE_PATH, &path)?;
        let names =
            english_localization(&read_text(&english)?, |name| abilities.get(name).is_some())
                .map_err(|e| invalid(&path, e.to_string()))?;
        let presentation =
            PresentationCatalog::open(root, build).map_err(|e| invalid(&path, e.to_string()))?;
        let source = BuildArtwork {
            build,
            path: &path,
            manifest,
            presentation: &presentation,
        };
        source.heroes(released, &heroes, &abilities, &names, &mut coverage)?;
        source.objectives(&mut coverage)?;
        let names = english_localization(&read_text(&item_names)?, |name| {
            abilities.get(name).is_some()
        })
        .map_err(|error| invalid(&item_names, error.to_string()))?;
        coverage.shop_items += source.shop_items(&abilities, &names)?;
        if build == manifest.game_version {
            source.general_images()?;
        }
        if check_general && build <= manifest.game_version {
            source.latest_bindings(&heroes, &mut checked_heroes, &mut checked_definitions)?;
        }
        coverage.builds += 1;
    }
    Ok(coverage)
}

fn resource(catalog: &Catalog, name: &str, path: &Path) -> Result<Value, XtaskError> {
    catalog
        .resource(name)
        .map_err(|e| invalid(path, e.to_string()))?
        .ok_or_else(|| invalid(path, format!("missing source {name}")))
}
