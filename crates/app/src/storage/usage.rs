use gpui_kit::App;

use super::{directory, request};
use crate::database::{
    DatabaseError, Result,
    replays::Recording,
    usage::{self, REPLAY_BATCH},
};

#[derive(Default)]
pub(crate) struct DiskUsage {
    pub(crate) replay_bytes: u64,
    pub(crate) database_bytes: u64,
    pub(crate) backup_bytes: u64,
}

impl DiskUsage {
    fn measure(mut self, locations: Vec<Recording>) -> Result<Self> {
        for location in locations {
            if location.is_present() {
                let size =
                    u64::try_from(location.size_bytes).map_err(|_| DatabaseError::InvalidData)?;
                self.replay_bytes = self.replay_bytes.saturating_add(size);
            }
        }
        Ok(self)
    }
}

pub(crate) fn disk_usage(cx: &App) -> impl Future<Output = Result<DiskUsage>> + use<> {
    let root = directory(cx).map(std::path::Path::to_owned);
    let mut pending = batch(cx, Vec::new());
    let cx = cx.to_async();
    async move {
        let mut usage = DiskUsage::default();
        loop {
            let locations = pending.await?;
            let next = if locations.len() == REPLAY_BATCH {
                locations.last().map(|location| location.path_key.clone())
            } else {
                None
            };
            usage = cx
                .background_executor()
                .spawn(async move { usage.measure(locations) })
                .await?;
            let Some(key) = next else {
                break;
            };
            pending = cx.update(|cx| batch(cx, key));
        }
        let root = root.ok_or(DatabaseError::Disconnected)?;
        (usage.database_bytes, usage.backup_bytes) = cx
            .background_executor()
            .spawn(async move { usage::database_and_backup_sizes(&root) })
            .await?;
        Ok(usage)
    }
}

fn batch(cx: &App, after_key: Vec<u8>) -> impl Future<Output = Result<Vec<Recording>>> + use<> {
    request(cx, "replay_storage_usage", move |db, profile| {
        usage::replays(&mut db.connection, profile, &after_key)
    })
}
