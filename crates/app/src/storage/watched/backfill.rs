use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use gpui_kit::AsyncApp;

use super::reconcile::{Outcome, Queue, Retries};
use super::{Analyzer, Directory};
use crate::database::{DatabaseError, Result, replays::Recording, watched::backfill};
use crate::library::model::ReplayFile;
use crate::storage::request;

pub(super) struct Job {
    candidates: Vec<(Recording, ReplayFile)>,
}

pub(super) async fn pending(
    cx: &AsyncApp,
    directories: &[Directory],
    cancel: &Arc<AtomicBool>,
    retries: &Retries,
) -> Result<Queue<Job>> {
    let directories = directories.to_vec();
    let matches = cx
        .update(|cx| {
            request(cx, "pending_backfill", move |db, profile| {
                backfill::pending(&mut db.connection, profile, &directories)
            })
        })
        .await?;
    let retries = retries.clone();
    let cancel = cancel.clone();
    Ok(cx
        .background_executor()
        .spawn(async move {
            let mut queue = Queue::default();
            for game in matches {
                if cancel.load(Ordering::Acquire) {
                    break;
                }
                let mut candidates = Vec::new();
                let mut retrying = false;
                for file in game.files {
                    if let Some(observed) = file.candidate() {
                        if retries.contains_key(&observed.signature()) {
                            retrying = true;
                        } else {
                            candidates.push((file, observed));
                        }
                    }
                }
                if !candidates.is_empty() {
                    queue.push(Job { candidates });
                } else if retrying {
                    queue.errors += 1;
                }
            }
            queue
        })
        .await)
}

pub(super) async fn process(
    cx: &AsyncApp,
    job: Job,
    cancel: &Arc<AtomicBool>,
    analyzer: &Analyzer,
    retries: &mut Retries,
) -> Result<Outcome> {
    let mut outcome = Outcome::Missing;
    for (file, observed) in job.candidates {
        if cancel.load(Ordering::Acquire) {
            return Ok(Outcome::Deferred);
        }
        let key = observed.signature();
        match restore(cx, file, observed, cancel, analyzer).await {
            Ok(Outcome::Failed) | Err(DatabaseError::InvalidData) => {
                retries.insert(key, Instant::now());
                outcome = Outcome::Failed;
            }
            Ok(Outcome::Missing) => {}
            result => return result,
        }
    }
    Ok(outcome)
}

async fn restore(
    cx: &AsyncApp,
    file: Recording,
    observed: ReplayFile,
    cancel: &Arc<AtomicBool>,
    analyzer: &Analyzer,
) -> Result<Outcome> {
    let canceled = cancel.clone();
    let analyzer = analyzer.clone();
    let result = cx
        .background_executor()
        .spawn(async move {
            let Ok(observed) = observed.hashed(&canceled) else {
                return Err(Outcome::Failed);
            };
            let Some(observed) = observed else {
                return Err(Outcome::Missing);
            };
            if observed
                .sha256
                .is_none_or(|digest| digest.as_slice() != file.sha256)
            {
                return Err(Outcome::Failed);
            }
            let record = analyzer.read(&observed, &canceled);
            if !observed.unchanged() {
                return Err(Outcome::Missing);
            }
            Ok((file, observed, record.ok_or(Outcome::Failed)?))
        })
        .await;
    let (file, observed, record) = match result {
        Ok(data) => data,
        Err(outcome) => return Ok(outcome),
    };
    let canceled = cancel.clone();
    let saved = cx
        .update(|cx| {
            request(cx, "finish_backfill", move |db, profile| {
                if canceled.load(Ordering::Acquire) {
                    return Ok(false);
                }
                backfill::finish(&mut db.connection, profile, &file, &observed, &record)
            })
        })
        .await?;
    Ok(if saved {
        Outcome::Saved
    } else {
        Outcome::Deferred
    })
}
