mod opening;
pub(crate) mod replays;
#[cfg(test)]
pub(crate) mod tests;
mod usage;
pub(crate) mod watched;
mod worker;

use std::path::{Path, PathBuf};

use gpui_kit::{App, Global};

use crate::configuration::{Change, Configuration};
use crate::database::{self, Database, DatabaseError, Result, history, preferences};
use crate::library::model::{MatchRecord, ReplayFile};
use worker::Worker;

pub(crate) use opening::ReplayOpening;
pub(crate) use usage::{DiskUsage, disk_usage};

#[derive(Clone, Copy)]
pub(crate) enum Status {
    Ready,
    Recorded,
    BackupSaved,
    Failed(DatabaseError),
}

impl Status {
    pub(crate) fn message(self) -> Option<&'static str> {
        Some(match self {
            Self::Ready | Self::Recorded => return None,
            Self::BackupSaved => "Backup saved",
            Self::Failed(DatabaseError::InUse) => {
                "Another instance has the library open. Changes are temporary."
            }
            Self::Failed(DatabaseError::Unsupported) => {
                "This database needs a different version of Soular. Changes are temporary."
            }
            Self::Failed(DatabaseError::Unrecognized | DatabaseError::InvalidData) => {
                "The database could not be verified. Check your backup."
            }
            Self::Failed(DatabaseError::Backup) => {
                "Backup failed. Choose a new filename and check available space."
            }
            Self::Failed(DatabaseError::Migration) => {
                "Database upgrade failed. Changes are temporary."
            }
            Self::Failed(DatabaseError::Busy) => "The database is busy. A change was not saved.",
            Self::Failed(_) => "Could not save local data. Check permissions and available space.",
        })
    }
}

impl Global for Status {}

pub(crate) struct PreferencesSaved;

impl Global for PreferencesSaved {}

#[derive(Default)]
struct Storage {
    worker: Option<Worker>,
    watcher: Option<watched::Watcher>,
    config: Configuration,
    history_revision: u64,
    preference_revision: u64,
    has_unsaved_preferences: bool,
}

impl Global for Storage {}

pub(crate) fn status(cx: &App) -> Status {
    cx.try_global::<Status>()
        .copied()
        .unwrap_or(Status::Failed(DatabaseError::Disconnected))
}

pub(crate) fn configuration(cx: &App) -> Configuration {
    cx.try_global::<Storage>()
        .map_or_else(Configuration::default, |store| store.config.clone())
}

pub(crate) fn directory(cx: &App) -> Option<&Path> {
    Some(&cx.try_global::<Storage>()?.worker.as_ref()?.root)
}

pub(crate) fn is_available(cx: &App) -> bool {
    cx.try_global::<Storage>()
        .is_some_and(|store| store.worker.is_some())
}

pub(crate) fn start(cx: &mut App, ready: impl FnOnce(&mut App) + 'static) {
    cx.spawn(async move |cx| {
        let result = match database::directory() {
            Ok(path) => Worker::open(path).await,
            Err(error) => Err(error),
        };
        cx.update(|cx| {
            install(cx, result);
            ready(cx);
            watched::start(cx);
        });
    })
    .detach();
}

pub(crate) fn request<
    T: Send + 'static,
    F: FnOnce(&mut Database, &str) -> Result<T> + Send + 'static,
>(
    cx: &App,
    operation: &'static str,
    action: F,
) -> impl Future<Output = Result<T>> + use<T, F> {
    let response = cx
        .try_global::<Storage>()
        .and_then(|store| store.worker.as_ref())
        .ok_or_else(|| match status(cx) {
            Status::Failed(error) => error,
            Status::Ready | Status::Recorded | Status::BackupSaved => DatabaseError::Disconnected,
        })
        .and_then(|worker| worker.submit(operation, action));
    async move {
        response?
            .recv()
            .await
            .map_err(|_| DatabaseError::Disconnected)?
    }
}

pub(crate) fn update(cx: &mut App, change: &Change) {
    if !cx.has_global::<Storage>() {
        return;
    }
    let store = cx.global_mut::<Storage>();
    if !change.apply(&mut store.config) {
        return;
    }
    if matches!(change, Change::SaveMatchHistory(false)) {
        store.history_revision += 1;
    }
    save_preferences(cx);
    if matches!(
        change,
        Change::SaveMatchHistory(_) | Change::ProcessDirectories(_) | Change::BackfillMatches(_)
    ) {
        watched::restart(cx);
    }
}

