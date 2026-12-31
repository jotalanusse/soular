use std::collections::BTreeSet;

const MAX_ITEM_START_CHARACTERS: usize = 60;
const STD_CRATES: [&str; 3] = ["std", "core", "alloc"];
const LOCAL_PATH_ROOTS: [&str; 3] = ["crate", "super", "self"];
const WORKSPACE_CRATE_PREFIX: &str = "soular_";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct OrderProblem {
    pub(super) line_number: usize,
    pub(super) reason: &'static str,
    pub(super) item_start: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Comment {
    pub(super) line_number: usize,
    pub(super) has_code_before: bool,
    pub(super) text: String,
}

#[derive(Debug)]
struct ScannedSource {
    top_level: Vec<bool>,
    comments: Vec<Comment>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Docs,
    Module,
    Use,
    PublicUse,
    Constant,
    Type,
    Function,
    Tests,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Visibility {
    Public,
    Restricted,
    Private,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum UseGroup {
    Std,
    External,
    Workspace,
    Local,
    Submodule,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Item {
    Docs,
    Module {
        name: String,
        is_tests: bool,
    },
    Use {
        root: String,
    },
    PublicUse,
    Constant,
    Type {
        visibility: Visibility,
        name: String,
    },
    Impl {
        type_name: String,
        is_trait: bool,
    },
    Function {
        visibility: Visibility,
    },
    Macro,
}

impl Item {
    fn kind(&self) -> Kind {
        match self {
            Self::Docs | Self::Macro => Kind::Docs,
            Self::Module { is_tests: true, .. } => Kind::Tests,
            Self::Module {
                is_tests: false, ..
            } => Kind::Module,
            Self::Use { .. } => Kind::Use,
            Self::PublicUse => Kind::PublicUse,
            Self::Constant => Kind::Constant,
            Self::Type { .. } | Self::Impl { .. } => Kind::Type,
            Self::Function { .. } => Kind::Function,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LexState {
    Code,
    LineComment,
    BlockComment { depth: usize },
    String,
    RawString { hash_count: usize },
}

pub(super) fn order_problems(text: &str) -> Vec<OrderProblem> {
    let items = top_level_items(text);
    let submodules: BTreeSet<&str> = items
        .iter()
        .filter_map(|(_, item, _)| {
            if let Item::Module { name, .. } = item {
                Some(name.as_str())
            } else {
                None
            }
        })
        .collect();
    let declared_types: BTreeSet<&str> = items
        .iter()
        .filter_map(|(_, item, _)| {
            if let Item::Type { name, .. } = item {
                Some(name.as_str())
            } else {
                None
            }
        })
        .collect();
    let mut problems = Vec::new();
    let mut latest_kind = Kind::Docs;
    let mut latest_use_group = UseGroup::Std;
    let mut latest_type_visibility = Visibility::Public;
    let mut latest_function_visibility = Visibility::Public;
    let mut current_type: Option<&str> = None;
    let mut seen_types = BTreeSet::new();
    let mut types_with_trait_impls = BTreeSet::new();
    for (line_number, item, line) in &items {
        let mut report = |reason| {
            problems.push(OrderProblem {
                line_number: *line_number,
                reason,
                item_start: line.chars().take(MAX_ITEM_START_CHARACTERS).collect(),
            });
        };
        if matches!(item, Item::Macro) {
            continue;
        }
        let kind = item.kind();
        if kind < latest_kind {
            report("comes after an item of a later kind");
        }
        latest_kind = latest_kind.max(kind);
        match item {
            Item::Use { root } => {
                let group = use_group(root, &submodules);
                if group < latest_use_group {
                    report("is in an earlier `use` group than the `use` before it");
                }
                latest_use_group = latest_use_group.max(group);
            }
            Item::Type { visibility, name } => {
                if *visibility < latest_type_visibility {
                    report("is more visible than a type before it");
                }
                latest_type_visibility = latest_type_visibility.max(*visibility);
                current_type = Some(name);
                seen_types.insert(name.as_str());
            }
            Item::Impl {
                type_name,
                is_trait,
            } => {
                if *is_trait {
                    types_with_trait_impls.insert(type_name.as_str());
                } else if types_with_trait_impls.contains(type_name.as_str()) {
                    report("is an inherent impl after a trait impl of its type");
                }
                let is_away = declared_types.contains(type_name.as_str())
                    && current_type != Some(type_name.as_str());
                if is_away && seen_types.contains(type_name.as_str()) {
                    report("is not right after its type");
                } else if is_away {
                    report("comes before its type");
                }
            }
            Item::Function { visibility } => {
                if *visibility < latest_function_visibility {
                    report("is more visible than a function before it");
                }
                latest_function_visibility = latest_function_visibility.max(*visibility);
            }
            Item::Docs | Item::Module { .. } | Item::PublicUse | Item::Constant | Item::Macro => {}
        }
    }
    problems
}

pub(super) fn error_file_problems(text: &str) -> Vec<OrderProblem> {
    top_level_items(text)
        .into_iter()
        .find(|(_, item, _)| matches!(item, Item::Type { .. }))
        .filter(|(_, item, _)| !matches!(item, Item::Type { name, .. } if name.ends_with("Error")))
        .map(|(line_number, _, line)| OrderProblem {
            line_number,
            reason: "opens an error file, which the crate's main error opens",
            item_start: line.chars().take(MAX_ITEM_START_CHARACTERS).collect(),
        })
        .into_iter()
        .collect()
}

pub(super) fn comments(text: &str) -> Vec<Comment> {
    scan_source(text).comments
}

fn top_level_items(text: &str) -> Vec<(usize, Item, &str)> {
    let mut items = Vec::new();
    let mut is_test_attribute_pending = false;
    let top_level_lines = scan_source(text).top_level;
    let lines: Vec<&str> = text.lines().collect();
    for ((line_index, line), is_top_level) in text.lines().enumerate().zip(top_level_lines) {
        if !is_top_level {
            continue;
        }
        if line.starts_with("//!") {
            items.push((line_index + 1, Item::Docs, line));
        } else if line.starts_with("#[cfg(test)]") {
            is_test_attribute_pending = true;
        } else if starts_an_item(line) {
            if let Some(mut item) = classify(line, &lines[line_index + 1..]) {
                if let Item::Module { is_tests, .. } = &mut item {
                    *is_tests &= is_test_attribute_pending;
                }
                items.push((line_index + 1, item, line));
            }
            is_test_attribute_pending = false;
        }
    }
    items
}

fn scan_source(text: &str) -> ScannedSource {
    let characters: Vec<char> = text.chars().collect();
    let mut starts = vec![true];
    let mut comments = Vec::new();
    let mut state = LexState::Code;
    let mut brace_depth: i64 = 0;
    let mut index = 0;
    while let Some(&character) = characters.get(index) {
        let first_index = index;
        let next = characters.get(index + 1).copied();
        index += 1;
        match state {
            LexState::Code => match character {
                '/' if next == Some('/') => {
                    if let Some(comment) = read_comment(&characters, index - 1, starts.len()) {
                        comments.push(comment);
                    }
                    state = LexState::LineComment;
                }
                '/' if next == Some('*') => {
                    if let Some(comment) = read_comment(&characters, index - 1, starts.len()) {
                        comments.push(comment);
                    }
                    state = LexState::BlockComment { depth: 1 };
                    index += 1;
                }
                '"' => state = LexState::String,
                'r' if is_raw_string_prefix(&characters, index - 1) => {
                    let hash_count = characters[index..]
                        .iter()
                        .take_while(|character| **character == '#')
                        .count();
                    if characters.get(index + hash_count) == Some(&'"') {
                        state = LexState::RawString { hash_count };
                        index += hash_count + 1;
                    }
                }
                '\'' => index += char_literal_length(&characters[index..]),
                '{' => brace_depth += 1,
                '}' => brace_depth -= 1,
                _ => {}
            },
            LexState::LineComment => {
                if character == '\n' {
                    state = LexState::Code;
                }
            }
            LexState::BlockComment { depth } => match (character, next) {
                ('*', Some('/')) => {
                    index += 1;
                    state = if depth == 1 {
                        LexState::Code
                    } else {
                        LexState::BlockComment { depth: depth - 1 }
                    };
                }
                ('/', Some('*')) => {
                    index += 1;
                    state = LexState::BlockComment { depth: depth + 1 };
                }
                _ => {}
            },
            LexState::String => match character {
                '\\' => index += 1,
                '"' => state = LexState::Code,
                _ => {}
            },
            LexState::RawString { hash_count } => {
                let closes = character == '"'
                    && characters[index..]
                        .iter()
                        .take(hash_count)
                        .filter(|character| **character == '#')
                        .count()
                        == hash_count;
                if closes {
                    index += hash_count;
                    state = LexState::Code;
                }
            }
        }
        for _ in characters[first_index..index.min(characters.len())]
            .iter()
            .filter(|character| **character == '\n')
        {
            starts.push(brace_depth == 0 && state == LexState::Code);
        }
    }
    ScannedSource {
        top_level: starts,
        comments,
    }
}

fn read_comment(characters: &[char], index: usize, line_number: usize) -> Option<Comment> {
    let line_start = characters[..index]
        .iter()
        .rposition(|character| *character == '\n')
        .map_or(0, |position| position + 1);
    let has_code_before = characters[line_start..index]
        .iter()
        .any(|character| !character.is_whitespace());
    let opener = characters.get(index + 1).copied();
    if !has_code_before
        && characters
            .get(index + 2)
            .is_some_and(|character| Some(*character) == opener || *character == '!')
    {
        return None;
    }
    let body = &characters[index + 2..];
    let end = if opener == Some('*') {
        body.windows(2).position(|pair| pair == ['*', '/'])
    } else {
        body.iter().position(|character| *character == '\n')
    };
    let text = body[..end.unwrap_or(body.len())].iter().collect();
    Some(Comment {
        line_number,
        has_code_before,
        text,
    })
}

fn is_raw_string_prefix(characters: &[char], index: usize) -> bool {
    !is_identifier_before(characters, index)
        || index.checked_sub(1).is_some_and(|before| {
            matches!(characters[before], 'b' | 'c') && !is_identifier_before(characters, before)
        })
}

fn is_identifier_before(characters: &[char], index: usize) -> bool {
    index
        .checked_sub(1)
        .and_then(|before| characters.get(before))
        .is_some_and(|before| before.is_alphanumeric() || *before == '_')
}

fn char_literal_length(rest: &[char]) -> usize {
    match rest {
        ['\\', ..] => rest
            .iter()
            .position(|character| *character == '\'')
            .map_or(0, |end| end + 1),
        [_, '\'', ..] => 2,
        _ => 0,
    }
}

fn starts_an_item(line: &str) -> bool {
    line.chars()
        .next()
        .is_some_and(|first| !first.is_whitespace() && !"}#/)]".contains(first))
}

fn classify(line: &str, following: &[&str]) -> Option<Item> {
    let (visibility, rest) = split_visibility(line);
    let rest = strip_qualifiers(rest);
    if let Some(module) = rest.strip_prefix("mod ") {
        let name = module
            .split(|character: char| !character.is_alphanumeric() && character != '_')
            .next()
            .unwrap_or_default()
            .to_owned();
        let is_tests = rest.trim_end().ends_with('{');
        return Some(Item::Module { name, is_tests });
    }
    if let Some(path) = rest.strip_prefix("use ") {
        if visibility != Visibility::Private {
            return Some(Item::PublicUse);
        }
        let root = path
            .trim_start_matches("::")
            .split(|character: char| !character.is_alphanumeric() && character != '_')
            .next()
            .unwrap_or_default()
            .to_owned();
        return Some(Item::Use { root });
    }
    if rest.starts_with("const ") || rest.starts_with("static ") {
        return Some(Item::Constant);
    }
    for keyword in ["struct ", "enum ", "type ", "trait ", "union "] {
        if let Some(declaration) = rest.strip_prefix(keyword) {
            return Some(Item::Type {
                visibility,
                name: identifier_at_start(declaration),
            });
        }
    }
    if let Some(implementation) = rest.strip_prefix("impl") {
        let continuation = following
            .iter()
            .take_while(|line| !implementation.contains('{') && line.starts_with(' '))
            .map(|line| line.trim_start());
        let header = std::iter::once(implementation)
            .chain(continuation)
            .collect::<Vec<_>>()
            .join(" ");
        return Some(Item::Impl {
            type_name: impl_type_name(&header),
            is_trait: header.contains(" for "),
        });
    }
    if rest.starts_with("fn ") {
        return Some(Item::Function { visibility });
    }
    if rest.starts_with("macro_rules!") {
        return Some(Item::Macro);
    }
    None
}

fn split_visibility(line: &str) -> (Visibility, &str) {
    if let Some(rest) = line.strip_prefix("pub(") {
        let rest = rest.split_once(") ").map_or(rest, |(_, rest)| rest);
        (Visibility::Restricted, rest)
    } else if let Some(rest) = line.strip_prefix("pub ") {
        (Visibility::Public, rest)
    } else {
        (Visibility::Private, line)
    }
}

fn strip_qualifiers(mut rest: &str) -> &str {
    loop {
        let stripped = ["unsafe ", "async ", "extern \"C\" "]
            .iter()
            .find_map(|qualifier| rest.strip_prefix(qualifier))
            .or_else(|| {
                rest.strip_prefix("const ")
                    .filter(|after| after.starts_with("fn "))
            });
        match stripped {
            Some(after) => rest = after,
            None => return rest,
        }
    }
}

fn identifier_at_start(text: &str) -> String {
    text.chars()
        .take_while(|character| character.is_alphanumeric() || *character == '_')
        .collect()
}

fn impl_type_name(implementation: &str) -> String {
    let mut rest = implementation.trim_start();
    if rest.starts_with('<') {
        let mut depth = 0;
        let end = rest
            .char_indices()
            .find_map(|(index, character)| {
                match character {
                    '<' => depth += 1,
                    '>' => depth -= 1,
                    _ => {}
                }
                (depth == 0).then_some(index + 1)
            })
            .unwrap_or(rest.len());
        rest = rest[end..].trim_start();
    }
    let target = rest.split_once(" for ").map_or(rest, |(_, target)| target);
    let path: String = target
        .trim_start_matches('&')
        .chars()
        .take_while(|character| character.is_alphanumeric() || "_:".contains(*character))
        .collect();
    path.rsplit("::").next().unwrap_or_default().to_owned()
}

fn use_group(root: &str, submodules: &BTreeSet<&str>) -> UseGroup {
    if STD_CRATES.contains(&root) {
        UseGroup::Std
    } else if LOCAL_PATH_ROOTS.contains(&root) {
        UseGroup::Local
    } else if submodules.contains(root) {
        UseGroup::Submodule
    } else if root.starts_with(WORKSPACE_CRATE_PREFIX) {
        UseGroup::Workspace
    } else {
        UseGroup::External
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reasons(text: &str) -> Vec<(usize, &'static str)> {
        order_problems(text)
            .into_iter()
            .map(|problem| (problem.line_number, problem.reason))
            .collect()
    }

    #[test]
    fn an_inherent_impl_comes_before_the_trait_impls_of_its_type() {
        let text = "struct Frame;\n\nimpl fmt::Debug for Frame {}\n\nimpl Frame {}\n";
        assert_eq!(
            reasons(text),
            [(5, "is an inherent impl after a trait impl of its type")]
        );
    }

    #[test]
    fn a_trait_impl_split_before_its_target_is_still_a_trait_impl() {
        let text = "struct Frame;\n\nimpl fmt::Debug\n    for Frame\n{\n}\n\nimpl Frame {}\n";
        assert_eq!(
            reasons(text),
            [(8, "is an inherent impl after a trait impl of its type")]
        );
    }

    #[test]
    fn an_error_file_opens_with_an_error() {
        let problems =
            error_file_problems("use std::fmt;\n\npub struct Location;\n\npub enum ReadError {}\n");
        assert_eq!(
            problems
                .iter()
                .map(|problem| problem.line_number)
                .collect::<Vec<_>>(),
            [3]
        );
        assert_eq!(
            error_file_problems("use std::fmt;\n\npub enum ReadError {}\n\npub struct Location;\n"),
            []
        );
    }

    #[test]
    fn a_file_in_order_has_no_problem() {
        let text = "//! Docs.\n\nmod reader;\n\nuse std::fmt;\n\nuse serde::Serialize;\nuse soular_ids::Tick;\n\nuse crate::Error;\nuse reader::Reader;\n\npub use reader::Read;\n\nconst LIMIT: usize = 1;\n\npub struct Frame;\n\nimpl Frame {}\n\nimpl fmt::Debug for Frame {}\n\nstruct Hidden;\n\nimpl Hidden {}\n\npub fn read() {}\n\nfn helper() {}\n\n#[cfg(test)]\nmod tests {\n    fn inside() {}\n}\n";
        assert_eq!(reasons(text), []);
    }

    #[test]
    fn items_out_of_order_are_problems() {
        let text = "use crate::Error;\nuse std::fmt;\n\nfn helper() {}\n\nconst LIMIT: usize = 1;\n\nstruct Hidden;\n\npub struct Frame;\n\nimpl Hidden {}\n\nfn private() {}\n\npub fn public() {}\n";
        assert_eq!(
            reasons(text),
            [
                (2, "is in an earlier `use` group than the `use` before it"),
                (6, "comes after an item of a later kind"),
                (8, "comes after an item of a later kind"),
                (10, "comes after an item of a later kind"),
                (10, "is more visible than a type before it"),
                (12, "comes after an item of a later kind"),
                (12, "is not right after its type"),
                (16, "is more visible than a function before it"),
            ]
        );
    }

    #[test]
    fn raw_strings_and_test_only_modules_are_read_as_they_are() {
        let text = "#[cfg(test)]\nmod support;\n\nconst TEMPLATE: &str = r#\"\nfn not_an_item() {}\n\"#;\n\nfn render() {}\n";
        assert_eq!(reasons(text), []);
    }

    #[test]
    fn items_after_a_string_that_spans_lines_are_still_checked() {
        let text = "fn render() {\n    emit(\"\nimpl {{\n    fn inner() {{}}\n\");\n    let quote = '\"';\n    let lifetime: &'static str = r#\"{ \"# ;\n}\n\nstruct Late;\n";
        assert_eq!(reasons(text), [(10, "comes after an item of a later kind")]);
    }

    #[test]
    fn an_impl_for_a_generic_type_is_attached_to_it() {
        assert_eq!(impl_type_name("<'a> Display for Words<'a> {"), "Words");
        assert_eq!(
            impl_type_name(" std::fmt::Display for crate::Sha1 {"),
            "Sha1"
        );
        assert_eq!(
            impl_type_name("<Element> UtlVector<Element> {"),
            "UtlVector"
        );
    }
    #[test]
    fn escaped_newlines_in_strings_do_not_shift_later_line_numbers() {
        let text = "const TEMPLATE: &str = \"first\\\nsecond\";\n// Source: a rule.\n";
        let found = comments(text);
        assert_eq!(found.first().map(|comment| comment.line_number), Some(3));
    }
    #[test]
    fn byte_and_c_raw_strings_keep_quoted_comments_out_of_the_lexer() {
        let text = r##"const BYTES: &[u8] = br#"a " // quoted
}"#;
const C: &CStr = cr#"a " // quoted
}"#;
// Source: real.
"##;
        let found = comments(text);
        assert_eq!(
            found
                .iter()
                .map(|comment| comment.text.as_str())
                .collect::<Vec<_>>(),
            [" Source: real."]
        );
        assert_eq!(order_problems(text), []);
    }
}
