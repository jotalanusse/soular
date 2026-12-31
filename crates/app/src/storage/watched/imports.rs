use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use gpui_kit::AsyncApp;

use super::reconcile::{Outcome, Queue, Retries};
use super::{Analyzer, Directory, scan::Scan};
use crate::database::{
    DatabaseError, Result,
    watched::files::{self, Import},
};
use crate::library::model::{MatchRecord, ReplayFile};
use crate::storage::request;

const BATCH_PAUSE: Duration = Duration::from_millis(25);

pub(super) struct Download {
    directory: String,
    file: ReplayFile,
}

enum Prepared {
    Linked(String),
    Analyzed(Box<MatchRecord>),
    Failed,
}

impl Prepared {
    fn as_import(&self) -> Import<'_> {
        match self {
            Self::Analyzed(record) => Import::Analyzed(record),
            Self::Linked(id) => Import::Linked(id),
            Self::Failed => Import::Failed,
        }
    }
}

pub(super) async fn pending(
    cx: &AsyncApp,
    directories: &[Directory],
    cancel: &Arc<AtomicBool>,
    retries: &Retries,
) -> Result<Queue<Download>> {
    let mut queue = Queue::default();
    for directory in directories {
        if cancel.load(Ordering::Acquire) {
            break;
        }
        scan_directory(cx, directory, cancel, &mut queue, retries).await?;
    }
    Ok(queue)
}

pub(super) async fn process(
    cx: &AsyncApp,
    download: Download,
    cancel: &Arc<AtomicBool>,
    analyzer: &Analyzer,
    retries: &mut Retries,
) -> Result<Outcome> {
    let key = download.file.signature();
    let canceled = cancel.clone();
    let file = match cx
        .background_executor()
        .spawn(async move { download.file.hashed(&canceled) })
        .await
    {
        Ok(Some(file)) => file,
        Ok(None) => return Ok(Outcome::Deferred),
        Err(_) => {
            retries.insert(key, Instant::now());
            return Ok(Outcome::Failed);
        }
    };
    let Some((file, prepared)) = prepare(cx, file, cancel, analyzer).await? else {
        return Ok(Outcome::Deferred);
    };
    let id = download.directory;
    let canceled = cancel.clone();
    let failed = matches!(prepared, Prepared::Failed);
    let saved = cx
        .update(|cx| {
            request(cx, "finish_replay_import", move |db, profile| {
                if canceled.load(Ordering::Acquire) {
                    return Ok(false);
                }
                let result = files::finish(
                    &mut db.connection,
                    profile,
                    &id,
                    &file,
                    prepared.as_import(),
                );
                if matches!(prepared, Prepared::Analyzed(_))
                    && matches!(result, Err(DatabaseError::InvalidData))
                {
                    files::finish(&mut db.connection, profile, &id, &file, Import::Failed)?;
                }
                result
            })
        })
        .await;
    match saved {
        Ok(true) => Ok(Outcome::Saved),
        Ok(false) if failed => Ok(Outcome::Failed),
        Ok(false) => Ok(Outcome::Deferred),
        Err(DatabaseError::InvalidData) => Ok(Outcome::Failed),
        Err(error) => Err(error),
    }
}

async fn scan_directory(
    cx: &AsyncApp,
    directory: &Directory,
    cancel: &Arc<AtomicBool>,
    queue: &mut Queue<Download>,
    retries: &Retries,
) -> Result<()> {
    let executor = cx.background_executor();
    let path = directory.path.clone();
    let mut scan = match executor.spawn(async move { Scan::open(&path) }).await {
        Ok(scan) => scan,
        Err(error) if directory.is_automatic && error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(());
        }
        Err(_) => {
            queue.errors += 1;
            return Ok(());
        }
    };
    while !cancel.load(Ordering::Acquire) {
        let canceled = cancel.clone();
        let (next, batch) = executor
            .spawn(async move {
                let batch = scan.next_batch(&canceled);
                (scan, batch)
            })
            .await;
        scan = next;
        queue.errors += batch.unreadable;
        if !batch.files.is_empty() {
            let id = directory.id.clone();
            let pending = cx
                .update(|cx| {
                    request(cx, "pending_replays", move |db, _| {
                        files::pending(&mut db.connection, &id, batch.files)
                    })
                })
                .await?;
            queue.errors += pending.failed;
            for file in pending.files {
                if retries.contains_key(&file.signature()) {
                    queue.errors += 1;
                    continue;
                }
                queue.push(Download {
                    directory: directory.id.clone(),
                    file,
                });
            }
        }
        if batch.is_done {
            break;
        }
        executor.timer(BATCH_PAUSE).await;
    }
    Ok(())
}

async fn prepare(
    cx: &AsyncApp,
    file: ReplayFile,
    cancel: &Arc<AtomicBool>,
    analyzer: &Analyzer,
) -> Result<Option<(ReplayFile, Prepared)>> {
    let analyzer = analyzer.clone();
    let (file, identical, hint) = cx
        .update(|cx| {
            request(cx, "identify_replay", move |db, profile| {
                let identical = files::identical(&mut db.connection, profile, &file)?;
                let hint = if identical.is_none() {
                    files::named_match(&mut db.connection, profile, &file)?
                } else {
                    None
                };
                Ok((file, identical, hint))
            })
        })
        .await?;
    let canceled = cancel.clone();
    Ok(cx
        .background_executor()
        .spawn(async move {
            if canceled.load(Ordering::Acquire) {
                return None;
            }
            let linked = identical.or_else(|| {
                hint.filter(|source| file.matches(source))
                    .map(|source| source.match_id)
            });
            let result = match linked {
                Some(id) => Prepared::Linked(id),
                None => analyzer
                    .read(&file, &canceled)
                    .map_or(Prepared::Failed, |record| {
                        Prepared::Analyzed(Box::new(record))
                    }),
            };
            (file.unchanged() && !canceled.load(Ordering::Acquire)).then_some((file, result))
        })
        .await)
}
