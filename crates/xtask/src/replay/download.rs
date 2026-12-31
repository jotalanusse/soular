use std::fs::File;
use std::io;
use std::num::{NonZeroU32, NonZeroU64};
use std::path::{Path, PathBuf};
use std::process::Command;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use md5::{Digest, Md5};

use soular_ids::MatchId;

use super::ReplayError;
use crate::error::{FileError, ProgramError, XtaskError};
use crate::files::read_text;

pub(super) fn fetch(
    directory: &Path,
    match_id: MatchId,
    cluster: NonZeroU32,
    salt: NonZeroU64,
) -> Result<PathBuf, XtaskError> {
    let archive = directory.join("download");
    let headers = directory.join("headers");
    let url = format!("http://replay{cluster}.valve.net/1422450/{match_id}_{salt}.dem.bz2");
    let status = Command::new("curl")
        .args([
            "--disable",
            "--fail",
            "--silent",
            "--show-error",
            "--connect-timeout",
            "30",
            "--max-time",
            "1800",
            "--retry",
            "2",
        ])
        .arg("--max-filesize")
        .arg(u32::MAX.to_string())
        .arg("--dump-header")
        .arg(&headers)
        .arg("--output")
        .arg(&archive)
        .arg(url)
        .status()
        .map_err(|source| ProgramError::ProgramUnavailable {
            program: "curl".to_owned(),
            source,
        })?;
    if !status.success() {
        return Err(ProgramError::ProgramFailed {
            program: "curl".to_owned(),
            status,
        }
        .into());
    }
    verify(&archive, &read_text(&headers)?, match_id)?;
    Ok(archive)
}

pub(super) fn verify(archive: &Path, headers: &str, match_id: MatchId) -> Result<(), XtaskError> {
    let expected = headers
        .lines()
        .rev()
        .take_while(|line| !line.starts_with("HTTP/"))
        .filter_map(|line| line.split_once(':'))
        .filter(|(name, _)| name.eq_ignore_ascii_case("x-goog-hash"))
        .flat_map(|(_, hashes)| hashes.split(','))
        .find_map(|hash| hash.trim().strip_prefix("md5="));
    if let Some(expected) = expected {
        let unreadable = |source| FileError::FileUnreadable {
            path: archive.to_owned(),
            source,
        };
        let mut input = File::open(archive).map_err(unreadable)?;
        let mut digest = Md5::new();
        io::copy(&mut input, &mut digest).map_err(unreadable)?;
        if STANDARD.encode(digest.finalize()) != expected {
            return Err(ReplayError::DownloadChecksumMismatch { match_id }.into());
        }
    }
    Ok(())
}
