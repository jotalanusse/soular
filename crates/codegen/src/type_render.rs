use std::collections::BTreeMap;
use std::collections::btree_map::Entry;

use soular_definitions::{DataModule, Emitter, EnumType, TypeSet, WrapperType, rust_type_name};
use soular_ids::Sha256;

use crate::set_enum::{SetEnum, render_set_enum};
use crate::{CodegenError, TypeRenderProblem};

const RAW_KEYWORDS: [&str; 48] = [
    "abstract", "as", "async", "await", "become", "box", "break", "const", "continue", "do", "dyn",
    "else", "enum", "extern", "false", "final", "fn", "for", "gen", "if", "impl", "in", "let",
    "loop", "macro", "match", "mod", "move", "mut", "override", "priv", "pub", "ref", "return",
    "static", "struct", "trait", "true", "try", "type", "typeof", "unsafe", "unsized", "use",
    "virtual", "where", "while", "yield",
];

const NON_RAW_KEYWORDS: [&str; 5] = ["Self", "self", "super", "crate", "_"];

#[derive(Debug, Clone)]
pub struct TypeSetSource {
    pub module: DataModule,
    pub type_set: TypeSet,
}

#[derive(Debug)]
pub struct RenderedTypeSets {
    pub shared_source: String,
    pub sets_source: String,
}

/// Renders the shared types and one module per type set. A shared type lives in
/// the shared module named after the first set that has it, and a set's module
/// imports its types from those modules through `shared_module_path`, the path of
/// the module that includes the shared source (`crate::generated`). Fails with
/// [`CodegenError::NoGameVersions`] when there are no sets, and with
/// [`TypeRenderProblem::DuplicateRustName`] when two types of one set have one Rust name.
pub fn render_type_sets(
    shared_module_path: &str,
    sets: &[TypeSetSource],
) -> Result<RenderedTypeSets, CodegenError> {
    if sets.is_empty() {
        return Err(CodegenError::NoGameVersions);
    }
    let mut first_modules: BTreeMap<String, &str> = BTreeMap::new();
    let mut shared: BTreeMap<&str, Emitter> = BTreeMap::new();
    let mut sets_source = Emitter::default();
    for TypeSetSource { module, type_set } in sets {
        let name = module.module_name.as_str();
        let mut exports: BTreeMap<String, (&str, &str)> = BTreeMap::new();
        for enum_type in &type_set.enums {
            let first_module = share(
                &mut first_modules,
                &mut shared,
                name,
                &enum_type.canonical_text(),
                |hash| render_enum(enum_type, hash),
            );
            insert_export(&mut exports, &enum_type.name, first_module)?;
        }
        for wrapper_type in &type_set.wrappers {
            let first_module = share(
                &mut first_modules,
                &mut shared,
                name,
                &wrapper_type.canonical_text(),
                |hash| render_wrapper(wrapper_type, hash),
            );
            insert_export(&mut exports, &wrapper_type.name, first_module)?;
        }
        let mut imports: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for (rust_name, (_, first_module)) in &exports {
            imports.entry(*first_module).or_default().push(rust_name);
        }
        sets_source.line(format_args!(
            "
pub mod {name} {{"
        ));
        for (first_module, rust_names) in imports {
            let rust_names = rust_names.join(", ");
            sets_source.line(format_args!(
                "    pub use {shared_module_path}::{first_module}::{{{rust_names}}};"
            ));
        }
        sets_source.line("}");
    }
    let first = &sets[0].module.module_name;
    render_set_enum(
        &SetEnum {
            type_name: "TypeSet",
            set_noun: "Type set",
            type_doc: format!(
                "/// A type set: Valve's enums and wrapper types of one or more game versions. Each
/// set has a module (such as [`{first}`]) with the types exactly as those versions
/// declare them; types identical in several sets are the same Rust type."
            ),
            sha256_doc: "The SHA-256 of the set: its name in the game data store.",
            modules: sets.iter().map(|source| &source.module).collect(),
        },
        &mut sets_source,
    )?;
    let mut shared_source = Emitter::default();
    for (name, body) in shared {
        shared_source.line(format_args!("pub(crate) mod {name} {{"));
        shared_source.text(body.as_str());
        shared_source.line("}");
    }
    Ok(RenderedTypeSets {
        shared_source: shared_source.into_string(),
        sets_source: sets_source.into_string(),
    })
}

/// A Valve name as a Rust identifier: unchanged; a raw identifier when it is a
/// keyword; with an underscore appended when it is one of the keywords that cannot
/// be raw (`self`, `Self`, `super`, `crate`, `_`).
pub fn rust_identifier(valve_name: &str) -> String {
    if NON_RAW_KEYWORDS.contains(&valve_name) {
        format!("{valve_name}_")
    } else if RAW_KEYWORDS.contains(&valve_name) {
        format!("r#{valve_name}")
    } else {
        valve_name.to_owned()
    }
}

fn share<'set>(
    first_modules: &mut BTreeMap<String, &'set str>,
    shared: &mut BTreeMap<&'set str, Emitter>,
    module_name: &'set str,
    canonical_text: &str,
    render: impl FnOnce(&str) -> Emitter,
) -> &'set str {
    match first_modules.entry(type_hash(canonical_text)) {
        Entry::Occupied(occupied) => occupied.get(),
        Entry::Vacant(vacant) => {
            let body = render(vacant.key());
            shared.entry(module_name).or_default().text(body.as_str());
            vacant.insert(module_name)
        }
    }
}

