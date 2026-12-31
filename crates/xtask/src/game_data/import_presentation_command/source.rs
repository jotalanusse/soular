use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs::File;
use std::path::{Component, Path, PathBuf};

use soular_game_data::PackageDirectory;
use soular_game_data::{PresentationManifest, PresentationSource};
use soular_ids::{DepotManifestId, GameVersion, Sha256};

use crate::depot_fetcher::read_listing;
use crate::depot_manifest::Sha1;
use crate::error::{FileError, XtaskError};
use crate::game_data::fetch_assets_command::{AssetFile, AssetStore, INDEX, invalid};
use crate::paths::STEAM_INFO;

use super::packages::presentation_kind;

const CORE_INDEX: &str = "game/core/pak01_dir.vpk";
const GAME_MOUNTS: &str = "game/citadel/gameinfo.gi";

pub(super) struct SourceFiles<'archive, 'root> {
    archive: &'archive mut AssetStore<'root>,
    input: &'root Path,
    game_root: &'root Path,
    indexes: BTreeMap<Sha256, BTreeMap<u16, u64>>,
}

impl<'archive, 'root> SourceFiles<'archive, 'root> {
    pub(super) fn new(
        archive: &'archive mut AssetStore<'root>,
        input: &'root Path,
        game_root: &'root Path,
    ) -> Self {
        Self {
            archive,
            input,
            game_root,
            indexes: BTreeMap::new(),
        }
    }

    pub(super) fn load(
        &mut self,
        version: GameVersion,
        missing: &mut MissingFiles,
    ) -> Result<BuildSources, XtaskError> {
        let exact = self.archive.read_version(version, None)?;
        let id = exact.content_manifest_id;
        if let Some(presentation) = exact.presentation {
            return self.load_archived(
                id,
                presentation.packages.into_keys().collect(),
                presentation.sources,
            );
        }
        let (listing_path, listed) = self.listed_files(id)?;
        for (name, file) in exact.files {
            let expected = listed.get(&name).ok_or_else(|| {
                invalid(
                    &listing_path,
                    format!("missing archived identity for {name}"),
                )
            })?;
            if !self.archive.has(&name, expected)?
                || self.archive.acquired(&name, expected)?.1 != file
            {
                return Err(invalid(
                    &listing_path,
                    format!("archived identity conflicts for {name}"),
                ));
            }
        }
        let indexes = [INDEX, CORE_INDEX]
            .into_iter()
            .chain(listed.keys().filter_map(|path| {
                (path.starts_with("game/citadel/maps/")
                    && Path::new(path)
                        .extension()
                        .is_some_and(|extension| extension.eq_ignore_ascii_case("vpk")))
                .then_some(path.as_str())
            }))
            .map(str::to_owned)
            .collect::<Vec<_>>();
        self.load_packages(id, indexes, &listed, &[STEAM_INFO, GAME_MOUNTS], missing)
    }

    fn load_packages(
        &mut self,
        id: DepotManifestId,
        indexes: Vec<String>,
        listed: &BTreeMap<String, AssetFile>,
        other_paths: &[&str],
        missing: &mut MissingFiles,
    ) -> Result<BuildSources, XtaskError> {
        let mut build = BuildSources {
            manifest_id: id,
            indexes: Vec::new(),
            files: BTreeMap::new(),
            is_complete: true,
        };
        for path in other_paths
            .iter()
            .copied()
            .chain(indexes.iter().map(String::as_str))
        {
            self.require(&mut build, listed, path, 0, missing)?;
        }
        for index in indexes.iter().filter(|index| index.ends_with("_dir.vpk")) {
            let Some(file) = build.files.get(index) else {
                continue;
            };
            let sha256 = file.source.sha256;
            let shards = match self.indexes.entry(sha256) {
                std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::btree_map::Entry::Vacant(entry) => {
                    entry.insert(required_shards(file)?)
                }
            };
            let shards = shards.clone();
            for (number, minimum_size_bytes) in shards {
                let path = shard_path(index, number);
                self.require(&mut build, listed, &path, minimum_size_bytes, missing)?;
            }
        }
        build.indexes = indexes;
        Ok(build)
    }

    pub(super) fn load_locales(
        &mut self,
        version: GameVersion,
        id: DepotManifestId,
        missing: &mut MissingFiles,
    ) -> Result<BuildSources, XtaskError> {
        if let Some(locale) = self
            .archive
            .read_version(version, None)?
            .presentation_locales
        {
            if locale.locale_manifest_id != id {
                return Err(invalid(
                    self.input,
                    format!("{version}: conflicting locale manifest ID"),
                ));
            }
            return self.load_archived(id, locale.packages.into_keys().collect(), locale.sources);
        }
        let (_, listed) = self.listed_files(id)?;
        let indexes = listed
            .keys()
            .filter(|path| locale_for_index(path).is_some())
            .cloned()
            .collect();
        self.load_packages(id, indexes, &listed, &[], missing)
    }

    fn load_archived(
        &mut self,
        manifest_id: DepotManifestId,
        indexes: Vec<String>,
        sources: BTreeMap<String, PresentationSource>,
    ) -> Result<BuildSources, XtaskError> {
        let mut files = BTreeMap::new();
        for (name, source) in sources {
            let path = self.archive.verify_source(&name, &source)?;
            files.insert(name, SourceFile { path, source });
        }
        Ok(BuildSources {
            manifest_id,
            indexes,
            files,
            is_complete: true,
        })
    }

    pub(super) fn recorded_locale_id(
        &self,
        version: GameVersion,
    ) -> Result<Option<DepotManifestId>, XtaskError> {
        Ok(self
            .archive
            .read_version(version, None)?
            .presentation_locales
            .map(|locale| locale.locale_manifest_id))
    }

