use std::collections::BTreeSet;

use super::rust_rules::RuleProblem;
use crate::paths::PACKAGE_PREFIX;

const SECTIONS: [&str; 10] = [
    "[package]",
    "[lib]",
    "[features]",
    "[dependencies]",
    "[build-dependencies]",
    "[dev-dependencies]",
    "[[example]]",
    "[[bench]]",
    "[lints]",
    "[package.metadata.cargo-shear]",
];
const TEST_ONLY_CRATES: [&str; 1] = ["soular-match-summary"];
const WORKSPACE_DEPENDENCIES: &str = "[workspace.dependencies]";
const PACKAGE_SECTION: &str = "[package]";

pub(super) fn manifest_problems(text: &str, directory_name: &str) -> Vec<RuleProblem> {
    let mut problems = Vec::new();
    let mut section_position = 0;
    let mut is_dependency = false;
    let mut is_dev_dependency = false;
    let mut is_package = false;
    let mut previous_dependency = "";
    for (line_index, line) in text.lines().enumerate() {
        let line = line.trim();
        let reason = if line.starts_with('[') {
            is_package = line == PACKAGE_SECTION;
            is_dependency = line.ends_with("dependencies]");
            is_dev_dependency = line.ends_with("dev-dependencies]");
            previous_dependency = "";
            let section = match line
                .strip_prefix("[target.")
                .and_then(|target| target.rsplit_once('.'))
            {
                Some((_, "dependencies]")) => "[dependencies]",
                Some((_, "build-dependencies]")) => "[build-dependencies]",
                Some((_, "dev-dependencies]")) => "[dev-dependencies]",
                _ => line,
            };
            if let Some(position) = SECTIONS.iter().position(|entry| *entry == section) {
                let is_earlier = position < section_position;
                section_position = section_position.max(position);
                is_earlier.then_some("manifest section is out of order")
            } else {
                Some("manifest writes a section Cargo can infer or the workspace does not use")
            }
        } else if is_package && let Some(name) = line.strip_prefix("name = ") {
            (name.trim_matches('"').strip_prefix(PACKAGE_PREFIX) != Some(directory_name))
                .then_some("a crate's directory is its package name without soular-")
        } else if line.starts_with("description = ") {
            let description = line.trim_start_matches("description = ").trim_matches('"');
            let has_prefix = description
                .split_once("Deadlock (Source 2) demo")
                .is_some_and(|(before, _)| before.ends_with(" for ") || before.ends_with(" of "));
            (!has_prefix || !description.contains(": ") || !description.ends_with('.')).then_some("description must name what it provides for/of Deadlock (Source 2) demos and list its parts")
        } else if is_dependency && !line.is_empty() && !line.starts_with('#') {
            let name = dependency_name(line);
            let is_earlier = name < previous_dependency;
            previous_dependency = name;
            if !is_dev_dependency && TEST_ONLY_CRATES.contains(&name) {
                Some("a test-only crate is only ever a dev-dependency")
            } else if !line.contains("workspace = true") {
                Some("a crate writes its dependencies `name.workspace = true`")
            } else {
                is_earlier.then_some("dependency names are out of order")
            }
        } else {
            None
        };
        if let Some(reason) = reason {
            problems.push(RuleProblem {
                line_number: line_index + 1,
                reason: reason.to_owned(),
            });
        }
    }
    problems
}

pub(super) fn workspace_manifest_problems(text: &str, lock: &str) -> Vec<RuleProblem> {
    let locked = locked_versions(lock);
    let mut problems = Vec::new();
    let mut is_dependency = false;
    let mut previous_dependency = "";
    for (line_index, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.starts_with('[') {
            is_dependency = line == WORKSPACE_DEPENDENCIES;
        } else if is_dependency && !line.is_empty() && !line.starts_with('#') {
            let name = dependency_name(line);
            let package = quoted_value(line, "package = ").unwrap_or(name);
            let requirement =
                quoted_value(line, " = ").or_else(|| quoted_value(line, "version = "));
            let is_unlocked = requirement.is_some_and(|requirement| {
                !locked.contains(&(package, requirement.trim_start_matches('=')))
            });
            for (is_problem, reason) in [
                (
                    name < previous_dependency,
                    "dependency names are out of order",
                ),
                (
                    is_unlocked,
                    "a workspace requirement is not the locked version",
                ),
            ] {
                if is_problem {
                    problems.push(RuleProblem {
                        line_number: line_index + 1,
                        reason: reason.to_owned(),
                    });
                }
            }
            previous_dependency = name;
        }
    }
    problems
}

fn locked_versions(lock: &str) -> BTreeSet<(&str, &str)> {
    let mut versions = BTreeSet::new();
    let mut name = "";
    for line in lock.lines() {
        if let Some(value) = line.strip_prefix("name = ") {
            name = value.trim_matches('"');
        } else if let Some(value) = line.strip_prefix("version = ") {
            let version = value.trim_matches('"');
            versions.insert((name, version.split('+').next().unwrap_or(version)));
        }
    }
    versions
}

