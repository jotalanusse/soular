use soular_definitions::Emitter;

use crate::SchemasCodegenError;
use crate::catalog::Catalog;
use crate::collect::ModuleLayout;

use super::names::{byte_array, decimal};

const MODULE_ITEM_NAMES: [&str; 4] = ["Module", "GAME_VERSIONS", "classes", "any"];

pub(crate) struct ModuleData {
    pub(crate) rows: Vec<u32>,
    pub(crate) family_table: u32,
}

pub(crate) fn render_module(
    catalog: &Catalog,
    module: &ModuleLayout,
    data: &ModuleData,
    code: &mut Emitter,
) -> Result<(), SchemasCodegenError> {
    for class in &module.classes {
        if MODULE_ITEM_NAMES.contains(&class.name.as_str()) {
            return Err(SchemasCodegenError::NameClash {
                name: class.name.clone(),
                scope: format!("module {}", module.module.module_name),
            });
        }
    }
    let name = &module.module.module_name;
    let layout = byte_array(module.layout.as_bytes());
    let family_table = decimal(data.family_table);
    let game_versions = module
        .module
        .game_versions
        .iter()
        .map(|version| format!("soular_ids::GameVersion({})", decimal(version.0)))
        .collect::<Vec<_>>()
        .join(", ");
    code.line(format_args!(
        "#[cfg_attr(feature = \"compact-docs\", doc(hidden))]
pub mod {name} {{
#[derive(Debug, Clone, Copy)]
pub struct Module;
impl crate::ViewSetModule for Module {{
    const LAYOUT: soular_entities::LayoutFingerprint = soular_entities::LayoutFingerprint::from_bytes({layout});
    const TABLES: &'static [u8] = crate::TABLES;
    const FAMILY_TABLE: u32 = {family_table};
    #[inline]
    fn layout_fingerprint_id() -> soular_entities::LayoutFingerprintId {{
        static ID: std::sync::OnceLock<soular_entities::LayoutFingerprintId> = std::sync::OnceLock::new();
        *ID.get_or_init(|| Self::LAYOUT.id())
    }}
}}
pub const GAME_VERSIONS: &[soular_ids::GameVersion] = &[{game_versions}];"
    ));
    render_class_markers(module, data, code);
    render_class_views(catalog, module, code);
    render_family_views(catalog, module, code);
    code.line("}");
    Ok(())
}

fn render_class_markers(module: &ModuleLayout, data: &ModuleData, code: &mut Emitter) {
    code.line(
        "pub mod classes {
crate::class_markers! {",
    );
    for (class, row) in module.classes.iter().zip(&data.rows) {
        let name = &class.name;
        let class_id = decimal(class.class_id);
        let row = decimal(*row);
        code.line(format_args!("{name} = {class_id}, {row};"));
    }
    code.line(
        "}
}",
    );
}

fn render_class_views(catalog: &Catalog, module: &ModuleLayout, code: &mut Emitter) {
    for class in &module.classes {
        let name = &class.name;
        let mut view = format!("crate::Root<'e, classes::{name}>");
        for block_id in &class.blocks {
            view = format!(
                "crate::shared::{}<{view}>",
                catalog.blocks.get(block_id.0).1
            );
        }
        code.line(format_args!("pub type {name}<'e> = {view};"));
    }
}

fn render_family_views(catalog: &Catalog, module: &ModuleLayout, code: &mut Emitter) {
    code.line("pub mod any {");
    let module_families: std::collections::BTreeSet<&str> = module
        .classes
        .iter()
        .flat_map(|class| class.chain.iter().map(String::as_str))
        .collect();
    for family in catalog
        .families
        .iter()
        .filter(|family| module_families.contains(family.as_str()))
    {
        code.line(format_args!(
            "pub type {family}<'e> = crate::Any<'e, super::Module, crate::shared::family::{family}>;"
        ));
    }
    code.line("}");
}
