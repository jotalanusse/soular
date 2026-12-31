use std::path::Path;

use soular_definitions::{
    DataKind, EnumType, EnumValue, GameData, GameDataStore, ProtoSetBundle, ScalarType,
    SchemaBundle, StoredSendTables, TypeSet, VersionTable, workspace_stores,
};
use soular_ids::GameVersion;
use soular_schemas_codegen::{ViewSetPlan, plan_view_sets};
use soular_test_support::{TemporaryDirectory, TestResult};

use crate::{fixture_version_entry, planned_view_sets};

const NESTED_ENUM_NAME: &str = "Outer::EState";

fn plan_of(plans: &[ViewSetPlan], game_version: u32) -> TestResult<&ViewSetPlan> {
    Ok(plans
        .iter()
        .find(|plan| {
            plan.module
                .game_versions
                .contains(&GameVersion(game_version))
        })
        .ok_or_else(|| format!("no module serves game version {game_version}"))?)
}

#[test]
fn every_game_version_is_served_by_exactly_one_module() -> TestResult {
    let game_data = GameData::from_directory(workspace_stores().root())?;
    let plans = plan_view_sets(&game_data)?;
    for game_version in game_data.versions.entries().keys() {
        let serving = plans
            .iter()
            .filter(|plan| plan.module.game_versions.contains(game_version))
            .count();
        assert_eq!(
            serving, 1,
            "game version {game_version} is served by {serving} modules"
        );
    }
    Ok(())
}

#[test]
fn versions_with_one_schema_and_identical_referenced_types_share_a_module() -> TestResult {
    let plans = planned_view_sets()?;
    assert_eq!(
        plan_of(&plans, 6821)?.module.module_name,
        plan_of(&plans, 6801)?.module.module_name
    );
    assert_eq!(
        plan_of(&plans, 6746)?.module.module_name,
        plan_of(&plans, 6736)?.module.module_name
    );
    Ok(())
}

#[test]
fn a_type_set_whose_referenced_enum_differs_gets_its_own_module() -> TestResult {
    let plans = planned_view_sets()?;
    let earlier = plan_of(&plans, 6745)?;
    let later = plan_of(&plans, 6753)?;
    assert_eq!(
        earlier.module.sha256, later.module.sha256,
        "6745 and 6753 share an entity schema"
    );
    assert_ne!(
        earlier.module.module_name, later.module.module_name,
        "EModifierValue has 247 values in 6745 and 248 in 6753"
    );
    Ok(())
}

fn write_nested_enum_game_data(root: &Path) -> TestResult {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/schemas_codegen/fixture/99901");
    let store = GameDataStore::new(root);
    let send_tables_path = fixture.join("send-tables.json");
    let send_tables_text = std::fs::read_to_string(&send_tables_path)?;
    let score_field = r#""name":"m_iScore","var_type":"int32""#;
    if !send_tables_text.contains(score_field) {
        return Err("the fixture has no int32 m_iScore field".into());
    }
    let send_tables = StoredSendTables::from_json(
        &send_tables_path,
        &send_tables_text.replace(
            score_field,
            &format!(r#""name":"m_iScore","var_type":"{NESTED_ENUM_NAME}""#),
        ),
    )?
    .write_to_store(&store)?;
    let field_types = store.write(
        DataKind::FieldTypes,
        &std::fs::read(fixture.join("field-types.json"))?,
    )?;
    let aliases = store.write(
        DataKind::Aliases,
        &std::fs::read(fixture.join("aliases.json"))?,
    )?;
    let schema = SchemaBundle {
        send_tables_sha256: send_tables.sha256,
        field_types_sha256: field_types.sha256,
    }
    .write_to_store(&store)?;
    let proto_set = ProtoSetBundle::default().write_to_store(&store)?;
    let mut versions = VersionTable::default();
    for (game_version, value_count) in [(GameVersion(99_901), 1), (GameVersion(99_902), 2)] {
        let type_set = TypeSet {
            enums: vec![EnumType {
                name: NESTED_ENUM_NAME.to_owned(),
                integer_type: ScalarType::Uint32,
                values: (0..value_count)
                    .map(|value| EnumValue {
                        name: format!("STATE_{value}"),
                        value,
                    })
                    .collect(),
            }],
            wrappers: Vec::new(),
        }
        .write_to_store(&store)?;
        versions.write_entry(
            root,
            game_version,
            fixture_version_entry(
                proto_set.sha256,
                type_set.sha256,
                schema.sha256,
                aliases.sha256,
            ),
        )?;
    }
    Ok(())
}

#[test]
fn a_type_set_whose_referenced_nested_enum_differs_gets_its_own_module() -> TestResult {
    let directory = TemporaryDirectory::new("plan-nested-enum")?;
    write_nested_enum_game_data(directory.path())?;
    let plans = plan_view_sets(&GameData::from_directory(directory.path())?)?;
    assert_ne!(
        plan_of(&plans, 99_901)?.module.module_name,
        plan_of(&plans, 99_902)?.module.module_name,
        "{NESTED_ENUM_NAME} has one value in 99901 and two in 99902"
    );
    Ok(())
}

#[test]
fn versions_with_identical_data_share_a_module_and_different_schemas_or_aliases_never_do()
-> TestResult {
    let game_data = GameData::from_directory(workspace_stores().root())?;
    let plans = plan_view_sets(&game_data)?;
    let entries: Vec<_> = game_data.versions.entries().iter().collect();
    for (position, (game_version, entry)) in entries.iter().enumerate() {
        let module = &plan_of(&plans, game_version.0)?.module.module_name;
        for (other_version, other) in &entries[position + 1..] {
            let other_module = &plan_of(&plans, other_version.0)?.module.module_name;
            let is_identical = entry.schema_bundle_sha256 == other.schema_bundle_sha256
                && entry.aliases_sha256 == other.aliases_sha256
                && entry.type_set_sha256 == other.type_set_sha256;
            let is_separate = entry.schema_bundle_sha256 != other.schema_bundle_sha256
                || entry.aliases_sha256 != other.aliases_sha256;
            if is_identical {
                assert_eq!(
                    module, other_module,
                    "{game_version} and {other_version} have identical data"
                );
            }
            if is_separate {
                assert_ne!(
                    module, other_module,
                    "{game_version} and {other_version} differ in schema or aliases"
                );
            }
        }
    }
    Ok(())
}
