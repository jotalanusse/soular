use std::sync::OnceLock;

use soular_definitions::workspace_stores;
use soular_schemas_codegen::{GeneratedViews, ViewsOptions, generate_views};
use soular_test_support::TestResult;

fn generate() -> TestResult<GeneratedViews> {
    Ok(generate_views(
        workspace_stores().root(),
        ViewsOptions {
            should_generate_verify_tables: true,
            ..ViewsOptions::default()
        },
    )?)
}

fn views() -> TestResult<&'static GeneratedViews> {
    static VIEWS: OnceLock<Result<GeneratedViews, String>> = OnceLock::new();
    VIEWS
        .get_or_init(|| generate().map_err(|error| error.to_string()))
        .as_ref()
        .map_err(|error| error.clone().into())
}

#[test]
fn generation_is_deterministic() -> TestResult {
    let first = views()?;
    let second = &generate()?;
    assert!(first.code == second.code, "the code differs between runs");
    assert!(
        first.tables == second.tables,
        "the data differs between runs"
    );
    assert!(
        first.verify == second.verify,
        "the verify tables differ between runs"
    );
    assert_eq!(
        first.report, second.report,
        "the report differs between runs"
    );
    Ok(())
}
