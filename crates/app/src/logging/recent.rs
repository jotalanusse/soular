use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::SystemTime;

use tracing::field::{Field, Visit};
use tracing::{Event, Level, Subscriber};
use tracing_subscriber::Layer;
use tracing_subscriber::layer::Context;

use super::APP;

const LIMIT: usize = 10;

const FAILURES: &[(&str, &str)] = &[
    ("app.theme_failed", "Could not apply the desktop theme"),
    ("app.window_failed", "Could not open the desktop window"),
    ("app.toast_unavailable", "Could not show a notification"),
    ("artwork.failed", "Artwork operation failed"),
    ("catalog.unavailable", "Hero catalog unavailable"),
    (
        "diagnostics.process_unavailable",
        "Process monitor unavailable",
    ),
    (
        "picker.failed",
        "Could not open the file or directory chooser",
    ),
    ("replay.failed", "Could not load the replay"),
    ("replay.worker_panicked", "Replay worker panicked"),
    ("storage.failed", "Local database operation failed"),
    ("storage.watch_failed", "Replay directory operation failed"),
    (
        "storage.worker_failed",
        "Database worker stopped unexpectedly",
    ),
];

#[derive(Clone, Copy)]
pub(crate) struct ReportError {
    pub(crate) at: SystemTime,
    pub(crate) level: Level,
    pub(crate) event: &'static str,
    pub(crate) description: &'static str,
}

#[derive(Default)]
pub(super) struct RecentErrors(Mutex<VecDeque<ReportError>>);

impl<S: Subscriber> Layer<S> for RecentErrors {
    fn on_event(&self, event: &Event<'_>, _: Context<'_, S>) {
        let metadata = event.metadata();
        let level = *metadata.level();
        if level > Level::WARN || metadata.target().split("::").next() != Some(APP) {
            return;
        }
        let mut failure = Failure::default();
        event.record(&mut failure);
        let Some((event, description)) = failure.0 else {
            return;
        };
        let mut entries = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if entries.len() == LIMIT {
            entries.pop_front();
        }
        entries.push_back(ReportError {
            at: SystemTime::now(),
            level,
            event,
            description,
        });
    }
}

#[derive(Default)]
struct Failure(Option<(&'static str, &'static str)>);

impl Visit for Failure {
    fn record_str(&mut self, field: &Field, value: &str) {
        if field.name() == "event" {
            self.0 = FAILURES.iter().copied().find(|(code, _)| *code == value);
        }
    }

    fn record_debug(&mut self, _: &Field, _: &dyn std::fmt::Debug) {}
}

pub(crate) fn recent_errors() -> Vec<ReportError> {
    tracing::dispatcher::get_default(|subscriber| {
        let Some(errors) = subscriber.downcast_ref::<RecentErrors>() else {
            return Vec::new();
        };
        let entries = errors
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        entries.iter().rev().copied().collect()
    })
}
