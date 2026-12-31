mod item_order;
mod manifest;
mod rust_rules;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::io::Write;
use std::path::{Path, PathBuf};

use soular_codegen::GENERATED_MARKER_WORD;

use crate::error::{CheckError, XtaskError};
use crate::files::{read_text, repository_files, write_line};
use crate::paths::CRATES_DIRECTORY;
use item_order::{comments, error_file_problems, order_problems};
use manifest::{manifest_problems, workspace_manifest_problems};
use rust_rules::{
    COMMENT_PROBLEM, CodeKind, Constant, VARIABLE_PREFIX, VariableRead, comment_problems,
    non_exhaustive_line, rust_report,
};

const MANIFEST_FILE_NAME: &str = "Cargo.toml";
const LOCK_FILE_NAME: &str = "Cargo.lock";
const ENVIRONMENT_FILE: &str = "crates/xtask/src/conventions_command/environment.txt";
const TESTS_DIRECTORY: &str = "tests";
const TEST_BINARY_ROOT: &str = "main.rs";
const ERROR_FILE_NAME: &str = "error.rs";
const REQUIRED_MANIFEST_LINES: [&str; 6] = [
    "description = ",
    "version.workspace = true",
    "edition.workspace = true",
    "license.workspace = true",
    "publish.workspace = true",
    "[lints]\nworkspace = true",
];
const FORBIDDEN_MANIFEST_KEYS: [&str; 2] = ["rust-version", "repository"];
const NON_EXHAUSTIVE_REASON: &str =
    "uses `#[non_exhaustive]`; a new variant must be a compile error at every match";
const GENERATED_FILE_REASON: &str =
    "generated code is built from stores/definitions/, never committed";
const LIBRARY_ROOT: &str = "src/lib.rs";
const QUOTES: [&str; 4] = ["\"\"\"", "'''", "\"", "'"];

#[derive(Debug, Clone, PartialEq, Eq)]
enum Problem {
    MissingManifestLine {
        manifest: PathBuf,
        line: &'static str,
    },
    ForbiddenManifestKey {
        manifest: PathBuf,
        key: &'static str,
    },
    TestOutsideTheTestBinary {
        file: PathBuf,
        test_binary: PathBuf,
    },
    MissingTestBinaryRoot {
        test_binary: PathBuf,
    },
    ItemOutOfOrder {
        file: PathBuf,
        line_number: usize,
        reason: &'static str,
        item_start: String,
    },
    Rule {
        file: PathBuf,
        line_number: usize,
        reason: String,
    },
}

impl fmt::Display for Problem {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Rule {
                file,
                line_number,
                reason,
            } => write!(formatter, "{}:{line_number}: {reason}", file.display()),
            Self::MissingManifestLine { manifest, line } => write!(
                formatter,
                "{}: lacks `{}`",
                manifest.display(),
                line.replace('\n', " ")
            ),
            Self::ForbiddenManifestKey { manifest, key } => write!(
                formatter,
                "{}: sets `{key}`, which the workspace leaves at its default",
                manifest.display()
            ),
            Self::TestOutsideTheTestBinary { file, test_binary } => write!(
                formatter,
                "{}: an integration test outside {}, so a test binary of its own",
                file.display(),
                test_binary.display()
            ),
            Self::MissingTestBinaryRoot { test_binary } => write!(
                formatter,
                "{}: the crate's one test binary has no {TEST_BINARY_ROOT}",
                test_binary.display()
            ),
            Self::ItemOutOfOrder {
                file,
                line_number,
                reason,
                item_start,
            } => write!(
                formatter,
                "{}:{line_number}: `{item_start}` {reason}",
                file.display()
            ),
        }
    }
}

pub(crate) fn check(root: &Path, output: &mut impl Write) -> Result<(), XtaskError> {
    let problems = problems(root)?;
    for problem in &problems {
        write_line(output, &format!("problem: {problem}"))?;
    }
    write_line(
        output,
        &format!("conventions check: {} problems", problems.len()),
    )?;
    if problems.is_empty() {
        Ok(())
    } else {
        Err(CheckError::Conventions {
            problem_count: problems.len(),
        }
        .into())
    }
}