fn insert_export<'set>(
    exports: &mut BTreeMap<String, (&'set str, &'set str)>,
    type_name: &'set str,
    first_module: &'set str,
) -> Result<(), CodegenError> {
    match exports.entry(rust_type_name(type_name)) {
        Entry::Vacant(vacant) => {
            vacant.insert((type_name, first_module));
            Ok(())
        }
        Entry::Occupied(occupied) => Err(TypeRenderProblem::DuplicateRustName {
            rust_name: occupied.key().clone(),
            first_type_name: occupied.get().0.to_owned(),
            second_type_name: type_name.to_owned(),
        }
        .into()),
    }
}

fn type_hash(canonical_text: &str) -> String {
    Sha256::from_content(canonical_text.as_bytes()).to_string()
}

fn render_enum(enum_type: &EnumType, hash: &str) -> Emitter {
    let name = rust_identifier(&rust_type_name(&enum_type.name));
    let integer = enum_type.integer_type.rust_name();
    let mut body = Emitter::default();
    body.line(format_args!(
        "    /// The definition with SHA-256 `{hash}`, shared by every type set that has it.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize)]
    #[serde(transparent)]
    pub struct {name}(pub {integer});

    impl {name} {{"
    ));
    for value in &enum_type.values {
        let value_name = rust_identifier(&value.name);
        let number = value.value;
        body.line(format_args!(
            "        pub const {value_name}: Self = Self({number});"
        ));
    }
    body.line("    }");
    body
}

fn render_wrapper(wrapper_type: &WrapperType, hash: &str) -> Emitter {
    let name = rust_identifier(&rust_type_name(&wrapper_type.name));
    let value_type = wrapper_type.value_type.rust_name();
    let derives = if wrapper_type.value_type.is_float() {
        "Debug, Clone, Copy, PartialEq, PartialOrd, serde::Serialize"
    } else {
        "Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize"
    };
    let mut body = Emitter::default();
    body.line(format_args!(
        "    /// The definition with SHA-256 `{hash}`, shared by every type set that has it.
    #[derive({derives})]
    #[serde(transparent)]
    pub struct {name}(pub {value_type});"
    ));
    body
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keywords_become_raw_identifiers_or_get_an_underscore() {
        assert_eq!(rust_identifier("type"), "r#type");
        assert_eq!(rust_identifier("Self"), "Self_");
        assert_eq!(rust_identifier("self"), "self_");
        assert_eq!(rust_identifier("loop"), "r#loop");
        assert_eq!(rust_identifier("ESlot_Invalid"), "ESlot_Invalid");
    }
}
