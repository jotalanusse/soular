use std::io::Write;
use std::path::Path;

use soular_game_data::{CONTENT_DEPOT_ID, LOCALE_DEPOT_ID};
use soular_ids::{DepotId, DepotManifestId, GameVersion};

use super::fetch_assets_command::invalid;
use super::import_gameplay_command::parse_source_revision;
use crate::cli::ForkArguments;
use crate::depot_downloader::APP_ID;
use crate::depot_manifest::{DEPOT_ID, manifest_id};
use crate::error::XtaskError;
use crate::files::{server_version, write_line};
use crate::fork::Fork;
use crate::paths::STEAM_INFO;

pub(crate) fn plan_sync(
    arguments: &ForkArguments,
    after: GameVersion,
    output: &mut impl Write,
) -> Result<(), XtaskError> {
    let fork = Fork::new(&arguments.fork, &arguments.revision);
    let mut rows = Vec::new();
    for (version, commit) in fork.version_commits()? {
        if version <= after {
            continue;
        }
        let hash = commit.hash;
        let info = fork.file_bytes(&hash, STEAM_INFO)?;
        let revision = release_revision(&String::from_utf8_lossy(&info), version)
            .ok_or_else(|| invalid(Path::new(STEAM_INFO), format!("expected game version {version}, app {APP_ID} and one source revision at {hash}")))?;
        let manifest = |depot| -> Result<DepotManifestId, XtaskError> {
            let path = format!("manifests/manifest_{depot}.txt");
            let bytes = fork.file_bytes(&hash, &path)?;
            recorded_manifest(&String::from_utf8_lossy(&bytes), depot).ok_or_else(|| {
                invalid(
                    Path::new(&path),
                    format!("invalid depot {depot} or manifest ID at {hash}"),
                )
            })
        };
        let windows = manifest(DEPOT_ID)?;
        let content = manifest(CONTENT_DEPOT_ID)?;
        let locale = manifest(LOCALE_DEPOT_ID)?;
        let time = commit.first_committed_at;
        rows.push(format!(
            "{version}\t{revision}\t{windows}\t{content}\t{locale}\t{time}\t{hash}"
        ));
    }
    for row in rows {
        write_line(output, &row)?;
    }
    Ok(())
}

fn release_revision(text: &str, version: GameVersion) -> Option<u32> {
    let app = format!("appID={APP_ID}");
    if server_version(text)? != version || !text.lines().any(|line| line == app) {
        return None;
    }
    parse_source_revision(text)
}

fn recorded_manifest(text: &str, depot: DepotId) -> Option<DepotManifestId> {
    if text.lines().next()?.trim() != format!("Content Manifest for Depot {depot}") {
        return None;
    }
    manifest_id(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tracker_subject_cannot_substitute_for_the_game_version_or_revision() {
        let info = "appID=1422450\nServerVersion=6894\nSourceRevision=42\n";
        assert_eq!(release_revision(info, GameVersion(6894)), Some(42));
        assert_eq!(release_revision(info, GameVersion(6895)), None);
        let duplicate = format!("{info}SourceRevision=43\n");
        assert_eq!(release_revision(&duplicate, GameVersion(6894)), None);
    }

    #[test]
    fn a_manifest_must_name_the_requested_depot_and_a_nonzero_id() {
        let listing = "Content Manifest for Depot 1422456 \r\nManifest ID / date : 123 / date";
        assert_eq!(
            recorded_manifest(listing, CONTENT_DEPOT_ID).map(DepotManifestId::get),
            Some(123)
        );
        assert_eq!(recorded_manifest(listing, LOCALE_DEPOT_ID), None);
        assert_eq!(
            recorded_manifest(&listing.replace("123", "0"), CONTENT_DEPOT_ID),
            None
        );
    }
}
