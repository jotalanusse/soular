mod module;
mod names;
mod read;
mod shared;
mod verify;

use std::collections::BTreeMap;

use soular_codegen::{SetEnum, render_set_enum, variant_name};
use soular_definitions::{DefinitionsError, Emitter};

use crate::catalog::Catalog;
use crate::collect::{ModuleLayout, family_members};
use crate::tables::TablesBuilder;
use crate::{SchemasCodegenError, ViewsOptions};

use module::{ModuleData, render_module};
use shared::render_shared;
use verify::{render_verify_format, verify_data};

pub(crate) struct Rendered {
    pub(crate) code: String,
    pub(crate) tables: Vec<u8>,
    pub(crate) verify: Option<Vec<u8>>,
    pub(crate) row_count: usize,
}

pub(crate) fn render(
    catalog: &Catalog,
    modules: &[ModuleLayout],
    options: ViewsOptions,
) -> Result<Rendered, SchemasCodegenError> {
    let mut tables = TablesBuilder::default();
    let mut module_rows = Vec::with_capacity(modules.len());
    for module in modules {
        let mut rows = Vec::with_capacity(module.classes.len());
        for class in &module.classes {
            rows.push(tables.row(&class.row)?);
        }
        module_rows.push(rows);
    }
    let family_indices = catalog.family_indices();
    let mut module_data = Vec::with_capacity(modules.len());
    for (module, rows) in modules.iter().zip(module_rows) {
        let members = family_members(module);
        let by_index: BTreeMap<u32, _> = members
            .iter()
            .filter_map(|(family, class_ids)| Some((*family_indices.get(family)?, class_ids)))
            .collect();
        let family_table = tables.family_table(catalog.families.len(), &by_index)?;
        module_data.push(ModuleData { rows, family_table });
    }
    check_shared_names(catalog)?;
    let row_count = tables.row_count();
    let mut code = Emitter::default();
    TablesBuilder::render_layout(&mut code);
    let verify = if options.should_generate_verify_tables {
        render_verify_format(&mut code);
        let module_rows: Vec<_> = modules
            .iter()
            .zip(&module_data)
            .map(|(module, data)| (module, data.rows.as_slice()))
            .collect();
        Some(verify_data(catalog, &module_rows)?)
    } else {
        None
    };
    render_shared(catalog, &mut code)?;
    for (module, data) in modules.iter().zip(&module_data) {
        render_module(catalog, module, data, &mut code)?;
    }
    render_view_sets(modules, options, &mut code)?;
    Ok(Rendered {
        code: code.into_string(),
        tables: tables.into_bytes(),
        verify,
        row_count,
    })
}

fn render_view_sets(
    modules: &[ModuleLayout],
    options: ViewsOptions,
    code: &mut Emitter,
) -> Result<(), SchemasCodegenError> {
    let first = &modules
        .first()
        .ok_or(DefinitionsError::NoGameVersions)?
        .module
        .module_name;
    render_set_enum(
        &SetEnum {
            type_name: "ViewSet",
            set_noun: "View set",
            type_doc: format!(
                "/// A view set: the typed views of one entity schema, read by one or more game
/// versions. Each set has a module (such as [`{first}`]) with a view per class,
/// exactly as those versions send it; views identical in several sets share their
/// code. [`with_view_set!`](crate::with_view_set) runs code once per set."
            ),
            sha256_doc: "The SHA-256 of the entity schema the set's views read, its bundle's name in the game data store; sets that differ only in their types or aliases share it.",
            modules: modules.iter().map(|module| &module.module).collect(),
        },
        code,
    )?;
    code.line(
        "impl ViewSet {
    pub fn layout(self) -> LayoutFingerprint {
        match self {",
    );
    for module in modules {
        let variant = variant_name(&module.module);
        let name = &module.module.module_name;
        code.line(format_args!(
            "            Self::{variant} => <{name}::Module as ViewSetModule>::LAYOUT,"
        ));
    }
    code.line(
        "        }
    }
}",
    );
    if options.should_generate_verify_tables {
        code.line(
            "impl ViewSet {
    /// How the set's views read every field; `None` when `verify.bin` does not
    /// decode.
    pub fn verify_tables(self) -> Option<verify::Tables<'static>> {
        static VERIFY_TABLES: std::sync::OnceLock<Option<verify::VerifyTables>> =
            std::sync::OnceLock::new();
        VERIFY_TABLES
            .get_or_init(|| verify::VerifyTables::from_bytes(TABLES, VERIFY))
            .as_ref()?
            .view_set(self.as_usize())
    }
}",
        );
    }
    Ok(())
}

fn check_shared_names(catalog: &Catalog) -> Result<(), SchemasCodegenError> {
    let mut names = std::collections::BTreeSet::new();
    let block_names = catalog.blocks.iter().map(|(_, _, name)| name);
    let nested_names = catalog.nested.iter().map(|(_, _, name)| name);
    for name in block_names.chain(nested_names) {
        if !names.insert(name) {
            return Err(SchemasCodegenError::NameClash {
                name: name.to_owned(),
                scope: "the shared views".to_owned(),
            });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_modules_are_refused() {
        let result = render(
            &Catalog::default(),
            &[],
            ViewsOptions {
                should_generate_verify_tables: false,
                ..ViewsOptions::default()
            },
        );
        assert!(
            matches!(
                result,
                Err(SchemasCodegenError::GameData(
                    DefinitionsError::NoGameVersions
                ))
            ),
            "no modules were rendered"
        );
    }
}
