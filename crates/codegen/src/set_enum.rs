use heck::{ToSnakeCase, ToUpperCamelCase};
use soular_definitions::{DataModule, Emitter};
use soular_ids::Sha256;

use crate::CodegenError;

#[derive(Debug, Clone)]
pub struct SetEnum<'module> {
    pub type_name: &'static str,
    pub set_noun: &'static str,
    pub type_doc: String,
    pub sha256_doc: &'static str,
    pub modules: Vec<&'module DataModule>,
}

pub fn variant_name(module: &DataModule) -> String {
    module.module_name.to_upper_camel_case()
}

/// Renders the enum of the sets, whose modules are ordered oldest first, with its
/// `GAME_VERSIONS` table and its lookups. Fails with
/// [`CodegenError::NoGameVersions`], writing nothing, when there are no modules.
/// Nonempty `type_doc` text must include its `///` prefixes.
pub fn render_set_enum(set_enum: &SetEnum<'_>, emitter: &mut Emitter) -> Result<(), CodegenError> {
    if set_enum.modules.is_empty() {
        return Err(CodegenError::NoGameVersions);
    }
    render_enum(set_enum, emitter);
    render_game_version_table(set_enum, emitter);
    render_lookups(set_enum, emitter);
    render_with_set(set_enum, emitter);
    Ok(())
}

pub(crate) fn game_version_list(module: &DataModule) -> String {
    module
        .game_versions
        .iter()
        .map(|game_version| format!("soular_ids::GameVersion({game_version})"))
        .collect::<Vec<_>>()
        .join(", ")
}

pub(crate) fn render_sha256_arms(
    variants: impl Iterator<Item = (Sha256, String)>,
    emitter: &mut Emitter,
) {
    let mut variants_by_sha256: Vec<(Sha256, Vec<String>)> = Vec::new();
    for (sha256, variant) in variants {
        match variants_by_sha256
            .iter_mut()
            .find(|(existing, _)| *existing == sha256)
        {
            Some((_, sharing_variants)) => sharing_variants.push(variant),
            None => variants_by_sha256.push((sha256, vec![variant])),
        }
    }
    for (sha256, sharing_variants) in &variants_by_sha256 {
        let patterns = sharing_variants
            .iter()
            .map(|variant| format!("Self::{variant}"))
            .collect::<Vec<_>>()
            .join(" | ");
        let bytes = sha256.as_bytes();
        emitter.line(format_args!(
            "            {patterns} => soular_ids::Sha256::from_bytes({bytes:?}),"
        ));
    }
}

fn render_enum(set_enum: &SetEnum<'_>, emitter: &mut Emitter) {
    let SetEnum {
        type_name,
        type_doc,
        modules,
        ..
    } = set_enum;
    emitter.line("");
    emitter.line(type_doc);
    emitter.line(format_args!(
        "#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum {type_name} {{"
    ));
    for module in modules {
        let variant = variant_name(module);
        emitter.line(format_args!("    {variant},"));
    }
    emitter.line("}");
}

