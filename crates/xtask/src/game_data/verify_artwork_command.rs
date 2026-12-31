use std::io::Write;
use std::path::Path;

use soular_game_data::ArtworkRelease;
use soular_store::Stores;

use super::export_artwork_command::{qualification, release};
use super::fetch_assets_command::invalid;
use crate::error::XtaskError;
use crate::files::write_line;
use crate::schema_builder::refuse_if_steam_runs;

pub(crate) fn verify_tracked_artwork(
    workspace: &Path,
    output: &mut impl Write,
) -> Result<(), XtaskError> {
    let (record, manifest) =
        ArtworkRelease::open(workspace).map_err(|error| invalid(workspace, error.to_string()))?;
    write_line(
        output,
        &format!(
            "{} builds, {} artwork bindings verified",
            record.builds.len(),
            manifest.assets.len()
        ),
    )
}

pub(crate) fn verify_artwork(
    workspace: &Path,
    candidate: Option<&Path>,
    output: &mut impl Write,
) -> Result<(), XtaskError> {
    let directory = candidate.unwrap_or(workspace);
    let (record, manifest) = match candidate {
        Some(path) => ArtworkRelease::open_candidate(path),
        None => ArtworkRelease::open(workspace),
    }
    .map_err(|error| invalid(directory, error.to_string()))?;
    refuse_if_steam_runs()?;
    let stores = Stores::in_workspace(workspace);
    let root = stores.root();
    if candidate.is_some() {
        manifest
            .validate_builds(&release::supported_builds(root)?)
            .map_err(|problem| invalid(directory, problem))?;
    }
    for (&build, expected) in &record.builds {
        if release::inputs(root, build)? != *expected {
            return Err(invalid(
                directory,
                format!("source inputs differ for build {build}"),
            ));
        }
    }
    qualification::verify(root, &manifest, record.builds.keys().copied())?.report(output)
}
