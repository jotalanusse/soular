use std::path::PathBuf;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let output = PathBuf::from(
        std::env::args()
            .nth(1)
            .ok_or("usage: dump_views <directory>")?,
    );
    let views = soular_schemas_codegen::generate_views(
        soular_definitions::workspace_stores().root(),
        soular_schemas_codegen::ViewsOptions {
            should_generate_verify_tables: true,
            ..soular_schemas_codegen::ViewsOptions::default()
        },
    )?;
    std::fs::create_dir_all(&output)?;
    std::fs::write(output.join("views.rs"), &views.code)?;
    std::fs::write(output.join("tables.bin"), &views.tables)?;
    std::fs::write(output.join("report.txt"), format!("{}\n", views.report))?;
    Ok(())
}
