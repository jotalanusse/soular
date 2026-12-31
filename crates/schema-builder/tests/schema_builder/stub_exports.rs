use std::path::Path;

use soular_schema_builder::missing_stub_exports;
use soular_test_support::TestResult;

use crate::support::InstalledGame;

const STUB_EXPORTS_PATH: &str = "../steam-stub/exports.txt";

#[test]
fn the_stub_exports_every_steam_function_the_libraries_import() -> TestResult {
    let Some(game) = InstalledGame::find()? else {
        return Ok(());
    };
    let stub_exports =
        std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(STUB_EXPORTS_PATH))?;
    let missing = missing_stub_exports(&game.root, &stub_exports)?;
    assert_eq!(missing, Vec::new());
    Ok(())
}