fn problems(root: &Path) -> Result<Vec<Problem>, XtaskError> {
    let files: Vec<_> = repository_files(root)?
        .into_iter()
        .filter(|file| root.join(file).is_file())
        .collect();
    let mut problems = Vec::new();
    let library_crates = files
        .iter()
        .filter(|file| file.starts_with(CRATES_DIRECTORY) && file.ends_with(LIBRARY_ROOT))
        .filter_map(|file| file.parent()?.parent().map(Path::to_path_buf))
        .collect();
    for manifest in crate_manifests(&files) {
        check_manifest(manifest, &read_text(&root.join(manifest))?, &mut problems);
    }
    for problem in workspace_manifest_problems(
        &read_text(&root.join(MANIFEST_FILE_NAME))?,
        &read_text(&root.join(LOCK_FILE_NAME))?,
    ) {
        problems.push(Problem::Rule {
            file: PathBuf::from(MANIFEST_FILE_NAME),
            line_number: problem.line_number,
            reason: problem.reason,
        });
    }
    check_test_binaries(&files, &mut problems);
    let mut constants = Vec::new();
    let mut reads = Vec::new();
    for file in files
        .iter()
        .filter(|file| file.extension().is_some_and(|extension| extension == "rs"))
    {
        let text = read_text(&root.join(file))?;
        let (file_constants, variables) = check_source(file, &text, &library_crates, &mut problems);
        constants.push((file.clone(), file_constants));
        reads.extend(
            variables
                .into_iter()
                .map(|variable| (file.clone(), variable)),
        );
    }
    for file in files.iter().filter(|file| {
        matches!(
            file.extension().and_then(|extension| extension.to_str()),
            Some("sh" | "ps1")
        )
    }) {
        let text = read_text(&root.join(file))?;
        reads.extend(
            shell_variables(&text)
                .into_iter()
                .map(|variable| (file.clone(), variable)),
        );
    }
    check_duplicate_constants(&constants, &mut problems);
    check_environment_variables(
        &reads,
        &read_text(&root.join(ENVIRONMENT_FILE))?,
        &mut problems,
    );
    for file in files
        .iter()
        .filter(|file| !file.starts_with("stores/definitions"))
    {
        let line_numbers = match file.extension().and_then(|extension| extension.to_str()) {
            Some("toml" | "sh" | "ps1") => hash_comment_lines(&read_text(&root.join(file))?),
            Some("cs") => comments(&read_text(&root.join(file))?)
                .iter()
                .map(|comment| comment.line_number)
                .collect(),
            _ => continue,
        };
        for line_number in line_numbers {
            problems.push(Problem::Rule {
                file: file.clone(),
                line_number,
                reason: COMMENT_PROBLEM.to_owned(),
            });
        }
    }
    Ok(problems)
}

fn crate_manifests(files: &[PathBuf]) -> impl Iterator<Item = &PathBuf> {
    files.iter().filter(|file| {
        file.starts_with(CRATES_DIRECTORY)
            && file.components().count() == 3
            && file
                .file_name()
                .is_some_and(|name| name == MANIFEST_FILE_NAME)
    })
}

fn check_manifest(manifest: &Path, text: &str, problems: &mut Vec<Problem>) {
    let directory_name = manifest
        .parent()
        .and_then(Path::file_name)
        .map_or_default(|name| name.to_string_lossy());
    for problem in manifest_problems(text, &directory_name) {
        problems.push(Problem::Rule {
            file: manifest.to_path_buf(),
            line_number: problem.line_number,
            reason: problem.reason,
        });
    }
    for line in REQUIRED_MANIFEST_LINES {
        if !text.contains(line) {
            problems.push(Problem::MissingManifestLine {
                manifest: manifest.to_path_buf(),
                line,
            });
        }
    }
    for key in FORBIDDEN_MANIFEST_KEYS {
        if text.lines().any(|line| line.starts_with(key)) {
            problems.push(Problem::ForbiddenManifestKey {
                manifest: manifest.to_path_buf(),
                key,
            });
        }
    }
}

