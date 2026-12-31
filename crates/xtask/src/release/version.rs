use std::path::Path;
use std::process::Command;

use serde::Deserialize;
use soular_release::stable_version;

use super::CommandError;

#[derive(Deserialize)]
struct CargoManifest {
    workspace: Workspace,
}

#[derive(Deserialize)]
struct Workspace {
    package: Package,
}

#[derive(Deserialize)]
struct Package {
    version: String,
}

pub(super) fn git(root: &Path, arguments: &[&str]) -> Result<String, CommandError> {
    let output = Command::new("git")
        .current_dir(root)
        .args(arguments)
        .output()?;
    if !output.status.success() {
        return Err(CommandError::History);
    }
    Ok(String::from_utf8(output.stdout)
        .map_err(|_| CommandError::History)?
        .trim()
        .to_owned())
}

pub(super) fn desktop(root: &Path) -> Result<String, CommandError> {
    if git(root, &["rev-parse", "--is-shallow-repository"])? != "false" {
        return Err(CommandError::History);
    }
    let history = git(
        root,
        &["log", "--first-parent", "--format=%H", "--", "Cargo.toml"],
    )?;
    let mut line = None;
    let mut base = None;
    for commit in history.lines() {
        let source = git(root, &["show", &format!("{commit}:Cargo.toml")])?;
        let manifest: CargoManifest = toml::from_str(&source)?;
        let version = stable_version(&manifest.workspace.package.version)?;
        let current = line.get_or_insert_with(|| version.clone());
        if current.patch != 0 {
            return Err(CommandError::History);
        }
        if version != *current {
            break;
        }
        base = Some(commit);
    }
    let base = base.ok_or(CommandError::History)?;
    let mut version = line.ok_or(CommandError::History)?;
    version.patch = git(
        root,
        &[
            "rev-list",
            "--first-parent",
            "--count",
            &format!("{base}..HEAD"),
        ],
    )?
    .parse()
    .map_err(|_| CommandError::History)?;
    let tag = format!("v{version}");
    if !git(root, &["tag", "--list", &tag])?.is_empty()
        && git(root, &["tag", "--points-at", "HEAD", "--list", &tag])?.is_empty()
    {
        return Err(CommandError::History);
    }
    let tags = git(root, &["tag", "--merged", "HEAD", "--list", "v[0-9]*"])?;
    if tags
        .lines()
        .filter_map(|tag| stable_version(tag.strip_prefix('v')?).ok())
        .any(|published| published > version)
    {
        return Err(CommandError::History);
    }
    Ok(version.to_string())
}

#[cfg(test)]
mod tests {
    use soular_test_support::TestResult;

    use super::*;

    fn commit(root: &Path, line: &str) -> TestResult {
        std::fs::write(
            root.join("Cargo.toml"),
            format!("[workspace.package]\nversion = \"{line}\"\n"),
        )?;
        git(root, &["add", "Cargo.toml"])?;
        git(root, &["commit", "--allow-empty", "-m", "Fixture"])?;
        Ok(())
    }

    fn repository() -> TestResult<tempfile::TempDir> {
        let scratch = tempfile::tempdir()?;
        let root = scratch.path();
        git(root, &["init", "-b", "main"])?;
        git(root, &["config", "user.name", "Fixture"])?;
        git(root, &["config", "user.email", "fixture@invalid"])?;
        git(root, &["config", "commit.gpgsign", "false"])?;
        Ok(scratch)
    }

    #[test]
    fn a_merge_counts_once_and_reruns_reuse_the_version() -> TestResult {
        let scratch = repository()?;
        let root = scratch.path();
        commit(root, "0.6.0")?;
        git(root, &["checkout", "-b", "topic"])?;
        commit(root, "0.6.0")?;
        commit(root, "0.6.0")?;
        git(root, &["checkout", "main"])?;
        git(root, &["merge", "--no-ff", "--no-edit", "topic"])?;
        assert_eq!(desktop(root)?, "0.6.1");
        assert_eq!(desktop(root)?, "0.6.1");
        Ok(())
    }

    #[test]
    fn only_unpublished_version_lines_can_be_reset() -> TestResult {
        let scratch = repository()?;
        let root = scratch.path();
        commit(root, "0.7.0")?;
        commit(root, "0.6.0")?;
        assert_eq!(desktop(root)?, "0.6.0");
        commit(root, "1.0.0")?;
        assert_eq!(desktop(root)?, "1.0.0");
        git(root, &["tag", "v1.0.0"])?;
        assert_eq!(desktop(root)?, "1.0.0");
        commit(root, "0.9.0")?;
        assert!(matches!(desktop(root), Err(CommandError::History)));
        commit(root, "1.0.0")?;
        assert!(matches!(desktop(root), Err(CommandError::History)));
        commit(root, "1.1.3")?;
        assert!(matches!(desktop(root), Err(CommandError::History)));
        Ok(())
    }

    #[test]
    fn a_tag_on_an_unmerged_branch_still_reserves_the_version() -> TestResult {
        let scratch = repository()?;
        let root = scratch.path();
        commit(root, "0.1.0")?;
        git(root, &["checkout", "-b", "other"])?;
        commit(root, "0.1.0")?;
        git(root, &["tag", "-a", "v0.1.1", "-m", "Release"])?;
        assert_eq!(desktop(root)?, "0.1.1");
        git(root, &["checkout", "main"])?;
        assert_eq!(desktop(root)?, "0.1.0");
        std::fs::write(root.join("README.md"), "Main")?;
        git(root, &["add", "README.md"])?;
        commit(root, "0.1.0")?;
        assert!(matches!(desktop(root), Err(CommandError::History)));
        Ok(())
    }
}
