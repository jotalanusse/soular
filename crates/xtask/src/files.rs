use std::fmt;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

use soular_ids::GameVersion;

use crate::error::{FileError, ProgramError, XtaskError};

pub(crate) fn read_bytes(path: &Path) -> Result<Vec<u8>, FileError> {
    std::fs::read(path).map_err(|source| FileError::FileUnreadable {
        path: path.to_path_buf(),
        source,
    })
}

pub(crate) fn read_text(path: &Path) -> Result<String, FileError> {
    std::fs::read_to_string(path).map_err(|source| FileError::FileUnreadable {
        path: path.to_path_buf(),
        source,
    })
}

pub(crate) fn write_text(path: &Path, text: &str) -> Result<(), FileError> {
    std::fs::write(path, text).map_err(|source| FileError::FileUnwritable {
        path: path.to_path_buf(),
        source,
    })
}

pub(crate) fn remove_file(path: &Path) -> Result<(), FileError> {
    std::fs::remove_file(path).map_err(|source| FileError::FileUnwritable {
        path: path.to_path_buf(),
        source,
    })
}

pub(crate) fn create_directory(path: &Path) -> Result<(), FileError> {
    std::fs::create_dir_all(path).map_err(|source| FileError::FileUnwritable {
        path: path.to_path_buf(),
        source,
    })
}

pub(crate) fn remove_directory(path: &Path) -> Result<(), FileError> {
    if path.exists() {
        std::fs::remove_dir_all(path).map_err(|source| FileError::FileUnwritable {
            path: path.to_path_buf(),
            source,
        })?;
    }
    Ok(())
}

pub(crate) fn recreate_directory(path: &Path) -> Result<(), FileError> {
    remove_directory(path)?;
    create_directory(path)
}

pub(crate) fn directory_entries(directory: &Path) -> Result<Vec<PathBuf>, FileError> {
    let entries = std::fs::read_dir(directory).map_err(|source| FileError::FileUnreadable {
        path: directory.to_path_buf(),
        source,
    })?;
    let mut paths = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|source| FileError::FileUnreadable {
            path: directory.to_path_buf(),
            source,
        })?;
        paths.push(entry.path());
    }
    paths.sort();
    Ok(paths)
}

pub(crate) fn repository_files(root: &Path) -> Result<Vec<PathBuf>, XtaskError> {
    let arguments = [
        "ls-files",
        "-z",
        "--cached",
        "--others",
        "--exclude-standard",
    ];
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(arguments)
        .output()
        .map_err(|source| ProgramError::GitUnavailable {
            repository: root.to_path_buf(),
            source,
        })?;
    if !output.status.success() {
        return Err(ProgramError::GitFailed {
            repository: root.to_path_buf(),
            arguments: arguments
                .iter()
                .map(|argument| (*argument).to_owned())
                .collect(),
            status: output.status,
            standard_error: String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        }
        .into());
    }
    let mut paths: Vec<PathBuf> = output
        .stdout
        .split(|byte| *byte == 0)
        .filter(|name| !name.is_empty())
        .map(|name| PathBuf::from(String::from_utf8_lossy(name).into_owned()))
        .collect();
    paths.sort();
    paths.dedup();
    Ok(paths)
}

#[expect(
    clippy::print_stderr,
    reason = "xtask installs no tracing subscriber, so its progress, notices and errors reach standard error here"
)]
pub(crate) fn write_standard_error_line(line: impl fmt::Display) {
    eprintln!("{line}");
}

pub(crate) fn write_line(output: &mut impl Write, line: &str) -> Result<(), XtaskError> {
    writeln!(output, "{line}").map_err(|source| {
        FileError::FileUnwritable {
            path: PathBuf::from("standard output"),
            source,
        }
        .into()
    })
}

pub(crate) fn server_version(text: &str) -> Option<GameVersion> {
    let mut values = text
        .lines()
        .filter_map(|line| line.trim().strip_prefix("ServerVersion="));
    let version = values
        .next()?
        .parse::<u32>()
        .ok()
        .filter(|version| *version > 0)?;
    values.next().is_none().then_some(GameVersion(version))
}
