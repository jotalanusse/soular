use std::collections::BTreeMap;
use std::io::Write;
use std::path::Path;

use soular_definitions::{GameDataStore, canonical_json};
use soular_game_data::{PresentationCatalog, PresentationMember, manifest_path, payload_path};
use soular_jobs::Pool;
use soular_store::Stores;

use super::fetch_assets_command::{AssetStore, invalid};
use super::import_presentation_command::selected_versions;
use crate::cli::VerifyPresentationArguments;
use crate::error::XtaskError;
use crate::files::{read_text, write_line};

const SOURCE_HASH_MEMORY_ESTIMATE_BYTES: u64 = 1 << 20;

pub(crate) fn verify_presentation(
    workspace: &Path,
    game_data: &GameDataStore,
    arguments: &VerifyPresentationArguments,
    output: &mut impl Write,
) -> Result<(), XtaskError> {
    let stores = Stores::in_workspace(workspace);
    let root = stores.root();
    let archive = AssetStore::new(root);
    let mut catalogs = Vec::new();
    for version in selected_versions(game_data, &arguments.versions)? {
        let path = manifest_path(root, version);
        let catalog = PresentationCatalog::open(root, version)
            .map_err(|problem| invalid(&path, problem.to_string()))?;
        let manifest = archive.read_version(version, None)?;
        if read_text(&path)? != canonical_json(&manifest)? {
            return Err(invalid(&path, "asset manifest is not canonical"));
        }
        catalogs.push((version, path, catalog));
    }
    let mut sources = BTreeMap::new();
    let mut payloads: BTreeMap<_, &PresentationMember> = BTreeMap::new();
    let mut lines = Vec::new();
    for (version, path, catalog) in &catalogs {
        let locales = catalog.locale_manifest().map(|locales| &locales.sources);
        for (name, source) in catalog
            .manifest()
            .sources
            .iter()
            .chain(locales.into_iter().flatten())
        {
            sources.insert(
                (archive.path(name, source)?, source.size_bytes),
                (name, source),
            );
        }
        let mut members = 0;
        for member in catalog
            .packages()
            .values()
            .flat_map(|package| package.members.values())
        {
            members += 1;
            let hash = member.payload_sha256;
            let payload = payload_path(root, &member.path, hash)?;
            if let Some(first) = payloads.get(&payload) {
                if first.size_bytes() != member.size_bytes() {
                    return Err(invalid(path, format!("conflicting sizes for {hash}")));
                }
                continue;
            }
            payloads.insert(payload, member);
        }
        lines.push(format!("{version}: verified {members} visual members"));
    }
    let pool = Pool::new(arguments.resources.resolve()?);
    let sources: Vec<_> = sources.into_values().collect();
    pool.try_map(
        &sources,
        |_| SOURCE_HASH_MEMORY_ESTIMATE_BYTES,
        |(name, source)| AssetStore::new(root).verify_source(name, source),
    )?;
    let payloads: Vec<_> = payloads.into_iter().collect();
    pool.try_map(
        &payloads,
        |(_, member)| member.size_bytes(),
        |(payload, member)| {
            member
                .read(root)
                .map(drop)
                .map_err(|problem| invalid(payload, problem.to_string()))
        },
    )?;
    for line in lines {
        write_line(output, &line)?;
    }
    write_line(
        output,
        &format!("{} unique payloads verified", payloads.len()),
    )
}
