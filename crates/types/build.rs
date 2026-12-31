use std::path::PathBuf;

use soular_codegen::{TypeSetSource, render_type_sets, watch_game_data, write_generated_rust};
use soular_definitions::{DataKind, GameData, TypeSet, workspace_stores};

const SHARED_TYPES_FILE_NAME: &str = "shared.rs";
const SETS_FILE_NAME: &str = "sets.rs";

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let stores = workspace_stores();
    watch_game_data(&stores, &[DataKind::TypeSet.into()]);
    let game_data = GameData::from_directory(stores.root())?;
    let mut sets = Vec::new();
    for module in game_data.type_sets {
        let type_set = TypeSet::from_store(&game_data.store, &module.sha256)?;
        sets.push(TypeSetSource { module, type_set });
    }
    let rendered = render_type_sets("crate::generated", &sets)?;
    let output_directory = PathBuf::from(std::env::var("OUT_DIR")?);
    write_generated_rust(
        &output_directory.join(SHARED_TYPES_FILE_NAME),
        &rendered.shared_source,
    )?;
    write_generated_rust(
        &output_directory.join(SETS_FILE_NAME),
        &rendered.sets_source,
    )?;
    Ok(())
}
