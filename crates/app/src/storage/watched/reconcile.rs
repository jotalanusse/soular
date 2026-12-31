use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use gpui_kit::AsyncApp;

use super::{Analyzer, Directory, Discovery, Imported, State, backfill, imports};
use crate::database::{Result, watched};
use crate::library::model::ReplayFile;
use crate::storage::{configuration, request};

pub(super) const RESCAN: Duration = Duration::from_secs(60);
pub(super) const SETTLE: Duration = Duration::from_secs(2);
const BETWEEN_REPLAYS: Duration = Duration::from_millis(250);
const MAX_JOBS_PER_QUEUE: usize = 128;
const RETRY_DELAY: Duration = Duration::from_mins(15);

pub(super) type Retries = HashMap<(Vec<u8>, i64, i64), Instant>;

pub(super) enum Outcome {
    Saved,
    Deferred,
    Failed,
    Missing,
}

pub(super) struct Queue<T> {
    jobs: Vec<T>,
    pub(super) errors: usize,
}

impl ReplayFile {
    pub(super) fn signature(&self) -> (Vec<u8>, i64, i64) {
        (self.path_key.clone(), self.size_bytes, self.modified_ns)
    }
}

impl<T> Queue<T> {
    pub(super) fn push(&mut self, job: T) {
        if self.jobs.len() < MAX_JOBS_PER_QUEUE {
            self.jobs.push(job);
        }
    }

    async fn process(
        &mut self,
        cx: &AsyncApp,
        cancel: &AtomicBool,
        mut process: impl AsyncFnMut(T) -> Result<Outcome>,
    ) -> Result<usize> {
        let mut saved = 0;
        let mut jobs = self.jobs.drain(..).peekable();
        while let Some(job) = jobs.next() {
            if cancel.load(Ordering::Acquire) {
                break;
            }
            match process(job).await? {
                Outcome::Saved => {
                    saved += 1;
                    cx.update(|cx| cx.set_global(Imported));
                }
                Outcome::Failed => self.errors += 1,
                Outcome::Missing | Outcome::Deferred => {}
            }
            if jobs.peek().is_some() {
                cx.background_executor().timer(BETWEEN_REPLAYS).await;
            }
        }
        Ok(saved)
    }
}

impl<T> Default for Queue<T> {
    fn default() -> Self {
        Self {
            jobs: Vec::new(),
            errors: 0,
        }
    }
}

pub(super) async fn run(
    cx: &AsyncApp,
    discover: fn() -> Vec<PathBuf>,
    cancel: &Arc<AtomicBool>,
    analyzer: &Analyzer,
) {
    let mut retries = Retries::default();
    while !cancel.load(Ordering::Acquire) {
        retries.retain(|_, failed_at| failed_at.elapsed() < RETRY_DELAY);
        if let Err(error) = reconcile(cx, discover, cancel, analyzer, &mut retries).await {
            tracing::warn!(event = "storage.watch_failed", reason = ?error, "could not refresh replay queues");
        }
        cx.background_executor().timer(RESCAN).await;
    }
}

async fn directories(cx: &AsyncApp, discover: fn() -> Vec<PathBuf>) -> Result<Vec<Directory>> {
    let enabled = cx
        .update(|cx| {
            request(cx, "check_directory_discovery", |db, profile| {
                watched::should_discover(&mut db.connection, profile)
            })
        })
        .await?;
    let defaults = if enabled {
        cx.background_executor()
            .spawn(async move { discover() })
            .await
    } else {
        Vec::new()
    };
    let directories = cx
        .update(|cx| {
            request(cx, "watched_directories", move |db, profile| {
                watched::directories(&mut db.connection, profile, &defaults)
            })
        })
        .await?;
    cx.update(|cx| {
        let state = cx.global_mut::<State>();
        state.directories.clone_from(&directories);
        state.discovery = if enabled {
            Discovery::Enabled
        } else {
            Discovery::Disabled
        };
    });
    Ok(directories)
}

async fn reconcile(
    cx: &AsyncApp,
    discover: fn() -> Vec<PathBuf>,
    cancel: &Arc<AtomicBool>,
    analyzer: &Analyzer,
    retries: &mut Retries,
) -> Result<()> {
    let directories = directories(cx, discover).await?;
    let config = cx.update(|cx| configuration(cx));
    if !config.should_save_match_history {
        return Ok(());
    }
    let mut imported = 0;
    let mut updated = 0;
    let mut errors = 0;
    if config.should_process_directories {
        let mut imports = imports::pending(cx, &directories, cancel, retries).await?;
        if !imports.jobs.is_empty() {
            cx.background_executor().timer(SETTLE).await;
        }
        imported = imports
            .process(cx, cancel, async |download| {
                imports::process(cx, download, cancel, analyzer, retries).await
            })
            .await?;
        errors += imports.errors;
    }
    if config.should_backfill_matches {
        let mut backfill = backfill::pending(cx, &directories, cancel, retries).await?;
        updated = backfill
            .process(cx, cancel, async |job| {
                backfill::process(cx, job, cancel, analyzer, retries).await
            })
            .await?;
        errors += backfill.errors;
    }
    tracing::debug!(
        event = "storage.watched_scan",
        imported,
        updated,
        errors,
        "checked replay queues"
    );
    Ok(())
}
