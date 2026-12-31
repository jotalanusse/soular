mod fixture_build;

use std::path::PathBuf;

use soular_codegen::{watch_game_data, write_generated_rust, write_if_changed};
use soular_definitions::{DataKind, workspace_stores};
use soular_schemas_codegen::{ViewsOptions, generate_views};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let stores = workspace_stores();
    watch_game_data(
        &stores,
        &[
            DataKind::SchemaBundle.into(),
            DataKind::SendTables.into(),
            DataKind::FieldTypes.into(),
            DataKind::Aliases.into(),
            DataKind::TypeSet.into(),
        ],
    );
    let options = ViewsOptions {
        should_generate_verify_tables: std::env::var_os("CARGO_FEATURE_VERIFY").is_some(),
        ..ViewsOptions::default()
    };
    let views = generate_views(stores.root(), options)?;
    let output_directory = PathBuf::from(std::env::var("OUT_DIR")?);
    write_generated_rust(&output_directory.join("views.rs"), &views.code)?;
    write_if_changed(&output_directory.join("tables.bin"), &views.tables)?;
    if let Some(verify) = &views.verify {
        write_if_changed(&output_directory.join("verify.bin"), verify)?;
        fixture_build::generate(&output_directory)?;
    }
    write_if_changed(
        &output_directory.join("report.txt"),
        format!("{}\n", views.report).as_bytes(),
    )?;
    Ok(())
}