fn quoted_value<'line>(line: &'line str, key: &str) -> Option<&'line str> {
    line.split_once(key)?.1.strip_prefix('"')?.split('"').next()
}

fn dependency_name(line: &str) -> &str {
    line.split(['.', ' ', '=']).next().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifests_report_bad_sections_dependencies_and_descriptions() {
        let text = "[package]\ndescription = \"Tools.\"\n[dev-dependencies]\nz.workspace = true\na.workspace = true\n[build-dependencies]\n[bin]\n";
        let problems = manifest_problems(text, "a");
        assert_eq!(
            problems
                .iter()
                .map(|problem| problem.line_number)
                .collect::<Vec<_>>(),
            [2, 5, 6, 7]
        );
    }

    #[test]
    fn a_crate_writes_workspace_dependencies_in_the_directory_of_its_name() {
        let manifest = "[package]\nname = \"soular-other\"\n[dependencies]\nserde = \"1\"\nsoular-ids = { workspace = true, features = [\"a\"] }\nz.workspace = true\n[[bench]]\nname = \"reads\"\n";
        let lines: Vec<_> = manifest_problems(manifest, "demo")
            .iter()
            .map(|problem| problem.line_number)
            .collect();
        assert_eq!(lines, [2, 4]);
    }

    #[test]
    fn workspace_requirements_are_the_locked_versions() {
        let manifest = "[workspace.dependencies]\nclap = { version = \"4.6.10\", features = [\"derive\"] }\ngpui = { package = \"gpui-pre\", version = \"0.3.14\" }\ngpui-kit = \"=0.11.0\"\nheck = \"0.5\"\nsoular-ids = { path = \"crates/ids\" }\nsyn = \"3.0.9\"\n";
        let lock = "[[package]]\nname = \"clap\"\nversion = \"4.6.10\"\n\n[[package]]\nname = \"gpui-pre\"\nversion = \"0.3.14\"\n\n[[package]]\nname = \"gpui-kit\"\nversion = \"0.11.0\"\n\n[[package]]\nname = \"heck\"\nversion = \"0.5.0\"\n\n[[package]]\nname = \"syn\"\nversion = \"2.0.1\"\n\n[[package]]\nname = \"syn\"\nversion = \"3.0.10\"\n";
        let lines: Vec<_> = workspace_manifest_problems(manifest, lock)
            .iter()
            .map(|problem| problem.line_number)
            .collect();
        assert_eq!(lines, [5, 7]);
    }

    #[test]
    fn platform_dependencies_follow_the_same_ordering_rules() {
        let manifest = "[dependencies]\n[target.'cfg(windows)'.dependencies]\nz.workspace = true\na.workspace = true\n[dev-dependencies]\n[target.'cfg(unix)'.dependencies]\n";
        let lines: Vec<_> = manifest_problems(manifest, "a")
            .iter()
            .map(|p| p.line_number)
            .collect();
        assert_eq!(lines, [4, 6]);
    }

    #[test]
    fn a_test_only_crate_is_refused_outside_the_dev_dependencies() {
        let manifest = "[dependencies]\nsoular-match-summary.workspace = true\n[target.'cfg(unix)'.dependencies]\nsoular-match-summary.workspace = true\n[build-dependencies]\nsoular-match-summary.workspace = true\n[dev-dependencies]\nsoular-match-summary.workspace = true\n[target.'cfg(unix)'.dev-dependencies]\nsoular-match-summary.workspace = true\n";
        let lines: Vec<_> = manifest_problems(manifest, "a")
            .iter()
            .map(|problem| problem.line_number)
            .collect();
        assert_eq!(lines, [2, 4, 6]);
    }

    #[test]
    fn the_workspace_dependency_table_is_one_sorted_list() {
        let manifest = "[workspace]\nresolver = \"3\"\n[workspace.dependencies]\nasync-channel = \"2.5.0\"\nsoular-ids = { path = \"crates/ids\" }\n\nclap = \"4.6.10\"\nsyn = \"3.0.10\"\n[workspace.lints.rust]\nb = \"warn\"\na = \"warn\"\n";
        let lock = "[[package]]\nname = \"async-channel\"\nversion = \"2.5.0\"\n\n[[package]]\nname = \"clap\"\nversion = \"4.6.10\"\n\n[[package]]\nname = \"syn\"\nversion = \"3.0.10\"\n";
        let lines: Vec<_> = workspace_manifest_problems(manifest, lock)
            .iter()
            .map(|problem| problem.line_number)
            .collect();
        assert_eq!(lines, [7]);
    }

    #[test]
    fn omitted_sections_and_repeated_benches_are_allowed() {
        assert_eq!(
            manifest_problems(
                "[package]\nname = \"soular-a\"\ndescription = \"Readers for Deadlock (Source 2) demos: frames.\"\n[dependencies]\na.workspace = true\nz.workspace = true\n[[example]]\nname = \"reader\"\ntest = true\n[[bench]]\nname = \"one\"\n[[bench]]\nname = \"two\"\n[lints]\nworkspace = true\n",
                "a"
            ),
            []
        );
    }
}
