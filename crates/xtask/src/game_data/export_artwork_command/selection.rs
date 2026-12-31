use std::collections::{BTreeMap, BTreeSet, btree_map::Entry};
use std::path::Path;

use soular_game_data::{
    DesktopIcon, HEROES_RESOURCE_PATH, HeroArt, PresentationCatalog, PresentationKind,
    PresentationMember, artwork_key_component, decode_vdata, hero_artwork_key,
};
use soular_ids::{GameVersion, HeroId};

use crate::error::XtaskError;
use crate::game_data::fetch_assets_command::{INDEX, invalid};

pub(super) struct SelectedArtwork {
    build: GameVersion,
    definitions: BTreeSet<String>,
    pub(super) assets: BTreeMap<String, PresentationMember>,
    pub(super) hero_art: BTreeMap<HeroId, BTreeMap<HeroArt, String>>,
}

impl SelectedArtwork {
    pub(super) fn new(build: GameVersion) -> Self {
        Self {
            build,
            definitions: BTreeSet::new(),
            assets: BTreeMap::new(),
            hero_art: BTreeMap::new(),
        }
    }

    pub(super) fn collect(
        &mut self,
        catalog: &PresentationCatalog,
        manifest: &Path,
    ) -> Result<(), XtaskError> {
        let version = catalog.manifest().game_version;
        if version > self.build {
            return Ok(());
        }
        let bindings = catalog.bindings();
        if bindings
            .heroes
            .keys()
            .any(|hero| !self.hero_art.contains_key(hero))
        {
            let names = hero_names(catalog, manifest)?;
            for (&hero, roles) in &bindings.heroes {
                let name = names
                    .get(&hero)
                    .ok_or_else(|| invalid(manifest, format!("no VData name for hero {hero}")))?;
                let images = roles.iter().filter_map(|(&role, binding)| {
                    catalog.resolve(binding, None).map(|member| (role, member))
                });
                self.collect_hero(hero, name, images, manifest)?;
            }
        }
        for (name, roles) in &bindings.definitions {
            if self.definitions.contains(name) {
                continue;
            }
            self.definitions.insert(name.clone());
            for (&role, binding) in roles {
                if let Some(member) = catalog.resolve(binding, None) {
                    insert(&mut self.assets, role.artwork_key(name), member, manifest)?;
                }
            }
        }
        if version == self.build {
            self.collect_interface(catalog, manifest)?;
        }
        Ok(())
    }

    pub(super) fn collect_hero<'catalog>(
        &mut self,
        hero: HeroId,
        name: &str,
        images: impl IntoIterator<Item = (HeroArt, &'catalog PresentationMember)>,
        manifest: &Path,
    ) -> Result<(), XtaskError> {
        let Entry::Vacant(entry) = self.hero_art.entry(hero) else {
            return Ok(());
        };
        let roles = entry.insert(BTreeMap::new());
        for (role, member) in images {
            if let Some(key) = hero_artwork_key(name, role) {
                roles.insert(role, key.clone());
                insert(&mut self.assets, key, member, manifest)?;
            }
        }
        Ok(())
    }

    fn collect_interface(
        &mut self,
        catalog: &PresentationCatalog,
        manifest: &Path,
    ) -> Result<(), XtaskError> {
        let bindings = catalog.bindings();
        for icon in DesktopIcon::ALL {
            let member = catalog
                .member(INDEX, icon.member())
                .ok_or_else(|| invalid(manifest, format!("missing {}", icon.member())))?;
            insert(&mut self.assets, icon.key().to_owned(), member, manifest)?;
        }
        for (name, binding) in &bindings.minimaps {
            if let Some(member) = catalog.resolve(binding, None) {
                let name = artwork_key_component(name);
                insert(
                    &mut self.assets,
                    format!("minimap/maps/{name}"),
                    member,
                    manifest,
                )?;
            }
        }
        for (selector, bindings) in &bindings.minimap_styles {
            let Some(role) = selector.strip_prefix(".map_button.") else {
                continue;
            };
            let key = format!("minimap/hud/{}", artwork_key_component(role));
            let members = bindings
                .iter()
                .filter_map(|binding| catalog.resolve(binding, None));
            insert_hud_artwork(&mut self.assets, &key, members, manifest)?;
        }
        Ok(())
    }
}

pub(super) fn insert_hud_artwork<'catalog>(
    assets: &mut BTreeMap<String, PresentationMember>,
    key: &str,
    mut members: impl Iterator<Item = &'catalog PresentationMember>,
    manifest: &Path,
) -> Result<(), XtaskError> {
    let Some(primary) = members.next() else {
        return Ok(());
    };
    insert(assets, key.to_owned(), primary, manifest)?;
    let mut seen = BTreeSet::from([primary.path.as_str()]);
    for member in members.filter(|member| seen.insert(member.path.as_str())) {
        let stem = Path::new(&member.path)
            .file_stem()
            .and_then(|stem| stem.to_str())
            .ok_or_else(|| invalid(manifest, format!("invalid HUD member {}", member.path)))?;
        insert(
            assets,
            format!("{key}/{}", artwork_key_component(stem)),
            member,
            manifest,
        )?;
    }
    Ok(())
}

fn hero_names(
    catalog: &PresentationCatalog,
    manifest: &Path,
) -> Result<BTreeMap<HeroId, String>, XtaskError> {
    let member = catalog
        .member(INDEX, HEROES_RESOURCE_PATH)
        .ok_or_else(|| invalid(manifest, "missing hero definitions in presentation package"))?;
    let bytes = catalog
        .read(member)
        .map_err(|error| invalid(manifest, error.to_string()))?;
    let heroes = decode_vdata(&bytes).map_err(|error| invalid(manifest, error.to_string()))?;
    let heroes = heroes
        .as_object()
        .ok_or_else(|| invalid(manifest, "hero definitions are not an object"))?;
    let mut names = BTreeMap::new();
    for (name, hero) in heroes {
        if let Some(id) = hero
            .get("m_HeroID")
            .and_then(soular_game_data::Value::as_u32)
            && names.insert(HeroId(id), name.clone()).is_some()
        {
            return Err(invalid(manifest, format!("duplicate hero ID {id}")));
        }
    }
    Ok(names)
}

fn insert(
    assets: &mut BTreeMap<String, PresentationMember>,
    key: String,
    member: &PresentationMember,
    manifest: &Path,
) -> Result<(), XtaskError> {
    if !matches!(
        member.kind,
        PresentationKind::Texture | PresentationKind::Vector | PresentationKind::Image
    ) {
        return Err(invalid(
            manifest,
            format!("{key} points to a non-image resource {}", member.path),
        ));
    }
    match assets.entry(key) {
        Entry::Vacant(entry) => {
            entry.insert(member.clone());
            Ok(())
        }
        Entry::Occupied(entry) => Err(invalid(
            manifest,
            format!(
                "{} is claimed by {} and {}",
                entry.key(),
                entry.get().path,
                member.path
            ),
        )),
    }
}
