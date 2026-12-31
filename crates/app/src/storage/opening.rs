use std::path::Path;
use std::sync::Arc;

use gpui_kit::App;

use super::{Status, Storage, save_opening, write};
use crate::database::{self, Result};
use crate::library::model::{MatchRecord, ReplayFile};

pub(crate) struct ReplayOpening {
    opened_at: Result<i64>,
    history: Option<u64>,
}

impl ReplayOpening {
    pub(crate) fn begin(cx: &App) -> Self {
        let store = cx
            .try_global::<Storage>()
            .filter(|store| store.worker.is_some());
        Self {
            opened_at: database::now_ms(),
            history: store
                .filter(|store| store.config.should_save_match_history)
                .map(|store| store.history_revision),
        }
    }

    pub(crate) fn should_record(&self) -> bool {
        self.history.is_some()
    }

    pub(crate) fn accept(
        self,
        cx: &mut App,
        file: Option<ReplayFile>,
        record: Option<Arc<MatchRecord>>,
    ) {
        let Some(store) = cx.try_global::<Storage>() else {
            return;
        };
        let Some(record) = record.filter(|_| self.history == Some(store.history_revision)) else {
            return;
        };
        write(cx, "replay", Status::Recorded, move |db, profile| {
            save_opening(db, profile, &record, file.as_ref(), self.opened_at?)
        });
    }
}

impl ReplayFile {
    pub(crate) fn for_opening(path: &Path) -> Option<Self> {
        if !soular_replay_file::is_replay(path) || path.symlink_metadata().ok()?.is_symlink() {
            return None;
        }
        Self::read(path.canonicalize().ok()?)
    }
}
