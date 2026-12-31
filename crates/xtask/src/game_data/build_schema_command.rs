use std::io::Write;
use std::path::Path;

use soular_store::Stores;

use crate::cli::BuildSchemaArguments;
use crate::error::{SchemaImportError, XtaskError};
use crate::library_store::LibraryStore;
use crate::paths::LINKED_LIBRARIES_DIRECTORY;
use crate::schema_builder::SchemaBuilder;

use super::LinkedLibraries;

pub(crate) fn build_schema(
    workspace_root: &Path,
    arguments: &BuildSchemaArguments,
    output: &mut impl Write,
) -> Result<(), XtaskError> {
    let schema_builder = SchemaBuilder::prepare(workspace_root, arguments.resources.resolve()?)?;
    match (&arguments.game_root, arguments.game_version) {
        (Some(game_root), _) => schema_builder.build(game_root, &arguments.output, output),
        (None, Some(game_version)) => {
            let store = LibraryStore::new(Stores::in_workspace(workspace_root).root());
            let (linked, _) = LinkedLibraries::link(
                &store,
                &workspace_root.join(LINKED_LIBRARIES_DIRECTORY),
                game_version,
            )?;
            schema_builder.build(linked.game_root(), &arguments.output, output)
        }
        (None, None) => Err(SchemaImportError::NoGameRoot.into()),
    }
}
