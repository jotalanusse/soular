use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use soular_demo::DemoError;

use super::{FailureReason, LoadMode, OpenedReplay};
use crate::library::model::ReplayFile;

pub(in crate::replay) enum ReplaySource {
    Path(PathBuf),
    Verified(ReplayFile),
}

impl ReplaySource {
    pub(super) fn path(&self) -> &Path {
        match self {
            Self::Path(path) => path,
            Self::Verified(file) => &file.path,
        }
    }

    pub(super) fn read(
        self,
        mode: LoadMode,
        canceled: &AtomicBool,
        load: impl FnOnce(&Path) -> Result<OpenedReplay, FailureReason>,
    ) -> Result<(OpenedReplay, Option<ReplayFile>), FailureReason> {
        match self {
            Self::Path(path) => {
                let file = match mode {
                    LoadMode::RecordHistory => ReplayFile::for_opening(&path),
                    LoadMode::ViewOnly => None,
                };
                let replay = load(file.as_ref().map_or(&path, |file| &file.path))?;
                let location = replay
                    .record
                    .as_ref()
                    .and_then(|record| record.match_id)
                    .and_then(|_| file?.hashed(canceled).ok().flatten());
                Ok((replay, location))
            }
            Self::Verified(file) => {
                ensure_current(&file)?;
                let replay = load(&file.path)?;
                ensure_current(&file)?;
                Ok((replay, Some(file)))
            }
        }
    }
}

impl From<PathBuf> for ReplaySource {
    fn from(path: PathBuf) -> Self {
        Self::Path(path)
    }
}

fn ensure_current(file: &ReplayFile) -> Result<(), FailureReason> {
    if file.unchanged() {
        return Ok(());
    }
    Err(FailureReason::Open(DemoError::DemoUnreadable {
        path: file.path.clone(),
        source: std::io::Error::other("replay changed after verification"),
    }))
}