pub(crate) fn has_unsaved_preferences(cx: &App) -> bool {
    cx.try_global::<Storage>()
        .is_some_and(|store| store.has_unsaved_preferences)
}

pub(crate) fn save_preferences(cx: &mut App) {
    if !is_available(cx) {
        return;
    }
    let store = cx.global_mut::<Storage>();
    store.preference_revision += 1;
    let revision = store.preference_revision;
    let config = store.config.clone();
    let result = request(cx, "preferences", move |db, profile| {
        preferences::save(&mut db.connection, profile, &config)
    });
    cx.spawn(async move |cx| {
        let result = result.await;
        cx.update(|cx| {
            let store = cx.global_mut::<Storage>();
            if revision != store.preference_revision {
                return;
            }
            let retry = store.has_unsaved_preferences;
            store.has_unsaved_preferences = result.is_err();
            match result {
                Ok(()) => {
                    tracing::debug!(
                        event = "storage.saved",
                        operation = "preferences",
                        "local changes saved"
                    );
                    if retry {
                        cx.set_global(Status::Ready);
                        watched::restart(cx);
                    } else {
                        cx.set_global(PreferencesSaved);
                    }
                }
                Err(error) => failure(cx, "preferences", error),
            }
        });
    })
    .detach();
}

pub(crate) fn export_backup(cx: &mut App) {
    let directory = directories::UserDirs::new()
        .map_or_else(|| PathBuf::from("."), |dirs| dirs.home_dir().to_owned());
    let destination = cx.prompt_for_new_path(&directory, Some("soular-backup.sqlite3"));
    cx.spawn(async move |cx| match destination.await {
        Ok(Ok(Some(path))) => cx.update(|cx| {
            write(cx, "backup", Status::BackupSaved, move |db, _| {
                db.export(&path)
            });
        }),
        Ok(Ok(None)) => {}
        _ => cx.update(|cx| failure(cx, "backup", DatabaseError::Backup)),
    })
    .detach();
}

fn install(cx: &mut App, result: Result<(Worker, Configuration)>) {
    let store = match result {
        Ok((worker, config)) => {
            tracing::info!(
                event = "storage.opened",
                sqlite_version = libsqlite3_sys::SQLITE_VERSION_NUMBER,
                "local database ready"
            );
            cx.set_global(Status::Ready);
            cx.on_app_quit(|cx| {
                cx.global_mut::<Storage>().watcher = None;
                if let Some(worker) = cx.global_mut::<Storage>().worker.take() {
                    worker.shutdown();
                }
                std::future::ready(())
            })
            .detach();
            Storage {
                worker: Some(worker),
                config,
                ..Storage::default()
            }
        }
        Err(error) => {
            failure(cx, "open", error);
            Storage::default()
        }
    };
    cx.set_global(store);
}

fn failure(cx: &mut App, operation: &'static str, error: DatabaseError) {
    tracing::warn!(event="storage.failed", operation, reason=?error, "local database operation failed");
    cx.set_global(Status::Failed(error));
}

fn write(
    cx: &mut App,
    operation: &'static str,
    success: Status,
    action: impl FnOnce(&mut Database, &str) -> Result<()> + Send + 'static,
) {
    if !is_available(cx) {
        return;
    }
    let result = request(cx, operation, action);
    cx.spawn(async move |cx| {
        let result = result.await;
        cx.update(|cx| match result {
            Ok(()) => {
                tracing::debug!(event = "storage.saved", operation, "local changes saved");
                cx.set_global(success);
            }
            Err(error) => failure(cx, operation, error),
        });
    })
    .detach();
}

fn save_opening(
    db: &mut Database,
    profile: &str,
    record: &MatchRecord,
    file: Option<&ReplayFile>,
    opened_at: i64,
) -> Result<()> {
    db.connection.immediate_transaction(|connection| {
        let id = history::record(connection, profile, record, &database::new_id(), opened_at)?;
        if let (Some(id), Some(file)) = (id, file) {
            database::watched::files::save_opened(connection, profile, &id, file, opened_at)?;
        }
        Ok(())
    })
}
