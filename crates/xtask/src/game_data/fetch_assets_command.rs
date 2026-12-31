mod archive;
mod vpk;

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
#[cfg(test)]
use soular_ids::Sha256;
use soular_ids::{DepotManifestId, GameVersion};
use soular_store::Stores;

use crate::cli::FetchAssetsArguments;
use crate::depot_fetcher::{DepotFetcher, Listing};
use crate::depot_manifest::Sha1;
use crate::error::{GameDataError, LibraryError, XtaskError};
use crate::files::{read_bytes, read_text, server_version, write_line};
use crate::paths::STEAM_INFO;
use crate::schema_builder::refuse_if_steam_runs;

pub(super) use self::archive::AssetStore;

pub(super) use soular_game_data::CONTENT_DEPOT_ID as DEPOT_ID;
pub(super) const INDEX: &str = "game/citadel/pak01_dir.vpk";
pub(super) const ENGLISH_HERO_NAMES: &str =
    "game/citadel/resource/localization/citadel_gc_hero_names/citadel_gc_hero_names_english.txt";
pub(super) const ENGLISH_HERO_LOCALIZATION: &str =
    "game/citadel/resource/localization/citadel_heroes/citadel_heroes_english.txt";
pub(super) const ENGLISH_ITEM_NAMES: &str =
    "game/citadel/resource/localization/citadel_gc_mod_names/citadel_gc_mod_names_english.txt";
pub(super) const SEASONAL_ITEM_NAMES: &str = "game/citadel/resource/localization/citadel_christmas_items/citadel_christmas_items_english.txt";
const FIRST_FILES: &[&str] = &[
    INDEX,
    STEAM_INFO,
    "game/citadel/gameinfo.gi",
    ENGLISH_HERO_NAMES,
    ENGLISH_HERO_LOCALIZATION,
    ENGLISH_ITEM_NAMES,
];

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub(super) struct AssetFile {
    pub(super) size_bytes: u64,
    pub(super) sha1: String,
}

struct RequestedVersion<'listing> {
    game_version: GameVersion,
    manifest_id: DepotManifestId,
    listing: BTreeMap<&'listing str, AssetFile>,
    files: BTreeMap<String, AssetFile>,
}

impl<'listing> RequestedVersion<'listing> {
    fn new(
        game_version: GameVersion,
        manifest_id: DepotManifestId,
        listing: &'listing Listing,
        work_root: &Path,
    ) -> Result<Self, XtaskError> {
        let listing_path = work_root
            .join("listings")
            .join(format!("{manifest_id}.json"));
        let mut files_by_path = BTreeMap::new();
        for file in listing
            .files
            .iter()
            .filter(|file| is_candidate_path(&file.path))
        {
            if Sha1::parse(&file.sha1).is_none() {
                return Err(invalid(
                    &listing_path,
                    format!("invalid Steam SHA-1 for {}", file.path),
                ));
            }
            let previous = files_by_path.insert(
                file.path.as_str(),
                AssetFile {
                    size_bytes: file.size,
                    sha1: file.sha1.clone(),
                },
            );
            if previous.is_some() {
                return Err(invalid(
                    &listing_path,
                    format!("duplicate path {}", file.path),
                ));
            }
        }
        let mut request = Self {
            game_version,
            manifest_id,
            listing: files_by_path,
            files: BTreeMap::new(),
        };
        for &path in FIRST_FILES {
            request.files.insert(
                path.to_owned(),
                request.require_file(path, 0, &listing_path)?,
            );
        }
        if let Some(source) = request.listing.get(SEASONAL_ITEM_NAMES) {
            request
                .files
                .insert(SEASONAL_ITEM_NAMES.to_owned(), source.clone());
        }
        Ok(request)
    }

    fn require_file(
        &self,
        path: &str,
        minimum_size: u64,
        source: &Path,
    ) -> Result<AssetFile, XtaskError> {
        self.listing
            .get(path)
            .filter(|file| file.size_bytes >= minimum_size)
            .cloned()
            .ok_or_else(|| {
                invalid(
                    source,
                    format!(
                        "manifest {} needs {path}, at least {minimum_size} bytes",
                        self.manifest_id
                    ),
                )
            })
    }
}

