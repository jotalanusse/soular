use std::collections::BTreeSet;

use soular_definitions::{DataModule, EnumType, GameData, TypeSet, WrapperType, module_name};
use soular_ids::Sha256;

use crate::SchemasCodegenError;
use crate::input::{ModuleInput, ModuleParts};
use crate::stored::StoredViewsData;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewSetPlan {
    pub module: DataModule,
    pub aliases_sha256: Sha256,
    /// The type sets it serves, oldest first. The generated code names the first.
    pub type_set_sha256s: Vec<Sha256>,
}

impl ViewSetPlan {
    pub(crate) fn input<'data>(
        &self,
        game_data: &'data GameData,
        stored: &'data StoredViewsData,
    ) -> Result<ModuleInput<'data>, SchemasCodegenError> {
        let first_type_set =
            self.type_set_sha256s
                .first()
                .ok_or_else(|| SchemasCodegenError::NoTypeSets {
                    module_name: self.module.module_name.clone(),
                })?;
        let unknown_type_set = || SchemasCodegenError::UnknownTypeSet {
            sha256: *first_type_set,
        };
        let type_module_name = game_data
            .type_sets
            .iter()
            .find(|module| module.sha256 == *first_type_set)
            .map(|module| module.module_name.as_str())
            .ok_or_else(unknown_type_set)?;
        let schema = &stored.schemas[&self.module.sha256];
        ModuleInput::new(ModuleParts {
            stored: &schema.send_tables,
            class_types: &schema.field_types,
            aliases: &stored.aliases[&self.aliases_sha256],
            type_set: stored
                .type_sets
                .get(first_type_set)
                .ok_or_else(unknown_type_set)?,
            type_module_name,
        })
    }
}

/// The view sets every game version of the version table needs, oldest first.
///
/// A game version joins the module of an earlier version when both have the same
/// entity schema and aliases, and every enum and wrapper the schema's fields name is
/// identical in both type sets.
pub fn plan_view_sets(game_data: &GameData) -> Result<Vec<ViewSetPlan>, SchemasCodegenError> {
    Ok(plan_view_sets_of(
        game_data,
        &StoredViewsData::read(game_data)?,
    ))
}

pub(crate) fn plan_view_sets_of(
    game_data: &GameData,
    stored: &StoredViewsData,
) -> Vec<ViewSetPlan> {
    let mut plans: Vec<ViewSetPlan> = Vec::new();
    for (game_version, entry) in game_data.versions.entries() {
        let names = &stored.schemas[&entry.schema_bundle_sha256].referenced_type_names;
        let joined = plans.iter_mut().find(|plan| {
            plan.module.sha256 == entry.schema_bundle_sha256
                && plan.aliases_sha256 == entry.aliases_sha256
                && same_types(
                    &stored.type_sets[&plan.type_set_sha256s[0]],
                    &stored.type_sets[&entry.type_set_sha256],
                    names,
                )
        });
        match joined {
            Some(plan) => {
                if !plan.type_set_sha256s.contains(&entry.type_set_sha256) {
                    plan.type_set_sha256s.push(entry.type_set_sha256);
                }
                plan.module.game_versions.push(*game_version);
            }
            None => plans.push(ViewSetPlan {
                module: DataModule {
                    module_name: module_name(*game_version),
                    sha256: entry.schema_bundle_sha256,
                    game_versions: vec![*game_version],
                },
                aliases_sha256: entry.aliases_sha256,
                type_set_sha256s: vec![entry.type_set_sha256],
            }),
        }
    }
    plans
}

fn same_types(left: &TypeSet, right: &TypeSet, names: &BTreeSet<String>) -> bool {
    names.iter().all(|name| {
        enum_named(left, name) == enum_named(right, name)
            && wrapper_named(left, name) == wrapper_named(right, name)
    })
}

fn enum_named<'set>(type_set: &'set TypeSet, name: &str) -> Option<&'set EnumType> {
    type_set
        .enums
        .iter()
        .find(|enumeration| enumeration.name == name)
}

fn wrapper_named<'set>(type_set: &'set TypeSet, name: &str) -> Option<&'set WrapperType> {
    type_set
        .wrappers
        .iter()
        .find(|wrapper| wrapper.name == name)
}

#[cfg(test)]
mod tests {
    use soular_definitions::workspace_stores;
    use soular_test_support::TestResult;

    use super::*;

    #[test]
    fn a_plan_with_no_type_set_is_refused() -> TestResult {
        let game_data = GameData::from_directory(workspace_stores().root())?;
        let stored = StoredViewsData::read(&game_data)?;
        let mut plan = plan_view_sets_of(&game_data, &stored)
            .into_iter()
            .next()
            .ok_or("the game data plans no view set")?;
        plan.type_set_sha256s.clear();
        let result = plan.input(&game_data, &stored);
        assert!(
            matches!(result, Err(SchemasCodegenError::NoTypeSets { .. })),
            "a plan with no type set gave an input"
        );
        Ok(())
    }
}