fn check_test_binaries(files: &[PathBuf], problems: &mut Vec<Problem>) {
    for manifest in crate_manifests(files) {
        let Some(crate_directory) = manifest.parent() else {
            continue;
        };
        let tests = crate_directory.join(TESTS_DIRECTORY);
        let binary_name = crate_directory
            .file_name()
            .map_or_default(|name| name.to_string_lossy().replace('-', "_"));
        let test_binary = tests.join(binary_name);
        let test_files: Vec<&PathBuf> = files
            .iter()
            .filter(|file| file.starts_with(&tests))
            .collect();
        for file in &test_files {
            let is_rust = file.extension().is_some_and(|extension| extension == "rs");
            if is_rust && !file.starts_with(&test_binary) {
                problems.push(Problem::TestOutsideTheTestBinary {
                    file: (*file).clone(),
                    test_binary: test_binary.clone(),
                });
            }
        }
        let has_test_binary = test_files.iter().any(|file| file.starts_with(&test_binary));
        if has_test_binary && !files.contains(&test_binary.join(TEST_BINARY_ROOT)) {
            problems.push(Problem::MissingTestBinaryRoot { test_binary });
        }
    }
}

fn check_source(
    file: &Path,
    text: &str,
    library_crates: &BTreeSet<PathBuf>,
    problems: &mut Vec<Problem>,
) -> (Vec<Constant>, Vec<VariableRead>) {
    if let Some(comment) = comments(text)
        .into_iter()
        .find(|comment| comment.text.contains(GENERATED_MARKER_WORD))
    {
        problems.push(Problem::Rule {
            file: file.to_path_buf(),
            line_number: comment.line_number,
            reason: GENERATED_FILE_REASON.to_owned(),
        });
    }
    let syntax = match syn::parse_file(text) {
        Ok(syntax) => syntax,
        Err(error) => {
            problems.push(Problem::Rule {
                file: file.to_path_buf(),
                line_number: error.span().start().line,
                reason: format!("cannot parse Rust for conventions: {error}"),
            });
            return (Vec::new(), Vec::new());
        }
    };
    if let Some(line_number) = non_exhaustive_line(&syntax) {
        problems.push(Problem::Rule {
            file: file.to_path_buf(),
            line_number,
            reason: NON_EXHAUSTIVE_REASON.to_owned(),
        });
    }
    let is_workspace_code = file.starts_with(CRATES_DIRECTORY);
    let mut order = order_problems(text);
    if file.file_name().is_some_and(|name| name == ERROR_FILE_NAME) {
        order.extend(error_file_problems(text));
    }
    for order_problem in order.into_iter().filter(|_| is_workspace_code) {
        problems.push(Problem::ItemOutOfOrder {
            file: file.to_path_buf(),
            line_number: order_problem.line_number,
            reason: order_problem.reason,
            item_start: order_problem.item_start,
        });
    }
    if !is_workspace_code {
        return (Vec::new(), Vec::new());
    }
    let kind = code_kind(file, library_crates);
    let report = rust_report(&syntax, text, &file.to_string_lossy());
    for problem in report
        .problems
        .into_iter()
        .chain(comment_problems(&syntax, text, kind))
    {
        problems.push(Problem::Rule {
            file: file.to_path_buf(),
            line_number: problem.line_number,
            reason: problem.reason,
        });
    }
    (report.constants, report.variables)
}

fn code_kind(file: &Path, library_crates: &BTreeSet<PathBuf>) -> CodeKind {
    let crate_directory: PathBuf = file.components().take(2).collect();
    let Ok(target_file) = file.strip_prefix(crate_directory.join("src")) else {
        return CodeKind::Other;
    };
    let is_binary_or_test = target_file == Path::new("main.rs")
        || target_file.starts_with("bin")
        || target_file.ends_with("tests.rs");
    if !library_crates.contains(&crate_directory) || is_binary_or_test {
        CodeKind::Other
    } else if target_file == Path::new("lib.rs") {
        CodeKind::LibraryRoot
    } else {
        CodeKind::Library
    }
}