pub(crate) fn fetch_assets(
    workspace: &Path,
    arguments: &FetchAssetsArguments,
    output: &mut impl Write,
) -> Result<(), XtaskError> {
    let versions = read_versions(&arguments.content_manifests)?;
    let stores = Stores::in_workspace(workspace);
    let archive_root = stores.root();
    let mut archive = AssetStore::new(archive_root);
    if arguments.is_check_only {
        return check_versions(&mut archive, &versions, output);
    }
    refuse_if_steam_runs()?;
    let _lock = archive.lock()?;
    let work_root = workspace.join("target/game-assets");
    let fetcher = DepotFetcher {
        program: arguments
            .depot_fetcher
            .as_deref()
            .ok_or(LibraryError::DepotFetcherRequired)?,
        steam_username: arguments.steam_login.steam_username()?,
        work_root: &work_root,
    };
    let installation = crate::paths::game_root();
    fetch_versions(&mut archive, &fetcher, &installation, &versions, output)
}

pub(super) fn shard_path(index: u16) -> String {
    format!("game/citadel/pak01_{index:03}.vpk")
}

pub(super) fn invalid(path: &Path, problem: impl Into<String>) -> XtaskError {
    GameDataError::InvalidGameFile {
        path: PathBuf::from(path),
        problem: problem.into(),
    }
    .into()
}

fn read_versions(path: &Path) -> Result<BTreeMap<GameVersion, DepotManifestId>, XtaskError> {
    let mut versions = BTreeMap::new();
    for (line_index, line) in read_text(path)?.lines().enumerate() {
        let mut fields = line.split_whitespace();
        let Some(build) = fields.next() else {
            continue;
        };
        let game_version = build
            .parse::<u32>()
            .ok()
            .filter(|&build| build != 0)
            .map(GameVersion);
        let manifest = fields.next().and_then(|id| id.parse().ok());
        let (Some(game_version), Some(manifest), None) = (game_version, manifest, fields.next())
        else {
            return Err(invalid(
                path,
                format!(
                    "line {} needs a game version and content manifest ID",
                    line_index + 1
                ),
            ));
        };
        if versions.insert(game_version, manifest).is_some() {
            return Err(invalid(
                path,
                format!("duplicate game version {game_version}"),
            ));
        }
    }
    if versions.is_empty() {
        return Err(invalid(path, "no game versions listed"));
    }
    Ok(versions)
}

fn fetch_versions(
    archive: &mut AssetStore<'_>,
    fetcher: &DepotFetcher<'_>,
    installation: &Path,
    versions: &BTreeMap<GameVersion, DepotManifestId>,
    output: &mut impl Write,
) -> Result<(), XtaskError> {
    let mut remaining = Vec::new();
    for (&game_version, &manifest_id) in versions {
        if archive.version_path(game_version).is_file() {
            archive.verify_version(game_version, manifest_id, output)?;
        } else {
            remaining.push((game_version, manifest_id));
        }
    }
    if remaining.is_empty() {
        return Ok(());
    }
    let ids: BTreeSet<_> = remaining.iter().map(|&(_, id)| id).collect();
    let listings = fetcher.listed_files(&ids.into_iter().collect::<Vec<_>>(), Some(DEPOT_ID))?;
    let mut requests = Vec::new();
    let mut unavailable = None;
    for (game_version, manifest_id) in remaining {
        let Some(listing) = listings.get(&manifest_id).and_then(Option::as_ref) else {
            let message = format!(
                "game version {game_version}: Steam returned no listing for manifest {manifest_id}"
            );
            write_line(output, &message)?;
            let path = fetcher
                .work_root
                .join("listings")
                .join(format!("{manifest_id}.error"));
            unavailable.get_or_insert_with(|| invalid(&path, message));
            continue;
        };
        requests.push(RequestedVersion::new(
            game_version,
            manifest_id,
            listing,
            fetcher.work_root,
        )?);
    }

    acquire_files(archive, fetcher, installation, &requests, output)?;
    for request in &mut requests {
        let build_path = archive.acquired(STEAM_INFO, &request.files[STEAM_INFO])?.0;
        check_build(&build_path, request.game_version)?;
        let index = archive.acquired(INDEX, &request.files[INDEX])?.0;
        for (path, minimum_size) in shard_paths(&index)? {
            let file = request.require_file(&path, minimum_size, &index)?;
            request.files.insert(path, file);
        }
    }
    acquire_files(archive, fetcher, installation, &requests, output)?;
    for request in requests {
        archive.publish(request.game_version, request.manifest_id, request.files)?;
        archive.verify_version(request.game_version, request.manifest_id, output)?;
    }
    unavailable.map_or(Ok(()), Err)
}

