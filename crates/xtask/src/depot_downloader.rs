use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use soular_ids::{AppId, DepotManifestId};

use crate::depot_manifest::{
    DEPOT_ID, DepotManifest, ManifestFile, depot_path, manifest_file_stem, parse_manifest,
};
use crate::error::{FileError, ProgramError, XtaskError};
use crate::files::{create_directory, directory_entries, read_text, remove_directory};

pub(crate) const APP_ID: AppId = AppId(1_422_450);
const DEPOT_DOWNLOADER_VARIABLE: &str = "SOULAR_DEPOT_DOWNLOADER";
const DEFAULT_DEPOT_DOWNLOADER: &str = ".local/share/soular/tools/DepotDownloader/DepotDownloader";
const FILE_LIST_EXTENSION: &str = "file-list.txt";
const LISTING_SUFFIX: &str = "listing";

pub(crate) fn listing(
    staging_root: &Path,
    steam_username: &str,
    manifest_id: DepotManifestId,
) -> Result<Option<DepotManifest>, XtaskError> {
    let downloader = depot_downloader()?;
    let directory = staging_root.join(format!("{manifest_id}-{LISTING_SUFFIX}"));
    remove_directory(&directory)?;
    create_directory(&directory)?;
    let status = Command::new(&downloader)
        .args(depot_arguments(manifest_id))
        .arg("-username")
        .arg(steam_username)
        .arg("-remember-password")
        .arg("-manifest-only")
        .arg("-dir")
        .arg(&directory)
        .stdin(Stdio::inherit())
        .status()
        .map_err(|source| ProgramError::ProgramUnavailable {
            program: downloader.display().to_string(),
            source,
        })?;
    let text = status
        .success()
        .then(|| listing_text(&directory))
        .transpose()?
        .flatten();
    remove_directory(&directory)?;
    let Some(text) = text else {
        return Ok(None);
    };
    Ok(parse_manifest(&text).filter(|manifest| manifest.manifest_id == manifest_id))
}

pub(crate) fn download(
    staging_root: &Path,
    steam_username: &str,
    manifest_id: DepotManifestId,
    files: &[&ManifestFile],
    directory: &Path,
) -> Result<(), XtaskError> {
    let downloader = depot_downloader()?;
    create_directory(staging_root)?;
    let file_list = staging_root.join(format!("{manifest_id}.{FILE_LIST_EXTENSION}"));
    let mut list = files
        .iter()
        .map(|file| depot_path(file.library, '/'))
        .collect::<Vec<_>>()
        .join("\n");
    list.push('\n');
    std::fs::write(&file_list, list).map_err(|source| FileError::FileUnwritable {
        path: file_list.clone(),
        source,
    })?;
    let status = Command::new(&downloader)
        .args(depot_arguments(manifest_id))
        .arg("-username")
        .arg(steam_username)
        .arg("-remember-password")
        .arg("-filelist")
        .arg(&file_list)
        .arg("-dir")
        .arg(directory)
        .stdin(Stdio::inherit())
        .status()
        .map_err(|source| ProgramError::ProgramUnavailable {
            program: downloader.display().to_string(),
            source,
        })?;
    let _ = std::fs::remove_file(&file_list);
    if status.success() {
        Ok(())
    } else {
        Err(ProgramError::ProgramFailed {
            program: downloader.display().to_string(),
            status,
        }
        .into())
    }
}

fn depot_arguments(manifest_id: DepotManifestId) -> [String; 6] {
    [
        "-app",
        &APP_ID.to_string(),
        "-depot",
        &DEPOT_ID.to_string(),
        "-manifest",
        &manifest_id.to_string(),
    ]
    .map(str::to_owned)
}

fn listing_text(directory: &Path) -> Result<Option<String>, FileError> {
    let prefix = manifest_file_stem();
    for path in directory_entries(directory)? {
        let is_listing = path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with(&prefix));
        if is_listing {
            return Ok(Some(read_text(&path)?));
        }
    }
    Ok(None)
}

fn depot_downloader() -> Result<PathBuf, ProgramError> {
    let path = std::env::var_os(DEPOT_DOWNLOADER_VARIABLE).map_or_else(
        || {
            std::env::var_os("HOME")
                .map_or_default(PathBuf::from)
                .join(DEFAULT_DEPOT_DOWNLOADER)
        },
        PathBuf::from,
    );
    if path.is_file() {
        Ok(path)
    } else {
        Err(ProgramError::MissingTool {
            tool: "DepotDownloader",
            path,
            variable: DEPOT_DOWNLOADER_VARIABLE,
        })
    }
}
