mod backfill;
mod discovery;
mod imports;
mod reconcile;
mod scan;
#[cfg(test)]
mod tests;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use gpui_kit::{App, AppContext as _, Global, Task};

use super::{Storage, request};
use crate::database::watched::{self, Change};

pub(crate) use crate::database::watched::Directory;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Discovery {
    #[default]
    Checking,
    Disabled,
    Enabled,
}

impl Discovery {
    pub(crate) fn is_enabled(self) -> bool {
        self == Self::Enabled
    }
}

#[derive(Default)]
pub(crate) struct State {
    pub(crate) discovery: Discovery,
    pub(crate) directories: Vec<Directory>,
    pub(crate) edit_error: Option<&'static str>,
    pub(crate) is_busy: bool,
}

impl Global for State {}

pub(crate) struct Imported;

impl Global for Imported {}

pub(super) struct Watcher {
    discover: fn() -> Vec<PathBuf>,
    analyzer: Analyzer,
    session: Option<Session>,
}

#[derive(Clone, Default)]
struct Analyzer(Arc<Mutex<()>>);

impl Analyzer {
    fn read(
        &self,
        file: &crate::library::model::ReplayFile,
        canceled: &AtomicBool,
    ) -> Option<crate::library::model::MatchRecord> {
        let _guard = self.0.lock().ok()?;
        std::panic::catch_unwind(|| crate::replay::import_record(&file.path, canceled))
            .unwrap_or_default()
    }
}

struct Session {
    canceled: Arc<AtomicBool>,
    _task: Task<()>,
}

impl Drop for Session {
    fn drop(&mut self) {
        self.canceled.store(true, Ordering::Release);
    }
}

pub(crate) fn add(cx: &mut App, path: PathBuf) {
    if !begin_edit(cx) {
        return;
    }
    let normalized = cx.background_spawn(async move { discovery::normalize(&path) });
    cx.spawn(async move |cx| {
        let path = normalized.await;
        cx.update(|cx| {
            if let Some(path) = path {
                save(cx, Change::Add(path));
            } else {
                let state = cx.global_mut::<State>();
                state.is_busy = false;
                state.edit_error = Some("Choose an accessible directory below the drive root.");
            }
        });
    })
    .detach();
}

pub(crate) fn remove(cx: &mut App, id: String) {
    if begin_edit(cx) {
        save(cx, Change::Remove(id));
    }
}

pub(crate) fn toggle_discovery(cx: &mut App) {
    let Some(discovery) = cx.try_global::<State>().map(|state| state.discovery) else {
        return;
    };
    if discovery != Discovery::Checking && begin_edit(cx) {
        save(cx, Change::Discover(!discovery.is_enabled()));
    }
}

pub(crate) fn scan_now(cx: &mut App) {
    if can_edit(cx) {
        restart(cx);
    }
}

pub(super) fn start(cx: &mut App) {
    if super::is_available(cx) {
        install(cx, discovery::defaults);
    }
}

pub(super) fn restart(cx: &mut App) {
    let store = cx.global_mut::<Storage>();
    let Some(watcher) = &mut store.watcher else {
        return;
    };
    watcher.session = None;
    let discover = watcher.discover;
    let analyzer = watcher.analyzer.clone();
    let canceled = Arc::new(AtomicBool::new(false));
    let cancel = canceled.clone();
    let task = cx.spawn(async move |cx| {
        reconcile::run(cx, discover, &cancel, &analyzer).await;
    });
    if let Some(watcher) = &mut cx.global_mut::<Storage>().watcher {
        watcher.session = Some(Session {
            canceled,
            _task: task,
        });
    }
}

fn install(cx: &mut App, discover: fn() -> Vec<PathBuf>) {
    cx.set_global(State::default());
    cx.global_mut::<Storage>().watcher = Some(Watcher {
        discover,
        analyzer: Analyzer::default(),
        session: None,
    });
    restart(cx);
}

fn can_edit(cx: &App) -> bool {
    super::is_available(cx) && cx.try_global::<State>().is_some_and(|state| !state.is_busy)
}

fn begin_edit(cx: &mut App) -> bool {
    if !can_edit(cx) {
        return false;
    }
    cx.global_mut::<State>().is_busy = true;
    true
}

fn save(cx: &mut App, change: Change) {
    let is_removal = matches!(change, Change::Remove(_));
    if let Some(watcher) = &mut cx.global_mut::<Storage>().watcher {
        watcher.session = None;
    }
    let result = request(cx, "change_watched_directory", move |db, profile| {
        db.connection
            .immediate_transaction(|connection| watched::change(connection, profile, change))
    });
    cx.spawn(async move |cx| {
        let result = result.await;
        cx.update(|cx| {
            let state = cx.global_mut::<State>();
            state.is_busy = false;
            state.edit_error = result.err().map(|error| {
                tracing::warn!(event = "storage.watch_failed", reason = ?error, "could not save watched directory changes");
                "Could not save the directory change. Check permissions and available space, then try again."
            });
            if state.edit_error.is_none() && is_removal {
                cx.set_global(Imported);
            }
            restart(cx);
        });
    })
    .detach();
}