    pub(super) fn save(
        &self,
        base: PresentationManifest,
        locale: Option<super::PresentationLocaleManifest>,
    ) -> Result<(), XtaskError> {
        let mut manifest = self
            .archive
            .read_version(base.game_version, Some(base.content_manifest_id))?;
        if manifest
            .presentation
            .as_ref()
            .is_some_and(|existing| *existing != base)
            || locale.as_ref().is_some_and(|new| {
                manifest
                    .presentation_locales
                    .as_ref()
                    .is_some_and(|existing| existing != new)
            })
        {
            return Err(invalid(
                &self.archive.version_path(base.game_version),
                "extracted presentation differs from its published manifest",
            ));
        }
        manifest.presentation = Some(base);
        if locale.is_some() {
            manifest.presentation_locales = locale;
        }
        self.archive.save(&manifest)
    }

    fn listed_files(
        &self,
        id: DepotManifestId,
    ) -> Result<(PathBuf, BTreeMap<String, AssetFile>), XtaskError> {
        let listing_path = self.input.join("listings").join(format!("{id}.json"));
        let listing = read_listing(&listing_path, id)?;
        let mut listed = BTreeMap::new();
        for entry in listing.files {
            let file = AssetFile {
                size_bytes: entry.size,
                sha1: entry.sha1,
            };
            if Sha1::parse(&file.sha1).is_none()
                || entry
                    .path
                    .split('/')
                    .any(|part| part.is_empty() || part == "." || part == "..")
                || entry.path.contains(['\\', ':', '\n', '\r'])
                || !Path::new(&entry.path)
                    .components()
                    .all(|part| matches!(part, Component::Normal(_)))
                || listed.insert(entry.path, file).is_some()
            {
                return Err(invalid(
                    &listing_path,
                    "invalid or duplicate depot file record",
                ));
            }
        }
        Ok((listing_path, listed))
    }

    fn require(
        &mut self,
        build: &mut BuildSources,
        listed: &BTreeMap<String, AssetFile>,
        name: &str,
        minimum_size_bytes: u64,
        missing: &mut MissingFiles,
    ) -> Result<(), XtaskError> {
        let expected = listed
            .get(name)
            .filter(|file| file.size_bytes >= minimum_size_bytes)
            .ok_or_else(|| {
                invalid(
                    self.input,
                    format!(
                        "manifest {} has no {name} of at least {minimum_size_bytes} bytes",
                        build.manifest_id
                    ),
                )
            })?;
        if self.archive.has(name, expected)?
            || self.archive.import(
                &self.input.join("files").join(&expected.sha1),
                name,
                expected,
            )?
            || self
                .archive
                .import(&self.game_root.join(name), name, expected)?
        {
            let (path, source) = self.archive.acquired(name, expected)?;
            build
                .files
                .insert(name.to_owned(), SourceFile { path, source });
        } else {
            if name.contains(char::is_whitespace) {
                return Err(invalid(
                    self.input,
                    format!("depot-fetcher job path contains whitespace: {name}"),
                ));
            }
            build.is_complete = false;
            missing
                .0
                .entry(expected.sha1.clone())
                .or_insert_with(|| (build.manifest_id, name.to_owned(), expected.size_bytes));
        }
        Ok(())
    }
}

pub(super) struct BuildSources {
    pub(super) manifest_id: DepotManifestId,
    pub(super) indexes: Vec<String>,
    pub(super) files: BTreeMap<String, SourceFile>,
    pub(super) is_complete: bool,
}

pub(super) struct SourceFile {
    pub(super) path: PathBuf,
    pub(super) source: PresentationSource,
}

impl SourceFile {
    pub(super) fn open(&self) -> Result<File, XtaskError> {
        File::open(&self.path).map_err(|source| {
            FileError::FileUnreadable {
                path: self.path.clone(),
                source,
            }
            .into()
        })
    }
}

#[derive(Default)]
pub(super) struct MissingFiles(BTreeMap<String, (DepotManifestId, String, u64)>);

impl MissingFiles {
    pub(super) fn len(&self) -> usize {
        self.0.len()
    }
    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub(super) fn size_bytes(&self) -> u64 {
        self.0.values().map(|(_, _, size_bytes)| size_bytes).sum()
    }
    pub(super) fn job(&self) -> String {
        let mut job = String::new();
        for (sha1, (manifest, name, _)) in &self.0 {
            let _ = writeln!(job, "{manifest} {name} {sha1}");
        }
        job
    }
}

pub(super) fn locale_for_index(path: &str) -> Option<&str> {
    let locale = path
        .strip_prefix("game/citadel_")?
        .strip_suffix("/pak01_dir.vpk")?;
    (!locale.is_empty() && locale.bytes().all(|byte| byte.is_ascii_lowercase()) && locale != "lv")
        .then_some(locale)
}

pub(super) fn shard_path(index: &str, number: u16) -> String {
    format!("{}_{number:03}.vpk", index.trim_end_matches("_dir.vpk"))
}

fn required_shards(file: &SourceFile) -> Result<BTreeMap<u16, u64>, XtaskError> {
    let index = PackageDirectory::read_index(file.open()?)
        .map_err(|problem| invalid(&file.path, problem.to_string()))?;
    let package = PackageDirectory::read_tree(&index, file.source.size_bytes)
        .map_err(|problem| invalid(&file.path, problem.to_string()))?;
    let mut shards = BTreeMap::<u16, u64>::new();
    for (name, member) in package.members() {
        if presentation_kind(name).is_some()
            && let Some(archive) = member.archive_index
        {
            let end = shards.entry(archive).or_default();
            *end = (*end).max(member.end_bytes());
        }
    }
    Ok(shards)
}
