use std::path::{Path, PathBuf};

use soular_ids::MatchId;

use crate::DemoStatus;

#[derive(Debug, thiserror::Error)]
pub enum CorpusError {
    #[error("cannot read manifest {path}")]
    ManifestUnreadable {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("cannot parse manifest {}", manifest_name(path.as_deref()))]
    InvalidManifest {
        /// The manifest's path; `None` when it was parsed from text.
        path: Option<PathBuf>,
        source: ManifestSyntaxError,
    },
    #[error("the manifest lists match {match_id} twice")]
    DuplicateMatchId { match_id: MatchId },
    #[error("the demo of match {match_id} has the SHA-256 of an earlier entry")]
    DuplicateSha256 { match_id: MatchId },
    #[error("the manifest does not list required regression match {match_id}")]
    MissingDemo { match_id: MatchId },
    #[error("{variable} must be a comma-separated list of positive integers")]
    InvalidSelection { variable: &'static str },
    #[error("cannot read demo {path}")]
    DemoUnreadable {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error(
        "{path} is {status}{}",
        if matches!(status, DemoStatus::Missing) {
            ". Set SOULAR_SKIP_MISSING_DEMOS=1 to skip missing demos"
        } else {
            ""
        }
    )]
    MissingRequiredDemo { path: PathBuf, status: DemoStatus },
    #[error("cannot read the job count or the memory limit")]
    Jobs(#[from] soular_jobs::JobsError),
}

#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct ManifestSyntaxError(pub(crate) toml::de::Error);

fn manifest_name(path: Option<&Path>) -> String {
    path.map_or_else(|| "(text)".to_owned(), |path| path.display().to_string())
}
