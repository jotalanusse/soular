use std::io::Write;

use soular_definitions::{GameDataStore, VersionTable};
use soular_jobs::Pool;

use super::source_import::{PROTO_LIBRARIES, import_protos, runtime_proto_sets};
use crate::cli::SourceImportArguments;
use crate::error::{GameDataError, XtaskError};
use crate::files::write_line;
use crate::library_store::LibraryStore;
use crate::schema_import::SchemaOutcome;

const SOURCE_EXTRACTION_MEMORY_ESTIMATE_BYTES: u64 = 256 << 20;

pub(crate) fn refresh_sources(
    game_data: &GameDataStore,
    libraries: &LibraryStore,
    arguments: &SourceImportArguments,
    output: &mut impl Write,
) -> Result<(), XtaskError> {
    let mut versions = VersionTable::from_directory(game_data.stores().root())?;
    let selected: Vec<_> = if arguments.game_versions.is_empty() {
        versions.entries().keys().copied().collect()
    } else {
        arguments.game_versions.clone()
    };
    if selected.is_empty() {
        return Err(GameDataError::NoGameVersions {
            selection: "imported game versions",
        }
        .into());
    }
    let selected = selected
        .into_iter()
        .map(|game_version| {
            let entry = versions
                .get(game_version)
                .cloned()
                .ok_or(GameDataError::UnknownGameVersion { game_version })?;
            Ok((game_version, entry))
        })
        .collect::<Result<Vec<_>, XtaskError>>()?;
    let extracted = Pool::new(arguments.resources.resolve()?).try_map(
        &selected,
        |_| SOURCE_EXTRACTION_MEMORY_ESTIMATE_BYTES,
        |&(game_version, ref entry)| {
            libraries.require_version(game_version, entry.library_manifest_id)?;
            let paths = PROTO_LIBRARIES
                .into_iter()
                .map(|library| {
                    Ok((
                        library,
                        libraries.library_of_version(game_version, library)?,
                    ))
                })
                .collect::<Result<Vec<_>, XtaskError>>()?;
            let imported = import_protos(game_data, game_version, &paths)?;
            Ok::<_, XtaskError>((imported, SchemaOutcome::from_store(game_data, entry)?))
        },
    )?;
    let mut runtime_sets = runtime_proto_sets(game_data, &versions)?;
    for ((game_version, entry), (mut imported, schema)) in selected.into_iter().zip(extracted) {
        imported.share_runtime_set(&mut runtime_sets);
        let entry = imported.version_entry(
            game_version,
            &schema,
            entry.type_set_sha256,
            entry.library_manifest_id,
        )?;
        versions.write_entry(game_data.stores().root(), game_version, entry)?;
        write_line(
            output,
            &format!(
                "{game_version}: native proto source {}, message catalog {}",
                imported.source.sha256, imported.message_catalog.sha256
            ),
        )?;
    }
    Ok(())
}
