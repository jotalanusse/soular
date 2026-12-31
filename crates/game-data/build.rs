#[cfg(feature = "generated")]
use std::path::PathBuf;

#[cfg(feature = "generated")]
use soular_codegen::{render_gameplay, watch_game_data, write_generated_rust};
#[cfg(feature = "generated")]
use soular_definitions::{GameplayStore, VersionTable, workspace_stores};

#[cfg(feature = "generated")]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let stores = workspace_stores();
    let store = GameplayStore::new(stores.root());
    watch_game_data(&stores, &[]);
    store.watch();

    let versions = VersionTable::from_directory(stores.root())?;
    let generated = render_gameplay(&store, &versions)?;
    let output =
        PathBuf::from(std::env::var_os("OUT_DIR").ok_or("missing OUT_DIR")?).join("gameplay.rs");
    write_generated_rust(&output, &generated)?;
    Ok(())
}

#[cfg(not(feature = "generated"))]
fn main() {}