fn hash_comment_lines(text: &str) -> Vec<usize> {
    let mut line_numbers = Vec::new();
    let mut quote: Option<&str> = None;
    for (index, line) in text.lines().enumerate() {
        if index == 0 && line.starts_with("#!") {
            continue;
        }
        let mut rest = line;
        let mut is_word_start = true;
        while let Some(character) = rest.chars().next() {
            if let Some(delimiter) = quote {
                if let Some(after) = rest.strip_prefix(delimiter) {
                    quote = None;
                    rest = after;
                } else {
                    let skipped = if character == '\\' { 2 } else { 1 };
                    rest = rest
                        .char_indices()
                        .nth(skipped)
                        .map_or("", |(position, _)| &rest[position..]);
                }
                is_word_start = false;
            } else if character == '#' && is_word_start {
                line_numbers.push(index + 1);
                break;
            } else if let Some(delimiter) = QUOTES
                .into_iter()
                .find(|delimiter| rest.starts_with(delimiter))
            {
                quote = Some(delimiter);
                rest = &rest[delimiter.len()..];
            } else {
                is_word_start = character.is_whitespace();
                rest = &rest[character.len_utf8()..];
            }
        }
    }
    line_numbers
}

fn shell_variables(text: &str) -> Vec<VariableRead> {
    text.lines()
        .enumerate()
        .flat_map(|(index, line)| {
            line.split(|character: char| !character.is_ascii_alphanumeric() && character != '_')
                .filter(|word| {
                    word.len() > VARIABLE_PREFIX.len() && word.starts_with(VARIABLE_PREFIX)
                })
                .map(move |word| VariableRead {
                    name: word.to_owned(),
                    line_number: index + 1,
                })
        })
        .collect()
}

fn check_environment_variables(
    reads: &[(PathBuf, VariableRead)],
    allowed: &str,
    problems: &mut Vec<Problem>,
) {
    let names: BTreeSet<_> = allowed.lines().collect();
    for (file, variable) in reads {
        if !names.contains(variable.name.as_str()) {
            problems.push(Problem::Rule {
                file: file.clone(),
                line_number: variable.line_number,
                reason: format!("`{}` is missing from {ENVIRONMENT_FILE}", variable.name),
            });
        }
    }
    for (index, name) in allowed.lines().enumerate() {
        if !reads.iter().any(|(_, variable)| variable.name == name) {
            problems.push(Problem::Rule {
                file: PathBuf::from(ENVIRONMENT_FILE),
                line_number: index + 1,
                reason: format!("no code reads `{name}`"),
            });
        }
    }
}