fn acquire_files(
    archive: &mut AssetStore<'_>,
    fetcher: &DepotFetcher<'_>,
    installation: &Path,
    requests: &[RequestedVersion<'_>],
    output: &mut impl Write,
) -> Result<(), XtaskError> {
    let mut missing = BTreeMap::new();
    for request in requests {
        for (path, file) in &request.files {
            if archive.has(path, file)? || archive.import(&installation.join(path), path, file)? {
                missing.remove(&file.sha1);
            } else {
                missing
                    .entry(file.sha1.clone())
                    .or_insert((request.manifest_id, path, file));
            }
        }
    }
    if missing.is_empty() {
        return Ok(());
    }
    let bytes: u64 = missing.values().map(|(_, _, file)| file.size_bytes).sum();
    write_line(
        output,
        &format!(
            "Steam content depot {DEPOT_ID}: fetching {} unique files ({bytes} bytes)",
            missing.len()
        ),
    )?;
    let job = missing
        .iter()
        .map(|(sha1, (id, path, _))| format!("{id} {path} {sha1}"))
        .collect::<Vec<_>>()
        .join("\n");
    let staging = fetcher.download_job(Some(DEPOT_ID), &job)?;
    let mut failed = None;
    for (sha1, (id, path, file)) in missing {
        let downloaded = staging.join(&sha1);
        if archive.import(&downloaded, path, file)? {
            crate::files::remove_file(&downloaded)?;
        } else {
            if downloaded.is_file() {
                crate::files::remove_file(&downloaded)?;
            }
            failed.get_or_insert_with(|| {
                invalid(
                    &downloaded,
                    format!(
                        "expected {} bytes and Steam SHA-1 {sha1} for {path} from manifest {id}",
                        file.size_bytes
                    ),
                )
            });
        }
    }
    failed.map_or(Ok(()), Err)
}

fn is_candidate_path(path: &str) -> bool {
    FIRST_FILES.contains(&path)
        || path == SEASONAL_ITEM_NAMES
        || path
            .strip_prefix("game/citadel/pak01_")
            .and_then(|number| number.strip_suffix(".vpk"))
            .is_some_and(|number| {
                number
                    .parse::<u16>()
                    .is_ok_and(|index| shard_path(index) == path)
            })
}

fn shard_paths(index: &Path) -> Result<BTreeMap<String, u64>, XtaskError> {
    let bytes = read_bytes(index)?;
    Ok(vpk::required_shards(&bytes)
        .map_err(|problem| invalid(index, problem.to_string()))?
        .into_iter()
        .map(|(archive, end)| (shard_path(archive), end))
        .collect())
}

fn check_build(path: &Path, expected: GameVersion) -> Result<(), XtaskError> {
    let actual = server_version(&read_text(path)?).ok_or_else(|| {
        GameDataError::InvalidInstalledVersion {
            path: path.to_path_buf(),
        }
    })?;
    if actual != expected {
        return Err(invalid(
            path,
            format!("Steam ServerVersion is {actual}, expected {expected}"),
        ));
    }
    Ok(())
}

fn check_versions(
    archive: &mut AssetStore<'_>,
    versions: &BTreeMap<GameVersion, DepotManifestId>,
    output: &mut impl Write,
) -> Result<(), XtaskError> {
    archive
        .refuse_partial_files()
        .and_then(|()| {
            versions
                .iter()
                .try_for_each(|(&game_version, &manifest_id)| {
                    archive.verify_version(game_version, manifest_id, output)
                })
        })
        .map_err(XtaskError::into_check_failure)
}

#[cfg(test)]
#[cfg(unix)]
mod tests {

    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    use soular_test_support::{TemporaryDirectory, TestResult};

    use super::*;

    const FETCHER: &str = r#"#!/bin/sh
set -eu
test "$8" = --depot
test "$9" = 1422456
script_dir=$(dirname "$0")
case "$1" in
    list)
        cp "$script_dir/101.json" "$script_dir/102.json" "$7"
        ;;
    download)
        cp "$5" "$script_dir/request"
        for hash in $(awk '{print $3}' "$5"); do
            cp "$script_dir/$hash" "$7/$hash"
        done
        ;;
