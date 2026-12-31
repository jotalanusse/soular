use proc_macro2::{Span, TokenTree};
use syn::spanned::Spanned;
use syn::visit::{self, Visit};
use syn::{
    AttrStyle, Attribute, Expr, Field, ImplItem, Item, ItemMod, Lit, Meta, PatIdent, Signature,
    Type, Variant, Visibility,
};

use super::item_order::comments;

pub(super) const COMMENT_PROBLEM: &str = "keep implementation notes outside the source file";
const DOC_PLACE_PROBLEM: &str =
    "doc comment outside the public API of a library crate and clap help";
const DOC_TEXT_PROBLEM: &str = "doc comment names a documentation page or date";
const CONVERSION_PROBLEM: &str = "a failed conversion becomes a fallback value; return Option or Result, or write the invariant once in a named helper with debug_assert!";
const SCHEMA_DOC_PROBLEM: &str = "doc comment on a JsonSchema type, which a tool shows as its description; write a schemars attribute";
const SCHEMA_DERIVE: &str = "JsonSchema";
const CLAP_DERIVES: [&str; 4] = ["Parser", "Args", "Subcommand", "ValueEnum"];
const NAMED_ATTRIBUTES: [&str; 4] = ["arg", "command", "value", "serde"];
const DATA_SPELLING_KEYS: [&str; 2] = ["rename", "alias"];
const PREDICATE_PREFIXES: [&str; 5] = ["is_", "has_", "was_", "should_", "may_"];
pub(super) const VARIABLE_PREFIX: &str = "SOULAR_";
const APPROVED_UNSAFE: &[(&str, &str)] = &[
    ("crates/schema-builder/src/harness/loader.rs", "<module>"),
    ("crates/schema-builder/src/harness/valve.rs", "<module>"),
    ("crates/steam-stub/src/lib.rs", "mod exports"),
    ("crates/steam-stub/src/lib.rs", "static soular_stub_marker"),
];
const THEME_MODULE: &str = "crates/app/src/theme";
const THEME_VALUE_CALLS: [&str; 7] = ["px", "rems", "rgb", "rgba", "hsla", "black", "white"];
const THEME_VALUE_EXCEPTIONS: [(&str, &str); 14] = [
    (
        "crates/app/src/app/screenshots.rs",
        "window sizes of the screenshot capture, test code",
    ),
    (
        "crates/app/src/replay/charts/geometry.rs",
        "painter geometry of the charts",
    ),
    (
        "crates/app/src/replay/drawn_paths.rs",
        "painter geometry of drawn paths",
    ),
    (
        "crates/app/src/replay/event_overlay.rs",
        "painter geometry of the event markers",
    ),
    (
        "crates/app/src/replay/frame_bench.rs",
        "window and map sizes of the frame benchmark's trials",
    ),
    (
        "crates/app/src/replay/frame_bench/offscreen.rs",
        "window sizes of the frame benchmark's offscreen trials",
    ),
    (
        "crates/app/src/replay/map/markers.rs",
        "painter geometry of the map markers",
    ),
    (
        "crates/app/src/replay/map/movement.rs",
        "painter geometry of map movement",
    ),
    (
        "crates/app/src/replay/map/paint.rs",
        "painter geometry of the map",
    ),
    (
        "crates/app/src/replay/map/placement.rs",
        "painter geometry of map placement",
    ),
    (
        "crates/app/src/replay/map/players.rs",
        "painter geometry of the player badges",
    ),
    (
        "crates/app/src/replay/map/style.rs",
        "the map painter's style, `MapStyle`",
    ),
    (
        "crates/app/src/replay/objective_markers.rs",
        "painter geometry of the objective markers",
    ),
    (
        "crates/app/src/replay/time_axis.rs",
        "painter geometry of the time axis",
    ),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct RuleProblem {
    pub(super) line_number: usize,
    pub(super) reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Constant {
    pub(super) name: String,
    pub(super) value: String,
    pub(super) line_number: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct VariableRead {
    pub(super) name: String,
    pub(super) line_number: usize,
}

#[derive(Debug, Default)]
pub(super) struct RustReport {
    pub(super) problems: Vec<RuleProblem>,
    pub(super) constants: Vec<Constant>,
    pub(super) variables: Vec<VariableRead>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CodeKind {
    LibraryRoot,
    Library,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DeclarationKind {
    Binding,
    Field,
    Variant,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ThemeValues {
    Free,
    Colours,
    ColoursAndPixels,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DocScope {
    Hidden,
    PublicItems,
    Members,
}

#[derive(Debug)]
struct Checker<'text> {
    text: &'text str,
    file: &'text str,
    current_item: String,
    is_inspect_cli: bool,
    is_example: bool,
    is_test: bool,
    theme_values: ThemeValues,
    report: RustReport,
}

impl Checker<'_> {
    fn report(&mut self, span: Span, reason: impl Into<String>) {
        self.report.problems.push(RuleProblem {
            line_number: span.start().line,
            reason: reason.into(),
        });
    }

    fn check_name(&mut self, name: &syn::Ident, kind: DeclarationKind) {
        let name_text = name.to_string();
        if has_directory_word(&name_text) {
            self.report(name.span(), "use directory in names");
        }
        let is_cli_events = self.is_inspect_cli
            && kind == DeclarationKind::Variant
            && name == "Events"
            && matches!(self.current_item.as_str(), "Subcommand" | "SubcommandKind");
        if is_cli_events {
            return;
        }
        if let Some(replacement) = replacement_name(&name_text, kind) {
            self.report(
                name.span(),
                format!("use {replacement} instead of `{name_text}`"),
            );
        }
    }

    fn check_string_names(&mut self, span: Span, text: &str) {
        for word in text.split(|character: char| {
            !character.is_alphanumeric() && character != '_' && character != '-'
        }) {
            let name = word.trim_start_matches('-').replace('-', "_");
            if let Some(replacement) = replacement_name(&name, DeclarationKind::Binding) {
                self.report(span, format!("use {replacement} instead of `{word}`"));
            }
        }
    }

    fn check_help(&mut self, attributes: &[Attribute], attribute_name: &str) {
        let mut clap_attributes = attributes
            .iter()
            .filter(|attribute| attribute.path().is_ident(attribute_name));
        let Some(first) = clap_attributes.next() else {
            return;
        };
        let has_help = !doc_text(attributes).trim().is_empty()
            || [first].into_iter().chain(clap_attributes).any(|attribute| {
                let tokens = attribute
                    .meta
                    .require_list()
                    .map_or_default(|list| list.tokens.clone());
                !key_values(tokens.clone(), "help").is_empty()
                    || !key_values(tokens, "long_help").is_empty()
            });
        if !has_help {
            self.report(first.span(), "argument has no help text");
        }
    }

    fn collect_variable(&mut self, span: Span, text: &str) {
        if text.strip_prefix(VARIABLE_PREFIX).is_some_and(|rest| {
            !rest.is_empty()
                && rest.chars().all(|character| {
                    character.is_ascii_uppercase() || character.is_ascii_digit() || character == '_'
                })
        }) {
            self.report.variables.push(VariableRead {
                name: text.to_owned(),
                line_number: span.start().line,
            });
        }
    }

    fn check_expect(&mut self, attribute: &Attribute) {
        let Ok(entries) = attribute
            .parse_args_with(syn::punctuated::Punctuated::<Meta, syn::Token![,]>::parse_terminated)
        else {
            return;
        };
        let lint_names: Vec<_> = entries
            .iter()
            .filter_map(|meta| {
                if let Meta::Path(path) = meta {
                    Some(path)
                } else {
                    None
                }
            })
            .collect();
        let has_unsafe = lint_names.iter().any(|path| path.is_ident("unsafe_code"));
        if has_unsafe && !APPROVED_UNSAFE.contains(&(self.file, self.current_item.as_str())) {
            self.report(
                attribute.span(),
                "unsafe_code is not approved for this file and item",
            );
        }
        if matches!(attribute.style, AttrStyle::Inner(_))
            && !self.is_example
            && !(has_unsafe && lint_names.len() == 1)
        {
            self.report(attribute.span(), "inner expect must name only approved unsafe_code; other exceptions belong on the smallest item");
        }
    }
}

impl<'ast> Visit<'ast> for Checker<'_> {
    fn visit_item(&mut self, item: &'ast Item) {
        let ident = match item {
            Item::Const(value) => Some(&value.ident),
            Item::Enum(value) => Some(&value.ident),
            Item::Fn(value) => Some(&value.sig.ident),
            Item::Mod(value) => Some(&value.ident),
            Item::Static(value) => Some(&value.ident),
            Item::Struct(value) => Some(&value.ident),
            Item::Trait(value) => Some(&value.ident),
            Item::Type(value) => Some(&value.ident),
            Item::Union(value) => Some(&value.ident),
            Item::ExternCrate(_)
            | Item::ForeignMod(_)
            | Item::Impl(_)
            | Item::Macro(_)
            | Item::TraitAlias(_)
            | Item::Use(_)
            | Item::Verbatim(_)
            | _ => None,
        };
        if let Some(ident) = ident {
            self.check_name(ident, DeclarationKind::Binding);
        }
        let previous_item = self.current_item.clone();
        let was_test = self.is_test;
        if let Some(ident) = ident {
            self.current_item = if matches!(item, Item::Mod(_)) {
                format!("mod {ident}")
            } else if matches!(item, Item::Static(_)) {
                format!("static {ident}")
            } else {
                ident.to_string()
            };
        }
        if let Item::Mod(module) = item {
            self.is_test |= module.attrs.iter().any(is_cfg_test);
        }
        if let Item::Const(constant) = item
            && !self.is_test
            && constant.ident != "_"
        {
            self.report.constants.push(Constant {
                name: constant.ident.to_string(),
                value: span_text(self.text, constant.expr.span()).trim().to_owned(),
                line_number: constant.ident.span().start().line,
            });
        }
        visit::visit_item(self, item);
        self.current_item = previous_item;
        self.is_test = was_test;
    }

    fn visit_expr_call(&mut self, call: &'ast syn::ExprCall) {
        if let Expr::Path(function) = &*call.func
            && let Some(name) = function
                .path
                .segments
                .last()
                .map(|segment| segment.ident.to_string())
            && THEME_VALUE_CALLS.contains(&name.as_str())
            && !self.is_test
            && (matches!(name.as_str(), "black" | "white")
                || call.args.iter().any(is_nonzero_number))
        {
            let is_length = matches!(name.as_str(), "px" | "rems");
            let is_problem = match self.theme_values {
                ThemeValues::Free => false,
                ThemeValues::Colours => !is_length,
                ThemeValues::ColoursAndPixels => true,
            };
            if is_problem {
                let kind = if is_length { "length" } else { "colour" };
                self.report(
                    call.span(),
                    format!("`{name}` writes a {kind} outside the theme module"),
                );
            }
        }
        visit::visit_expr_call(self, call);
    }

    fn visit_expr_method_call(&mut self, call: &'ast syn::ExprMethodCall) {
        let is_test_file = self.file.ends_with("/tests.rs") || self.file.contains("/benches/");
        if !self.is_test && !is_test_file && is_silent_conversion(call) {
            self.report(call.span(), CONVERSION_PROBLEM);
        }
        visit::visit_expr_method_call(self, call);
    }

    fn visit_item_mod(&mut self, module: &'ast ItemMod) {
        let includes_generated_text = module
            .content
            .iter()
            .flat_map(|(_, items)| items)
            .any(|item| matches!(item, Item::Macro(call) if call.mac.path.is_ident("include")));
        for attribute in &module.attrs {
            let is_approved_allow = includes_generated_text
                && attribute.path().is_ident("allow")
                && matches!(attribute.style, AttrStyle::Outer);
            if !is_approved_allow {
                self.visit_attribute(attribute);
            }
        }
        for item in module.content.iter().flat_map(|(_, items)| items) {
            self.visit_item(item);
        }
    }

    fn visit_pat_ident(&mut self, pattern: &'ast PatIdent) {
        self.check_name(&pattern.ident, DeclarationKind::Binding);
        visit::visit_pat_ident(self, pattern);
    }

    fn visit_signature(&mut self, signature: &'ast Signature) {
        self.check_name(&signature.ident, DeclarationKind::Binding);
        visit::visit_signature(self, signature);
    }

    fn visit_variant(&mut self, variant: &'ast Variant) {
        self.check_name(&variant.ident, DeclarationKind::Variant);
        self.check_help(&variant.attrs, "value");
        visit::visit_variant(self, variant);
    }

    fn visit_field(&mut self, field: &'ast Field) {
        if field
            .attrs
            .iter()
            .any(|attribute| attribute.path().is_ident("prost"))
        {
            return;
        }
        let Some(name) = &field.ident else {
            return;
        };
        self.check_name(name, DeclarationKind::Field);
        self.check_help(&field.attrs, "arg");
        let name_text = name.to_string();
        let is_bool = matches!(&field.ty, Type::Path(path) if path.path.is_ident("bool"));
        if is_bool
            && !PREDICATE_PREFIXES
                .iter()
                .any(|prefix| name_text.starts_with(prefix))
        {
            self.report(name.span(), "bool field must be a predicate");
        }
        let docs = doc_text(&field.attrs);
        let summary = docs.trim();
        if !summary.is_empty() && is_bool && !summary.starts_with("Whether ") {
            self.report(name.span(), "bool field doc starts with Whether");
        }
        if !summary.is_empty()
            && name_text.ends_with("_count")
            && !summary.starts_with("The number of ")
        {
            self.report(name.span(), "count field doc starts with The number of");
        }
        if !summary.is_empty() && name == "source" && summary != "The error that caused it." {
            self.report(name.span(), "source field doc is The error that caused it.");
        }
        visit::visit_field(self, field);
    }

    fn visit_lit_str(&mut self, value: &'ast syn::LitStr) {
        let text = value.value();
        self.collect_variable(value.span(), &text);
        let is_rule_spelling = self.file == "crates/xtask/src/conventions_command/rust_rules.rs"
            && matches!(text.as_str(), "folder" | "folders");
        if !self.is_test && !is_rule_spelling && has_directory_word(&text) {
            self.report(
                value.span(),
                "use directory wording in documentation and output",
            );
        }
    }

    fn visit_attribute(&mut self, attribute: &'ast Attribute) {
        if attribute.path().is_ident("expect") {
            self.check_expect(attribute);
        }
        if attribute.path().is_ident("error")
            && let Ok(message) = attribute.parse_args_with(|input: syn::parse::ParseStream<'_>| {
                let message: syn::LitStr = input.parse()?;
                input.parse::<proc_macro2::TokenStream>()?;
                Ok(message)
            })
        {
            let message = message.value();
            if message.starts_with(char::is_uppercase) || message.ends_with('.') {
                self.report(
                    attribute.span(),
                    "error message is lowercase without a final period",
                );
            }
        }
        if attribute.path().is_ident("allow") {
            self.report(
                attribute.span(),
                "allow is only for a module that includes generated text",
            );
        }
        if let Meta::NameValue(meta) = &attribute.meta
            && meta.path.is_ident("doc")
            && let Expr::Lit(value) = &meta.value
            && let Lit::Str(value) = &value.lit
            && value.value().split(". ").any(|sentence| {
                sentence
                    .trim()
                    .split(|character: char| !character.is_alphanumeric() && character != '_')
                    .next()
                    == Some("Returns")
            })
        {
            self.report(attribute.span(), "doc sentence starts with Returns");
        }
        if NAMED_ATTRIBUTES
            .iter()
            .any(|name| attribute.path().is_ident(name))
        {
            let tokens = attribute
                .meta
                .require_list()
                .map_or_default(|list| list.tokens.clone());
            for (span, variable) in key_values(tokens.clone(), "env") {
                self.collect_variable(span, &variable);
            }
            let data_spellings: Vec<String> = if attribute.path().is_ident("serde") {
                DATA_SPELLING_KEYS
                    .into_iter()
                    .flat_map(|key| key_values(tokens.clone(), key))
                    .map(|(_, value)| value)
                    .collect()
            } else {
                Vec::new()
            };
            for (span, text) in string_values(tokens.clone())
                .into_iter()
                .filter(|(_, text)| !data_spellings.contains(text))
            {
                if has_directory_word(&text) {
                    self.report(span, "use directory wording in CLI help");
                }
                self.check_string_names(span, &text);
            }
            for (span, help) in key_values(tokens, "help") {
                if ["The ", "A ", "An "]
                    .iter()
                    .any(|article| help.starts_with(article))
                    || help.ends_with('.')
                {
                    self.report(span, "help text has a leading article or final period");
                }
            }
        }
        visit::visit_attribute(self, attribute);
    }
}

#[derive(Debug, Default)]
struct NonExhaustiveFinder {
    line_number: Option<usize>,
}

impl<'ast> Visit<'ast> for NonExhaustiveFinder {
    fn visit_attribute(&mut self, attribute: &'ast Attribute) {
        if attribute.path().is_ident("non_exhaustive")
            || attribute.meta.require_list().is_ok_and(|list| {
                list.path.is_ident("cfg_attr") && names_non_exhaustive(list.tokens.clone())
            })
        {
            self.line_number
                .get_or_insert_with(|| attribute.span().start().line);
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct DocState {
    is_documentable: bool,
    is_schema: bool,
    scope: DocScope,
}

#[derive(Debug)]
struct DocChecker {
    state: DocState,
    problems: Vec<RuleProblem>,
}

impl DocChecker {
    fn enter(&mut self, state: DocState) -> DocState {
        std::mem::replace(&mut self.state, state)
    }

    fn admits(&self, visibility: Option<&Visibility>) -> bool {
        match self.state.scope {
            DocScope::Hidden => false,
            DocScope::PublicItems => matches!(visibility, Some(Visibility::Public(_))),
            DocScope::Members => true,
        }
    }

    fn check_doc(&mut self, attribute: &Attribute) {
        let Meta::NameValue(meta) = &attribute.meta else {
            return;
        };
        if !meta.path.is_ident("doc") {
            return;
        }
        let reason = if self.state.is_schema {
            SCHEMA_DOC_PROBLEM
        } else if !self.state.is_documentable {
            DOC_PLACE_PROBLEM
        } else if let Expr::Lit(value) = &meta.value
            && let Lit::Str(value) = &value.lit
            && names_a_page_or_a_date(&value.value())
        {
            DOC_TEXT_PROBLEM
        } else {
            return;
        };
        self.problems.push(RuleProblem {
            line_number: attribute.span().start().line,
            reason: reason.to_owned(),
        });
    }
}

impl<'ast> Visit<'ast> for DocChecker {
    fn visit_item(&mut self, item: &'ast Item) {
        let (attributes, visibility) = attributes_and_visibility(item);
        let is_command_line = attributes
            .iter()
            .any(|attribute| derives_one_of(attribute, &CLAP_DERIVES));
        let is_exported_macro = matches!(item, Item::Macro(_))
            && attributes
                .iter()
                .any(|attribute| attribute.path().is_ident("macro_export"));
        let is_public = self.state.scope == DocScope::PublicItems && is_exported_macro
            || self.admits(visibility);
        let is_documentable = is_command_line || is_public;
        let scope = if attributes.iter().any(is_cfg_test) {
            DocScope::Hidden
        } else if matches!(item, Item::Mod(_) | Item::ForeignMod(_))
            || matches!(item, Item::Impl(implementation) if implementation.trait_.is_none())
        {
            self.state.scope
        } else if is_command_line
            || is_documentable && matches!(item, Item::Enum(_) | Item::Trait(_))
        {
            DocScope::Members
        } else if is_documentable && matches!(item, Item::Struct(_) | Item::Union(_)) {
            DocScope::PublicItems
        } else {
            DocScope::Hidden
        };
        let previous = self.enter(DocState {
            is_documentable,
            is_schema: attributes
                .iter()
                .any(|attribute| derives_one_of(attribute, &[SCHEMA_DERIVE])),
            scope,
        });
        visit::visit_item(self, item);
        self.state = previous;
    }

    fn visit_block(&mut self, block: &'ast syn::Block) {
        let previous = self.enter(DocState {
            is_documentable: false,
            is_schema: false,
            scope: DocScope::Hidden,
        });
        visit::visit_block(self, block);
        self.state = previous;
    }

    fn visit_variant(&mut self, variant: &'ast Variant) {
        let previous = self.enter(DocState {
            is_documentable: self.state.scope == DocScope::Members,
            ..self.state
        });
        visit::visit_variant(self, variant);
        self.state = previous;
    }

    fn visit_field(&mut self, field: &'ast Field) {
        let previous = self.enter(DocState {
            is_documentable: self.admits(Some(&field.vis)),
            scope: DocScope::Hidden,
            ..self.state
        });
        visit::visit_field(self, field);
        self.state = previous;
    }

    fn visit_impl_item(&mut self, item: &'ast ImplItem) {
        let visibility = match item {
            ImplItem::Const(value) => Some(&value.vis),
            ImplItem::Fn(value) => Some(&value.vis),
            ImplItem::Type(value) => Some(&value.vis),
            ImplItem::Macro(_) | ImplItem::Verbatim(_) | _ => None,
        };
        let previous = self.enter(DocState {
            is_documentable: self.admits(visibility),
            scope: DocScope::Hidden,
            ..self.state
        });
        visit::visit_impl_item(self, item);
        self.state = previous;
    }

    fn visit_trait_item(&mut self, item: &'ast syn::TraitItem) {
        let previous = self.enter(DocState {
            is_documentable: self.state.scope == DocScope::Members,
            scope: DocScope::Hidden,
            ..self.state
        });
        visit::visit_trait_item(self, item);
        self.state = previous;
    }

    fn visit_attribute(&mut self, attribute: &'ast Attribute) {
        let previous = self.enter(DocState {
            is_documentable: self.state.is_documentable
                && matches!(attribute.style, AttrStyle::Outer),
            ..self.state
        });
        self.check_doc(attribute);
        self.state = previous;
    }
}

pub(super) fn rust_report(syntax: &syn::File, text: &str, file: &str) -> RustReport {
    let file = file.replace('\\', "/");
    let theme_values = if !file.starts_with("crates/app/src/")
        || file.starts_with(THEME_MODULE)
        || file.ends_with("/tests.rs")
    {
        ThemeValues::Free
    } else if THEME_VALUE_EXCEPTIONS
        .iter()
        .any(|(module, _)| file == *module)
    {
        ThemeValues::Colours
    } else {
        ThemeValues::ColoursAndPixels
    };
    let mut checker = Checker {
        text,
        file: &file,
        current_item: "<module>".to_owned(),
        is_inspect_cli: file == "crates/inspect/src/subcommand.rs",
        is_example: file.contains("/examples/"),
        is_test: file.contains("/tests/"),
        theme_values,
        report: RustReport::default(),
    };
    checker.visit_file(syntax);
    checker.report
}

pub(super) fn non_exhaustive_line(syntax: &syn::File) -> Option<usize> {
    let mut finder = NonExhaustiveFinder::default();
    finder.visit_file(syntax);
    finder.line_number
}

pub(super) fn comment_problems(syntax: &syn::File, text: &str, kind: CodeKind) -> Vec<RuleProblem> {
    let mut checker = DocChecker {
        state: DocState {
            is_documentable: kind == CodeKind::LibraryRoot,
            is_schema: false,
            scope: if kind == CodeKind::Other {
                DocScope::Hidden
            } else {
                DocScope::PublicItems
            },
        },
        problems: comments(text)
            .into_iter()
            .map(|comment| RuleProblem {
                line_number: comment.line_number,
                reason: COMMENT_PROBLEM.to_owned(),
            })
            .collect(),
    };
    for attribute in &syntax.attrs {
        checker.check_doc(attribute);
    }
    checker.state.is_documentable = false;
    for item in &syntax.items {
        checker.visit_item(item);
    }
    checker.problems.sort_by_key(|problem| problem.line_number);
    checker.problems
}

fn is_cfg_test(attribute: &Attribute) -> bool {
    attribute.path().is_ident("cfg")
        && attribute
            .parse_args::<syn::Ident>()
            .is_ok_and(|name| name == "test")
}

fn attributes_and_visibility(item: &Item) -> (&[Attribute], Option<&Visibility>) {
    match item {
        Item::Const(value) => (&value.attrs, Some(&value.vis)),
        Item::Enum(value) => (&value.attrs, Some(&value.vis)),
        Item::ExternCrate(value) => (&value.attrs, Some(&value.vis)),
        Item::Fn(value) => (&value.attrs, Some(&value.vis)),
        Item::ForeignMod(value) => (&value.attrs, None),
        Item::Impl(value) => (&value.attrs, None),
        Item::Macro(value) => (&value.attrs, None),
        Item::Mod(value) => (&value.attrs, Some(&value.vis)),
        Item::Static(value) => (&value.attrs, Some(&value.vis)),
        Item::Struct(value) => (&value.attrs, Some(&value.vis)),
        Item::Trait(value) => (&value.attrs, Some(&value.vis)),
        Item::TraitAlias(value) => (&value.attrs, Some(&value.vis)),
        Item::Type(value) => (&value.attrs, Some(&value.vis)),
        Item::Union(value) => (&value.attrs, Some(&value.vis)),
        Item::Use(value) => (&value.attrs, Some(&value.vis)),
        Item::Verbatim(_) | _ => (&[], None),
    }
}

fn names_non_exhaustive(tokens: proc_macro2::TokenStream) -> bool {
    tokens.into_iter().any(|token| match token {
        TokenTree::Ident(name) => name == "non_exhaustive",
        TokenTree::Group(group) => names_non_exhaustive(group.stream()),
        TokenTree::Punct(_) | TokenTree::Literal(_) => false,
    })
}

fn is_nonzero_number(expression: &Expr) -> bool {
    if let Expr::Unary(negation) = expression {
        return is_nonzero_number(&negation.expr);
    }
    let Expr::Lit(literal) = expression else {
        return false;
    };
    if let Lit::Int(value) = &literal.lit {
        value.base10_digits().chars().any(|digit| digit != '0')
    } else if let Lit::Float(value) = &literal.lit {
        value
            .base10_digits()
            .chars()
            .any(|digit| ('1'..='9').contains(&digit))
    } else {
        false
    }
}

fn is_silent_conversion(call: &syn::ExprMethodCall) -> bool {
    let is_fallback = call.method == "unwrap_or"
        || call.method == "unwrap_or_default"
        || call.method == "unwrap_or_else"
            && call.args.first().is_some_and(|argument| {
                matches!(argument, Expr::Closure(closure)
                    if closure.inputs.iter().all(|input| matches!(input, syn::Pat::Wild(_))))
            });
    let mut receiver = &*call.receiver;
    while let Expr::MethodCall(inner) = receiver
        && inner.method == "ok"
    {
        receiver = &inner.receiver;
    }
    let is_conversion = if let Expr::Call(conversion) = receiver
        && let Expr::Path(function) = &*conversion.func
    {
        function
            .path
            .segments
            .last()
            .is_some_and(|segment| segment.ident == "try_from")
    } else {
        matches!(receiver, Expr::MethodCall(conversion) if conversion.method == "try_into")
    };
    is_fallback && is_conversion
}

fn replacement_name(name: &str, kind: DeclarationKind) -> Option<&'static str> {
    Some(match name {
        _ if name.starts_with("number_of_") || name.starts_with("n_") => "`<noun>_count`",
        _ if name.starts_with("maximum_") => "`max_<plural>`",
        _ if name.starts_with("MAXIMUM_") || name.ends_with("_LENGTH") => "`MAX_<noun>`",
        _ if name.starts_with("MINIMUM_") => "`MIN_<noun>`",
        "length_bytes" | "count_bytes" => "`size_bytes`",
        "count_bits" | "bit_count" => "`size_bits`",
        "array_length" => "`element_count`",
        "time_seconds" => "`<what>_seconds`",
        "offset_bits" | "target_bits" => "`position_bits`",
        "WORD_SIZE_BYTES" => "`POINTER_SIZE_BYTES` or `TABLE_WORD_SIZE_BYTES`",
        "present_word_index" => "`presence_word_index`",
        "frame_kind" => "`command_kind`",
        "Events" => "`EventReader`",
        "from_messages" => "`from_message_reader`",
        "from_tables" => "`from_string_table_reader`",
        "game_tick" if kind == DeclarationKind::Field => "`tick`",
        "first_game_tick" => "`first_tick`",
        "ReplayAudit" => "`AuditReader`",
        "VarType" => "`FieldType`",
        "var_type" => "`field_type`",
        "var_name" => "`field_name`",
        "changed_paths" => "`paths`",
        "ValueCounts" => "`StorageCounts`",
        "value_counts" => "`storage_counts`",
        "element_value_counts" => "`stride`",
        "DynamicArray" => "`vector`",
        "host_name" => "`server_name`",
        "PlayerSouls" => "`PlayerNetWorth`",
        "TeamSouls" => "`TeamNetWorth`",
        "MapHealth" => "`Health`",
        "HeroState" => "`PawnState`",
        "Series" => "`StepHistory`",
        "Error" => "a specific error type",
        "TooLarge" | "TooMany" | "TooDeep" => "`LimitExceeded`",
        "apply_theme" => "`theme::install`",
        "CARD_BORDER_WIDTH" | "TEAM_DIVIDER_WIDTH" | "PLOT_BORDER" => "`theme::border::HAIRLINE`",
        "TeamPalette" => "`TeamColors`",
        "MatchTimeline" => "`PreparedReplay`",
        "LoadedReplay" => "`OpenedReplay`",
        "PlayerBadge" => "`HeroBubble`",
        "tab_bar" => "`page_tabs`",
        "replay_mark" => "`game_logo`",
        _ => return None,
    })
}

fn has_directory_word(text: &str) -> bool {
    text.split(|character: char| !character.is_alphanumeric() && character != '_')
        .any(|word| word.eq_ignore_ascii_case("folder") || word.eq_ignore_ascii_case("folders"))
}

fn names_a_page_or_a_date(text: &str) -> bool {
    text.contains("/wiki/")
        || text.contains(".md")
        || text.as_bytes().windows(10).any(|window| {
            window.iter().enumerate().all(|(index, byte)| {
                if index == 4 || index == 7 {
                    *byte == b'-'
                } else {
                    byte.is_ascii_digit()
                }
            })
        })
}

fn derives_one_of(attribute: &Attribute, names: &[&str]) -> bool {
    attribute.path().is_ident("derive")
        && attribute.meta.require_list().is_ok_and(|list| {
            list.tokens.clone().into_iter().any(|token| {
                matches!(&token, TokenTree::Ident(name) if names.iter().any(|derive| name == derive))
            })
        })
}

fn doc_text(attributes: &[Attribute]) -> String {
    attributes
        .iter()
        .filter_map(|attribute| {
            if let Meta::NameValue(meta) = &attribute.meta
                && meta.path.is_ident("doc")
                && let Expr::Lit(value) = &meta.value
                && let Lit::Str(value) = &value.lit
            {
                Some(value.value())
            } else {
                None
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn span_text(text: &str, span: Span) -> &str {
    text.get(span.byte_range()).unwrap_or_default()
}

fn string_values(tokens: proc_macro2::TokenStream) -> Vec<(Span, String)> {
    tokens
        .into_iter()
        .flat_map(|token| match token {
            TokenTree::Literal(literal) => syn::parse_str::<syn::LitStr>(&literal.to_string())
                .map(|value| (literal.span(), value.value()))
                .into_iter()
                .collect(),
            TokenTree::Group(group) => string_values(group.stream()),
            TokenTree::Ident(_) | TokenTree::Punct(_) => Vec::new(),
        })
        .collect()
}

fn key_values(tokens: proc_macro2::TokenStream, key: &str) -> Vec<(Span, String)> {
    let tokens: Vec<_> = tokens.into_iter().collect();
    tokens
        .windows(3)
        .filter_map(|window| {
            if let [
                TokenTree::Ident(name),
                TokenTree::Punct(equals),
                TokenTree::Literal(value),
            ] = window
                && name == key
                && equals.as_char() == '='
                && let Ok(value) = syn::parse_str::<syn::LitStr>(&value.to_string())
            {
                Some((name.span(), value.value()))
            } else {
                None
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use soular_test_support::TestResult;

    use super::*;

    fn report(text: &str, file: &str) -> RustReport {
        let syntax = syn::parse_file(text).expect("the fixture is Rust");
        rust_report(&syntax, text, file)
    }

    fn lines(report: &RustReport) -> Vec<usize> {
        report
            .problems
            .iter()
            .map(|problem| problem.line_number)
            .collect()
    }

    fn comment_lines(lines: &[&str], kind: CodeKind) -> Vec<usize> {
        let text = lines.join("\n");
        let syntax = syn::parse_file(&text).expect("the fixture is Rust");
        comment_problems(&syntax, &text, kind)
            .iter()
            .map(|problem| problem.line_number)
            .collect()
    }

    #[test]
    fn every_comment_and_every_doc_outside_the_public_api_is_a_problem() {
        let text = [
            "// A line comment.",
            "fn read() {} // A trailing comment.",
            "/* A block comment. */",
            "/// A private item.",
            "fn private() {}",
            "/// A crate item.",
            "pub(crate) fn shared() {}",
            "/// A parent's item.",
            "pub(super) struct Inner;",
            "pub mod inner {",
            "    //! A submodule.",
            "}",
            "/// A page, README.md.",
            "pub fn linked() {}",
            "/// Measured 2026-11-28.",
            "pub fn dated() {}",
            "#[doc = \"A private item.\"]",
            "fn attributed() {}",
            "/// More at https://example.com/wiki/Guide.",
            "pub fn guide() {}",
        ];
        assert_eq!(
            comment_lines(&text, CodeKind::LibraryRoot),
            [1, 2, 3, 4, 6, 8, 11, 13, 15, 17, 19]
        );
        assert_eq!(
            comment_lines(&["//! A module.", "pub fn read() {}"], CodeKind::Library),
            [1]
        );
        assert_eq!(
            comment_lines(&["/// Reads.", "pub fn read() {}"], CodeKind::Other),
            [1]
        );
    }

    #[test]
    fn a_json_schema_type_takes_its_descriptions_from_attributes() {
        let lines = [
            "/// An output.",
            "#[derive(schemars::JsonSchema)]",
            "pub enum Output {",
            "    /// A frame.",
            "    Frame {",
            "        /// The tick.",
            "        tick: u32,",
            "    },",
            "    #[schemars(description = \"A message\")]",
            "    Message,",
            "}",
            "/// A plan.",
            "pub struct Plan;",
        ];
        assert_eq!(comment_lines(&lines, CodeKind::Library), [1, 4, 6]);
    }

    #[test]
    fn the_public_api_of_a_library_keeps_its_usage_docs() {
        let text = [
            "//! The crate.",
            "/// Reads the next frame.",
            "pub fn read() {}",
            "/// A frame.",
            "pub struct Frame {",
            "    /// The tick of the frame.",
            "    pub tick: u32,",
            "    /// Hidden.",
            "    size: u32,",
            "}",
            "/// A kind.",
            "pub enum Kind {",
            "    /// One value.",
            "    One {",
            "        /// The value.",
            "        value: u32,",
            "    },",
            "}",
            "impl Frame {",
            "    /// Opens a frame.",
            "    pub fn open() {}",
            "    /// Closes a frame.",
            "    fn close() {}",
            "}",
            "impl Default for Frame {",
            "    /// Makes a frame.",
            "    fn default() -> Self { Self { tick: 0, size: 0 } }",
            "}",
            "/// Reads.",
            "pub trait Read {",
            "    /// Reads a value.",
            "    fn read();",
            "}",
            "/// Selects a view set.",
            "#[macro_export]",
            "macro_rules! select { () => {} }",
            "const LINE: &str = \"// data\";",
            "const RAW: &str = r#\"/// data\"#;",
            "#[cfg(test)]",
            "mod tests {",
            "    /// A helper.",
            "    pub fn helper() {}",
            "}",
        ];
        assert_eq!(comment_lines(&text, CodeKind::LibraryRoot), [8, 22, 26, 41]);
    }

    #[test]
    fn a_binary_keeps_only_the_doc_comments_clap_reads_as_help() {
        let text = [
            "/// Reads replays.",
            "#[derive(Parser)]",
            "struct Arguments {",
            "    /// The replay to read.",
            "    replay: PathBuf,",
            "}",
            "#[derive(clap::Subcommand)]",
            "enum Command {",
            "    /// Lists the corpus.",
            "    List {",
            "        /// The number of rows.",
            "        count: u32,",
            "    },",
            "}",
            "/// Reads.",
            "pub(crate) fn read() {}",
        ];
        assert_eq!(comment_lines(&text, CodeKind::Other), [15]);
    }

    #[test]
    fn error_messages_are_lowercase_without_a_final_period() {
        let text = "enum ReadError {\n#[error(\"Bad input\")]\nCapital,\n#[error(\"bad input.\")]\nPeriod,\n#[error(\"bad input at tick {tick}\")]\nPlain { tick: u32 },\n#[error(transparent)]\nInner(Inner),\n}";
        assert_eq!(lines(&report(text, "crates/a/src/lib.rs")), [2, 4]);
    }

    #[test]
    fn every_argument_and_value_has_help() {
        let text = "struct Arguments {\n#[arg(long)]\nbare: u32,\n/// The rows to read.\n#[arg(long)]\ndocumented: u32,\n#[arg(long, help = \"Rows to read\")]\nhelped: u32,\n#[command(flatten)]\nshared: Shared,\n}\nenum View {\n#[value(name = \"all\")]\nAll,\n#[value(help = \"Only the first\")]\nFirst,\n}";
        assert_eq!(lines(&report(text, "crates/a/src/lib.rs")), [2, 13]);
    }

    #[test]
    fn variables_named_by_a_literal_or_by_clap_are_collected() {
        let text = "const DEMOS: &str = \"SOULAR_DEMOS_DIRECTORY\";\nconst PREFIX: &str = \"SOULAR_\";\nconst TEXT: &str = \"set SOULAR_JOBS\";\nstruct Arguments {\n#[arg(long, env = \"SOULAR_GAME_ROOT\", help = \"Tool\")]\ntool: u32,\n}";
        let variables: Vec<_> = report(text, "crates/a/src/lib.rs")
            .variables
            .into_iter()
            .map(|variable| (variable.name, variable.line_number))
            .collect();
        assert_eq!(
            variables,
            [
                ("SOULAR_DEMOS_DIRECTORY".to_owned(), 1),
                ("SOULAR_GAME_ROOT".to_owned(), 5)
            ]
        );
    }

    #[test]
    fn declarations_are_checked_but_strings_accesses_and_prost_fields_are_data() {
        let report = report(
            "struct State { frame_kind: u32, } struct Foreign { #[prost(uint32)] frame_kind: u32 }\nfn read() { let frame_kind = 1; let text = \"let frame_kind = 2;\"; value.frame_kind; }",
            "crates/a/src/lib.rs",
        );
        assert_eq!(report.problems.len(), 2);
        assert!(
            report
                .problems
                .iter()
                .all(|problem| problem.line_number <= 2)
        );
    }

    #[test]
    fn fields_help_and_expect_attributes_have_exact_rules() {
        let report = report(
            "#![expect(dead_code)]\nstruct State {\n/// Visible.\nvisible: bool,\n/// Count.\nrow_count: usize,\n/// Why.\nsource: Error,\n}\n#[arg(help = \"The rows.\")] struct Arguments;",
            "crates/a/src/lib.rs",
        );
        assert_eq!(report.problems.len(), 6);
    }

    #[test]
    fn every_documented_count_field_starts_with_the_number_of() {
        let report = report(
            "struct Modifier {\n/// The most stacks.\nmax_stack_count: i32,\n}",
            "crates/a/src/lib.rs",
        );
        assert_eq!(report.problems.len(), 1);
    }

    #[test]
    fn constants_in_tests_and_string_templates_are_not_collected() -> TestResult {
        let report = report(
            "const LIMIT: usize = 1;\nconst TEMPLATE: &str = r#\"const LIMIT: usize = 2;\"#;\n#[cfg(test)] mod tests { const LIMIT: usize = 3; }",
            "crates/a/src/lib.rs",
        );
        assert_eq!(report.problems, []);
        assert_eq!(report.constants.len(), 2);
        assert_eq!(
            report.constants.first().ok_or("missing constant")?.value,
            "1"
        );
        Ok(())
    }

    #[test]
    fn allow_is_approved_only_above_a_module_that_includes_generated_text() {
        let source = "#![allow(dead_code)]
#[allow(dead_code)] mod generated { include!(\"views.rs\"); }
#[allow(dead_code)] mod written {}
#[allow(dead_code)] fn read() { #[allow(unused)] let value = 1; }
mod inner { #![allow(dead_code)] include!(\"sets.rs\"); }";
        let lines: Vec<_> = report(source, "crates/a/src/lib.rs")
            .problems
            .iter()
            .map(|problem| problem.line_number)
            .collect();
        assert_eq!(lines, [1, 3, 4, 4, 5]);
    }

    #[test]
    fn only_the_named_unsafe_item_and_example_inner_expects_are_approved() {
        let source = "#[expect(unsafe_code)] mod exports {}\n#[expect(unsafe_code)] fn other() {}";
        assert_eq!(lines(&report(source, "crates/steam-stub/src/lib.rs")), [2]);
        assert_eq!(lines(&report(source, "crates/a/src/lib.rs")), [1, 2]);
        assert_eq!(
            lines(&report(
                "#[expect(unsafe_code)] fn exports() {}",
                "crates/steam-stub/src/lib.rs"
            )),
            [1]
        );
        assert_eq!(
            report("#![expect(dead_code)]", "crates/a/examples/read.rs").problems,
            []
        );
        assert_eq!(
            report("#![expect(unsafe_code)]", "crates/a/examples/read.rs")
                .problems
                .len(),
            1
        );
    }
    #[test]
    fn replaced_names_in_cli_and_serde_attribute_strings_are_problems() {
        let text = [
            "#[derive(clap::Args)]",
            "struct Arguments {",
            "    #[arg(long = \"number-of-frames\", help = \"Frames to read\")]",
            "    frame_count: usize,",
            "    #[arg(long = \"frames\", help = \"Read at most MAXIMUM_FRAMES frames\")]",
            "    max_frames: usize,",
            "}",
            "#[derive(serde::Serialize)]",
            "#[serde(tag = \"number_of_kinds\")]",
            "enum Output {",
            "    #[serde(rename = \"number_of_frames\")]",
            "    Frames,",
            "}",
        ]
        .join("\n");
        assert_eq!(lines(&report(&text, "crates/a/src/lib.rs")), [3, 5, 9]);
    }

    #[test]
    fn field_only_names_and_cli_variants_keep_their_meanings() {
        let text = "struct State { game_tick: u32 } fn read() { let game_tick = 1; } enum Subcommand { Events } struct Events;";
        assert_eq!(
            report(text, "crates/inspect/src/subcommand.rs")
                .problems
                .len(),
            2
        );
    }

    #[test]
    fn directory_wording_is_checked_in_output_but_test_fixtures_can_quote_bad_input() {
        let text = "const HELP: &str = \"Choose a folder\"; #[cfg(test)] mod tests { const INPUT: &str = \"a folder\"; }";
        assert_eq!(report(text, "crates/a/src/lib.rs").problems.len(), 1);
        assert_eq!(
            report("/// A folder.\npub fn read() {}", "crates/a/src/lib.rs")
                .problems
                .len(),
            1
        );
        assert_eq!(
            report(
                "#[arg(help = \"folder\")] struct Arguments;",
                "crates/a/src/lib.rs"
            )
            .problems
            .len(),
            1
        );
    }
    #[test]
    fn a_returns_doc_line_and_a_non_cli_events_type_are_rejected() {
        assert_eq!(
            report(
                "/// Returns\n/// The next value.\nfn read() {}",
                "crates/a/src/lib.rs"
            )
            .problems
            .len(),
            1
        );
        assert_eq!(
            report("enum Subcommand { Events }", "crates/a/src/lib.rs")
                .problems
                .len(),
            1
        );
    }

    #[test]
    fn constant_spans_preserve_unicode_values() -> TestResult {
        let report = report("const TITLE: &str = \"é\";", "crates/a/src/lib.rs");
        assert_eq!(
            report.constants.first().ok_or("missing constant")?.value,
            "\"é\""
        );
        Ok(())
    }

    #[test]
    fn app_views_read_colours_and_lengths_from_the_theme() {
        let text = "fn view() {\nlet gap = px(4.);\nlet none = px(0.);\nlet measured = px(width);\nlet lane = rgb(u32::from_be_bytes(bytes));\nlet tint = rgb(0x0080_c184);\nlet label = white();\nlet width = rems(35.);\nrow.px(gap);\n}\n#[cfg(test)] mod tests { fn check() { let edge = px(13.); } }";
        let lines = |file| {
            report(text, file)
                .problems
                .iter()
                .map(|problem| problem.line_number)
                .collect::<Vec<_>>()
        };
        assert_eq!(lines("crates/app/src/replay/scoreboard.rs"), [2, 6, 7, 8]);
        assert_eq!(lines(THEME_VALUE_EXCEPTIONS[0].0), [6, 7]);
        for file in [
            "crates/app/src/theme/size.rs",
            "crates/app/src/replay/tests.rs",
            "crates/inspect/src/main.rs",
        ] {
            assert!(lines(file).is_empty(), "{file}");
        }
    }

    #[test]
    fn a_failed_integer_conversion_is_never_replaced_by_a_silent_value() {
        let text = "fn convert() {\nlet a = u32::try_from(position).unwrap_or(u32::MAX);\nlet b = u8::try_from(value).unwrap_or_default();\nlet c = u16::try_from(count)\n    .ok()\n    .unwrap_or(0);\nlet d: u32 = position.try_into().unwrap_or_default();\nlet e = u8::try_from(code).unwrap_or_else(|_| FALLBACK);\nlet f = u32::try_from(position).ok().map(Self);\nlet g = u32::try_from(position).map_err(Error::from)?;\nlet h = u32::try_from(position).unwrap_or_else(|error| fallback(error));\nlet i = text.parse::<u32>().unwrap_or_default();\n}\n#[cfg(test)] mod tests { fn check() { let j = u32::try_from(k).unwrap_or(0); } }";
        let lines = |file| lines(&report(text, file));
        assert_eq!(lines("crates/ids/src/table.rs"), [2, 3, 4, 7, 8]);
        for file in [
            "crates/ids/src/tests.rs",
            "crates/ids/tests/ids/table.rs",
            "crates/schemas/benches/reads.rs",
        ] {
            assert!(lines(file).is_empty(), "{file}");
        }
    }
}