fn check_duplicate_constants(files: &[(PathBuf, Vec<Constant>)], problems: &mut Vec<Problem>) {
    let mut previous = BTreeMap::<(PathBuf, &str, &str), &Path>::new();
    for (file, constants) in files {
        let crate_directory: PathBuf = file.components().take(2).collect();
        for constant in constants {
            let key = (
                crate_directory.clone(),
                constant.name.as_str(),
                constant.value.as_str(),
            );
            if let Some(other) = previous.insert(key, file)
                && other != file
            {
                problems.push(Problem::Rule {
                    file: file.clone(),
                    line_number: constant.line_number,
                    reason: format!(
                        "constant {} repeats the value in {}",
                        constant.name,
                        other.display()
                    ),
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use soular_codegen::GENERATED_MARKER;

    use super::*;
    use crate::paths::workspace_root;

    #[test]
    fn the_workspace_follows_the_checked_conventions() {
        let mut output = Vec::new();
        let result = check(&workspace_root(), &mut output);
        assert!(result.is_ok(), "{}", String::from_utf8_lossy(&output));
    }

    fn source_problems(file: &str, text: &str) -> Vec<Problem> {
        let mut problems = Vec::new();
        check_source(Path::new(file), text, &BTreeSet::new(), &mut problems);
        problems
    }

    #[test]
    fn a_manifest_needs_every_required_line_and_no_forbidden_key() {
        let manifest = Path::new("crates/demo/Cargo.toml");
        let mut problems = Vec::new();
        check_manifest(
            manifest,
            "[package]\nname = \"soular-demo\"\nrust-version = \"1.90\"\nrepository = \"https://example.com\"\n",
            &mut problems,
        );
        let expected: Vec<_> = REQUIRED_MANIFEST_LINES
            .map(|line| Problem::MissingManifestLine {
                manifest: manifest.to_path_buf(),
                line,
            })
            .into_iter()
            .chain(
                FORBIDDEN_MANIFEST_KEYS.map(|key| Problem::ForbiddenManifestKey {
                    manifest: manifest.to_path_buf(),
                    key,
                }),
            )
            .collect();
        assert_eq!(problems, expected);
        problems.clear();
        check_manifest(
            manifest,
            "[package]\nname = \"soular-demo\"\ndescription = \"Readers for Deadlock (Source 2) demos: frames.\"\nversion.workspace = true\nedition.workspace = true\nlicense.workspace = true\npublish.workspace = true\n\n[lints]\nworkspace = true\n",
            &mut problems,
        );
        assert_eq!(problems, []);
    }

    #[test]
    fn non_exhaustive_is_refused_in_every_attribute_form() {
        let file = "tools/a/src/lib.rs";
        for text in [
            "#[non_exhaustive]\npub enum Kind {}\n",
            "#[derive(Debug)] #[non_exhaustive]\npub enum Kind {}\n",
            "#[cfg_attr(test, non_exhaustive)]\npub enum Kind {}\n",
        ] {
            assert_eq!(
                source_problems(file, text),
                [Problem::Rule {
                    file: PathBuf::from(file),
                    line_number: 1,
                    reason: NON_EXHAUSTIVE_REASON.to_owned(),
                }],
                "{text}"
            );
        }
        assert_eq!(
            source_problems(file, "const TEXT: &str = r#\"\n#[non_exhaustive]\n\"#;\n"),
            []
        );
    }

    #[test]
    fn a_generated_marker_in_any_comment_is_refused() {
        let file = "tools/a/src/lib.rs";
        for (text, line_number) in [
            (format!("{GENERATED_MARKER}\nfn read() {{}}\n"), 1),
            (format!("\n{GENERATED_MARKER}\nfn read() {{}}\n"), 2),
            (
                format!("#![allow(dead_code)]\n{GENERATED_MARKER}\nfn read() {{}}\n"),
                2,
            ),
        ] {
            assert_eq!(
                source_problems(file, &text),
                [Problem::Rule {
                    file: PathBuf::from(file),
                    line_number,
                    reason: GENERATED_FILE_REASON.to_owned(),
                }],
                "{text}"
            );
        }
        assert_eq!(
            source_problems(file, "const MARKER: &str = \"// @generated\";\n"),
            []
        );
    }

    #[test]
    fn environment_rules_cover_rust_and_packaging_and_reject_stale_variables() {
        let allowed = "SOULAR_JOBS\nSOULAR_PACKAGE\nSOULAR_UNREAD\n";
        let file = Path::new("crates/a/src/lib.rs");
        let (_, variables) = check_source(
            file,
            "const LISTED: &str = \"SOULAR_JOBS\";\nconst UNLISTED: &str = \"SOULAR_UNLISTED\";\n",
            &BTreeSet::new(),
            &mut Vec::new(),
        );
        let script = Path::new("packaging/linux.sh");
        let reads: Vec<_> = variables
            .into_iter()
            .map(|variable| (file.to_path_buf(), variable))
            .chain(
                shell_variables("image=\"$SOULAR_PACKAGE\"\n")
                    .into_iter()
                    .map(|variable| (script.to_path_buf(), variable)),
            )
            .collect();
        let mut problems = Vec::new();
        check_environment_variables(&reads, allowed, &mut problems);
        let places: Vec<_> = problems
            .iter()
            .filter_map(|problem| {
                if let Problem::Rule {
                    file, line_number, ..
                } = problem
                {
                    Some((file.to_string_lossy().into_owned(), *line_number))
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(
            places,
            [
                ("crates/a/src/lib.rs".to_owned(), 2),
                (ENVIRONMENT_FILE.to_owned(), 3)
            ]
        );
    }

    #[test]
    fn hash_comments_outside_strings_are_found_but_a_shebang_is_not() {
        let text = [
            "#!/bin/sh",
            "# A comment.",
            "name=\"# data\" # A trailing comment.",
            "echo ${#name} $# '#'",
            "template = '''",
            "# data",
            "'''",
            "    # An indented comment.",
        ]
        .join("\n");
        assert_eq!(hash_comment_lines(&text), [2, 3, 8]);
    }

    #[test]
    fn only_the_library_target_of_a_crate_is_library_code() {
        let library_crates = BTreeSet::from([PathBuf::from("crates/demo")]);
        let kinds = [
            "crates/demo/src/lib.rs",
            "crates/demo/src/reader.rs",
            "crates/demo/src/reader/tests.rs",
            "crates/demo/src/main.rs",
            "crates/demo/src/bin/tool.rs",
            "crates/demo/tests/demo/main.rs",
            "crates/demo/build.rs",
            "crates/inspect/src/subcommand.rs",
        ]
        .map(|file| code_kind(Path::new(file), &library_crates));
        assert_eq!(
            kinds,
            [
                CodeKind::LibraryRoot,
                CodeKind::Library,
                CodeKind::Other,
                CodeKind::Other,
                CodeKind::Other,
                CodeKind::Other,
                CodeKind::Other,
                CodeKind::Other,
            ]
        );
    }

    #[test]
    fn a_test_outside_the_one_test_binary_is_a_problem() {
        let files: Vec<PathBuf> = [
            "crates/string-tables/Cargo.toml",
            "crates/string-tables/tests/string_tables/main.rs",
            "crates/string-tables/tests/other.rs",
            "crates/string-tables/tests/string-tables/rows.rs",
            "crates/ids/Cargo.toml",
            "crates/ids/tests/ids/rows.rs",
        ]
        .into_iter()
        .map(PathBuf::from)
        .collect();
        let mut problems = Vec::new();
        check_test_binaries(&files, &mut problems);
        assert_eq!(
            problems,
            [
                Problem::TestOutsideTheTestBinary {
                    file: PathBuf::from("crates/string-tables/tests/other.rs"),
                    test_binary: PathBuf::from("crates/string-tables/tests/string_tables"),
                },
                Problem::TestOutsideTheTestBinary {
                    file: PathBuf::from("crates/string-tables/tests/string-tables/rows.rs"),
                    test_binary: PathBuf::from("crates/string-tables/tests/string_tables"),
                },
                Problem::MissingTestBinaryRoot {
                    test_binary: PathBuf::from("crates/ids/tests/ids"),
                },
            ]
        );
    }
    #[test]
    fn identical_constants_are_shared_only_within_one_crate() {
        let constant = |value: &str| Constant {
            name: "MAX_ROWS".to_owned(),
            value: value.to_owned(),
            line_number: 4,
        };
        let files = [
            (PathBuf::from("crates/a/src/first.rs"), vec![constant("8")]),
            (PathBuf::from("crates/b/src/first.rs"), vec![constant("8")]),
            (PathBuf::from("crates/a/src/other.rs"), vec![constant("16")]),
            (PathBuf::from("crates/a/src/second.rs"), vec![constant("8")]),
        ];
        let mut problems = Vec::new();
        check_duplicate_constants(&files, &mut problems);
        assert_eq!(problems.len(), 1);
        assert!(
            matches!(&problems[0], Problem::Rule { file, line_number: 4, .. } if file == Path::new("crates/a/src/second.rs"))
        );
    }
}