esac
"#;

    fn listing_entry(path: &str, contents: &[u8]) -> serde_json::Value {
        serde_json::json!({
            "path": path,
            "size": contents.len(),
            "sha1": Sha1::from_content(contents).to_string(),
        })
    }

    fn installed_entry(root: &Path, path: &str, contents: &[u8]) -> TestResult<serde_json::Value> {
        let target = root.join(path);
        fs::create_dir_all(target.parent().ok_or("missing installed directory")?)?;
        fs::write(target, contents)?;
        Ok(listing_entry(path, contents))
    }

    #[test]
    fn a_content_manifest_id_with_a_leading_zero_is_refused() -> TestResult {
        let directory = TemporaryDirectory::new("fetch-assets-leading-zero")?;
        let path = directory.path().join("versions.txt");
        for (line, is_valid) in [("6711 123", true), ("6711 0123", false)] {
            fs::write(&path, line)?;
            assert_eq!(read_versions(&path).is_ok(), is_valid, "{line}");
        }
        Ok(())
    }

    const SHARD: &[u8] = b"archive contents";

    fn write_asset_listings(root: &Path, installation: &Path) -> TestResult<(String, String)> {
        let index = vpk::tests::example_vpk()?;
        let shard_hash = Sha1::from_content(SHARD).to_string();
        let mut listing_files = Vec::new();
        for &path in FIRST_FILES.iter().filter(|&&name| name != STEAM_INFO) {
            let contents = if path == INDEX {
                &index[..]
            } else {
                path.as_bytes()
            };
            listing_files.push(installed_entry(installation, path, contents)?);
        }
        fs::write(root.join(&shard_hash), SHARD)?;
        let shard_path = shard_path(212);
        listing_files.push(listing_entry(&shard_path, SHARD));
        for (version, manifest) in [(GameVersion(10), "101"), (GameVersion(11), "102")] {
            let info = format!("ServerVersion={version}\n");
            let hash = Sha1::from_content(info.as_bytes());
            fs::write(root.join(hash.to_string()), &info)?;
            let mut files = listing_files.clone();
            files.push(listing_entry(STEAM_INFO, info.as_bytes()));
            if version == GameVersion(11) {
                files.push(installed_entry(
                    installation,
                    SEASONAL_ITEM_NAMES,
                    b"seasonal names",
                )?);
            }
            fs::write(
                root.join(format!("{manifest}.json")),
                serde_json::to_vec(&serde_json::json!({
                    "manifest_id": manifest,
                    "files": files,
                }))?,
            )?;
        }
        Ok((shard_path, shard_hash))
    }

    #[test]
    fn archive_deduplicates_multiple_builds_and_detects_wrong_versions_and_links() -> TestResult {
        let scratch = TemporaryDirectory::new("gameplay-assets")?;
        let root = &scratch.path();
        let installation = root.join("installed");
        let work_root = root.join("work");
        let archive_root = root.join("archive");
        fs::create_dir_all(&installation)?;
        fs::create_dir_all(&work_root)?;
        let executable = root.join("fetcher");
        fs::write(&executable, FETCHER)?;
        fs::set_permissions(&executable, fs::Permissions::from_mode(0o700))?;
        let fetcher = DepotFetcher {
            program: &executable,
            steam_username: "fixture",
            work_root: &work_root,
        };

        let (shard_path, shard_hash) = write_asset_listings(root, &installation)?;
        let mut archive = AssetStore::new(&archive_root);
        let wrong_versions = BTreeMap::from([(GameVersion(11), "101".parse()?)]);
        assert!(
            fetch_versions(
                &mut archive,
                &fetcher,
                &installation,
                &wrong_versions,
                &mut Vec::new()
            )
            .is_err_and(|error| error
                .to_string()
                .contains("Steam ServerVersion is 10, expected 11"))
        );
        assert!(!archive.version_path(GameVersion(11)).exists());

        let versions = BTreeMap::from([
            (GameVersion(10), "101".parse()?),
            (GameVersion(11), "102".parse()?),
        ]);
        let mut with_unavailable = versions.clone();
        with_unavailable.insert(GameVersion(12), "103".parse()?);
        assert!(
            fetch_versions(
                &mut archive,
                &fetcher,
                &installation,
                &with_unavailable,
                &mut Vec::new(),
            )
            .is_err_and(|error| error.to_string().contains("no listing for manifest 103"))
        );
        assert!(!archive.version_path(GameVersion(12)).exists());
        let job = read_text(&root.join("request"))?;
        assert_eq!(job, format!("101 {shard_path} {shard_hash}"));
        let store = Stores::new(&archive_root).asset_packages();
        assert_eq!(soular_store::files(&store)?.len(), FIRST_FILES.len() + 3);
        let check = || {
            check_versions(
                &mut AssetStore::new(&archive_root),
                &versions,
                &mut Vec::new(),
            )
        };
        check()?;
        let blob =
            soular_game_data::source_path(&archive_root, &shard_path, Sha256::from_content(SHARD))?;
        soular_store::remove_object(&blob)?;
        fs::write(blob, vec![0; SHARD.len()])?;
        assert!(check().is_err_and(|error| error.to_string().contains("SHA-256")));
        Ok(())
    }
}