fn render_game_version_table(set_enum: &SetEnum<'_>, emitter: &mut Emitter) {
    let type_name = set_enum.type_name;
    let mut game_versions: Vec<(u32, String)> = Vec::new();
    for module in &set_enum.modules {
        let variant = variant_name(module);
        for game_version in &module.game_versions {
            game_versions.push((game_version.0, variant.clone()));
        }
    }
    game_versions.sort_unstable();
    emitter.line(format_args!(
        "
const GAME_VERSIONS: &[(u32, {type_name})] = &["
    ));
    for (version, variant) in &game_versions {
        emitter.line(format_args!("    ({version}, {type_name}::{variant}),"));
    }
    emitter.line("];");
}

fn render_lookups(set_enum: &SetEnum<'_>, emitter: &mut Emitter) {
    let SetEnum {
        type_name,
        set_noun,
        sha256_doc,
        modules,
        ..
    } = set_enum;
    let module_count = modules.len();
    let lowercase_noun = set_noun.to_lowercase();
    let latest = modules.last().map_or_default(|module| variant_name(module));
    emitter.line(format_args!(
        "
impl {type_name} {{
    /// Every {lowercase_noun}, oldest first.
    pub const ALL: [Self; {module_count}] = ["
    ));
    for module in modules {
        let variant = variant_name(module);
        emitter.line(format_args!("        Self::{variant},"));
    }
    emitter.line(format_args!(
        "    ];

    pub const LATEST: Self = Self::{latest};

    /// The set of a game version; `None` when the version was not imported.
    pub fn from_game_version(game_version: soular_ids::GameVersion) -> Option<Self> {{
        GAME_VERSIONS
            .binary_search_by_key(&game_version.0, |(version, _)| *version)
            .ok()
            .map(|position| GAME_VERSIONS[position].1)
    }}

    /// The position of the set in [`{type_name}::ALL`].
    #[inline]
    pub fn as_usize(self) -> usize {{
        match self {{"
    ));
    for (position, module) in modules.iter().enumerate() {
        let variant = variant_name(module);
        emitter.line(format_args!("            Self::{variant} => {position},"));
    }
    emitter.line(
        "        }
    }

    /// The module name, such as `v6711`.
    pub fn name(self) -> &'static str {
        match self {",
    );
    for module in modules {
        let variant = variant_name(module);
        let name = &module.module_name;
        emitter.line(format_args!("            Self::{variant} => \"{name}\","));
    }
    emitter.line(format_args!(
        "        }}
    }}

    /// {sha256_doc}
    pub fn sha256(self) -> soular_ids::Sha256 {{
        match self {{"
    ));
    render_sha256_arms(
        modules
            .iter()
            .map(|module| (module.sha256, variant_name(module))),
        emitter,
    );
    emitter.line(
        "        }
    }

    /// The imported game versions that use this set, ascending.
    pub fn game_versions(self) -> &'static [soular_ids::GameVersion] {
        match self {",
    );
    for module in modules {
        let variant = variant_name(module);
        let list = game_version_list(module);
        emitter.line(format_args!("            Self::{variant} => &[{list}],"));
    }
    emitter.line(
        "        }
    }
}",
    );
}

fn render_with_set(set_enum: &SetEnum<'_>, emitter: &mut Emitter) {
    let SetEnum {
        type_name,
        set_noun,
        modules,
        ..
    } = set_enum;
    let lowercase_noun = set_noun.to_lowercase();
    let macro_name = format!("with_{}", type_name.to_snake_case());
    emitter.line(format_args!(
        "
/// Runs code with the module of a {lowercase_noun}: `{macro_name}!(set, module => …)`
/// expands to a `match` with one arm per set, where `module` names that set's
/// module. The code is compiled once per set, so it only compiles if every set
/// has what it uses, with the same types.
#[macro_export]
macro_rules! {macro_name} {{
    ($set:expr, $module:ident => $body:expr) => {{
        match $set {{"
    ));
    for module in modules {
        let variant = variant_name(module);
        let name = &module.module_name;
        emitter.line(format_args!(
            "            $crate::{type_name}::{variant} => {{
                use $crate::{name} as $module;
                $body
            }}"
        ));
    }
    emitter.line(
        "        }
    };
}",
    );
}

#[cfg(test)]
mod tests {
    use soular_ids::GameVersion;

    use super::*;
    use soular_test_support::TestResult;

    const SHARED_SHA256: &str = "1111111111111111111111111111111111111111111111111111111111111111";
    const OTHER_SHA256: &str = "2222222222222222222222222222222222222222222222222222222222222222";

    fn module(module_name: &str, sha256: &str, game_version: u32) -> DataModule {
        DataModule {
            module_name: module_name.to_owned(),
            sha256: Sha256::parse(sha256).unwrap(),
            game_versions: vec![GameVersion(game_version)],
        }
    }

    #[test]
    fn no_modules_are_refused() {
        let mut emitter = Emitter::default();
        let result = render_set_enum(
            &SetEnum {
                type_name: "ViewSet",
                set_noun: "View set",
                type_doc: "/// A view set.".to_owned(),
                sha256_doc: "The SHA-256 of the entity schema.",
                modules: Vec::new(),
            },
            &mut emitter,
        );
        assert!(
            matches!(result, Err(CodegenError::NoGameVersions)),
            "no modules gave {result:?}"
        );
        assert_eq!(emitter.as_str(), "");
    }

    #[test]
    fn variants_with_the_same_sha256_share_one_match_arm() -> TestResult {
        let modules = [
            module("v6736", SHARED_SHA256, 6736),
            module("v6753", SHARED_SHA256, 6753),
            module("v6801", OTHER_SHA256, 6801),
        ];
        let mut emitter = Emitter::default();
        render_set_enum(
            &SetEnum {
                type_name: "ViewSet",
                set_noun: "View set",
                type_doc: "/// A view set.".to_owned(),
                sha256_doc: "The SHA-256 of the entity schema.",
                modules: modules.iter().collect(),
            },
            &mut emitter,
        )?;
        let source = emitter.as_str();
        let constant = |sha256| {
            format!(
                "soular_ids::Sha256::from_bytes({:?})",
                Sha256::parse(sha256).unwrap().as_bytes()
            )
        };
        assert!(source.contains(&format!(
            "Self::V6736 | Self::V6753 => {},",
            constant(SHARED_SHA256)
        )));
        assert!(source.contains(&format!("Self::V6801 => {},", constant(OTHER_SHA256))));
        assert!(source.contains("Self::V6801 => &[soular_ids::GameVersion(6801)],"));
        assert!(source.contains("/// The SHA-256 of the entity schema."));
        Ok(())
    }
}
