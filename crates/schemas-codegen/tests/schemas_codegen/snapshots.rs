use std::path::Path;

use soular_definitions::{
    DataKind, FieldTypes, GameDataStore, ProtoSetBundle, QuantizedFloatAlias, SchemaBundle,
    StoredSendTables, TypeSet, VersionTable, canonical_json,
};
use soular_ids::{GameVersion, Sha256};
use soular_schemas_codegen::{GeneratedViews, ViewsOptions, generate_views};
use soular_test_support::{TemporaryDirectory, TestResult};

use crate::fixture_version_entry;

const FIXTURE_GAME_VERSIONS: [GameVersion; 2] = [GameVersion(99_901), GameVersion(99_902)];

fn write_fixture_game_data(root: &Path) -> TestResult {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/schemas_codegen/fixture");
    let store = GameDataStore::new(root);
    let proto_set = ProtoSetBundle::default().write_to_store(&store)?;
    let mut versions = VersionTable::default();
    for game_version in FIXTURE_GAME_VERSIONS {
        let directory = fixture.join(game_version.to_string());
        let read = |name: &str| std::fs::read(directory.join(name));
        let send_tables_path = directory.join("send-tables.json");
        let send_tables = StoredSendTables::from_json(
            &send_tables_path,
            &std::fs::read_to_string(&send_tables_path)?,
        )?
        .write_to_store(&store)?;
        let field_types = store.write(DataKind::FieldTypes, &read("field-types.json")?)?;
        let type_set = store.write(DataKind::TypeSet, &read("types.json")?)?;
        let aliases = store.write(DataKind::Aliases, &read("aliases.json")?)?;
        check_canonical(
            &store,
            &field_types.sha256,
            &type_set.sha256,
            &aliases.sha256,
        )?;
        let schema = SchemaBundle {
            send_tables_sha256: send_tables.sha256,
            field_types_sha256: field_types.sha256,
        }
        .write_to_store(&store)?;
        let entry = fixture_version_entry(
            proto_set.sha256,
            type_set.sha256,
            schema.sha256,
            aliases.sha256,
        );
        versions.write_entry(root, game_version, entry)?;
    }
    Ok(())
}

fn check_canonical(
    store: &GameDataStore,
    field_types: &Sha256,
    type_set: &Sha256,
    aliases: &Sha256,
) -> TestResult {
    let text =
        |kind, sha256| -> TestResult<String> { Ok(String::from_utf8(store.read(kind, sha256)?)?) };
    assert_eq!(
        FieldTypes::from_store(store, field_types)?.to_json()?,
        text(DataKind::FieldTypes, field_types)?
    );
    assert_eq!(
        TypeSet::from_store(store, type_set)?.to_json()?,
        text(DataKind::TypeSet, type_set)?
    );
    let stored_aliases: Vec<QuantizedFloatAlias> = store.read_json(DataKind::Aliases, aliases)?;
    assert_eq!(
        canonical_json(&stored_aliases)?,
        text(DataKind::Aliases, aliases)?
    );
    Ok(())
}

fn fixture_views() -> TestResult<GeneratedViews> {
    let directory = TemporaryDirectory::new("views-fixture")?;
    write_fixture_game_data(directory.path())?;
    Ok(generate_views(
        directory.path(),
        ViewsOptions {
            should_generate_verify_tables: true,
            ..ViewsOptions::default()
        },
    )?)
}

#[test]
fn a_report_without_verify_tables_does_not_list_them() -> TestResult {
    let directory = TemporaryDirectory::new("views-fixture-without-verify")?;
    write_fixture_game_data(directory.path())?;
    let report = generate_views(directory.path(), ViewsOptions::default())?
        .report
        .to_string();
    assert!(!report.contains("verify tables"), "{report}");
    Ok(())
}

#[test]
fn the_fixture_generates_the_report_it_did() -> TestResult {
    let views = fixture_views()?;
    insta::assert_snapshot!("views_report", views.report.to_string());
    Ok(())
}
