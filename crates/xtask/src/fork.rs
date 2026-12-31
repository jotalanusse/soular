use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use soular_ids::GameVersion;

use crate::error::{ProgramError, XtaskError};

const SUBJECT_SEPARATOR: &str = " | ";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ForkCommit {
    pub(crate) hash: String,
    pub(crate) first_committed_at: i64,
}

#[derive(Debug)]
pub(crate) struct Fork {
    directory: PathBuf,
    revision: String,
}

impl Fork {
    pub(crate) fn new(directory: &Path, revision: &str) -> Self {
        Self {
            directory: directory.to_path_buf(),
            revision: revision.to_owned(),
        }
    }

    pub(crate) fn version_commits(&self) -> Result<BTreeMap<GameVersion, ForkCommit>, XtaskError> {
        let log = self.git_text(&["log", "--reverse", "--format=%H %ct %s", &self.revision])?;
        Ok(first_publications(&log))
    }

    pub(crate) fn file_names(
        &self,
        commit: &str,
        directory: &str,
    ) -> Result<Vec<String>, XtaskError> {
        let listing = self.git_text(&["ls-tree", "-r", "--name-only", commit, directory])?;
        Ok(listing.lines().map(str::to_owned).collect())
    }

    pub(crate) fn file_bytes(&self, commit: &str, path: &str) -> Result<Vec<u8>, XtaskError> {
        self.git(&["show", &format!("{commit}:{path}")])
    }

    fn git_text(&self, arguments: &[&str]) -> Result<String, XtaskError> {
        Ok(String::from_utf8_lossy(&self.git(arguments)?).into_owned())
    }

    fn git(&self, arguments: &[&str]) -> Result<Vec<u8>, XtaskError> {
        let output = self.git_output(arguments)?;
        self.checked_stdout(arguments, output)
    }

    fn git_output(&self, arguments: &[&str]) -> Result<Output, XtaskError> {
        Command::new("git")
            .arg("-C")
            .arg(&self.directory)
            .args(arguments)
            .output()
            .map_err(|source| self.unavailable_error(source))
    }

    fn checked_stdout(&self, arguments: &[&str], output: Output) -> Result<Vec<u8>, XtaskError> {
        if !output.status.success() {
            return Err(ProgramError::GitFailed {
                repository: self.directory.clone(),
                arguments: arguments
                    .iter()
                    .map(|argument| (*argument).to_owned())
                    .collect(),
                status: output.status,
                standard_error: String::from_utf8_lossy(&output.stderr).trim().to_owned(),
            }
            .into());
        }
        Ok(output.stdout)
    }

    fn unavailable_error(&self, source: std::io::Error) -> XtaskError {
        ProgramError::GitUnavailable {
            repository: self.directory.clone(),
            source,
        }
        .into()
    }
}

fn first_publications(log: &str) -> BTreeMap<GameVersion, ForkCommit> {
    let mut commits = BTreeMap::new();
    for line in log.lines() {
        let mut parts = line.splitn(3, ' ');
        let (Some(hash), Some(committed_at), Some(subject)) =
            (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let Ok(committed_at) = committed_at.parse::<i64>() else {
            continue;
        };
        let Some(version_text) = subject.split(SUBJECT_SEPARATOR).next() else {
            continue;
        };
        let Ok(version) = version_text.parse::<u32>() else {
            continue;
        };
        commits
            .entry(GameVersion(version))
            .or_insert_with(|| ForkCommit {
                hash: hash.to_owned(),
                first_committed_at: committed_at,
            });
    }
    commits
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rollback_keeps_the_commit_and_time_of_the_original_publication() {
        let log = "first 10 6769 | published\nnext 20 6770 | updated\nrollback 30 6769 | restored";
        let commits = first_publications(log);
        let original = &commits[&GameVersion(6769)];
        assert_eq!(original.hash, "first");
        assert_eq!(original.first_committed_at, 10);
    }
}
