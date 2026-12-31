use std::cell::Cell;
use std::fs::{self, File};
use std::sync::Arc;

use tracing::{Level, subscriber::with_default};

use soular_test_support::{TemporaryDirectory, TestResult};

use super::*;

#[test]
fn default_logs_show_app_lifecycle_and_dependency_warnings() -> TestResult {
    let dir = TemporaryDirectory::new("desktop-logging")?;
    let path = dir.path().join("events.log");
    let output = Arc::new(File::create(&path)?);
    let subscriber = subscriber(filters(None).unwrap(), output);
    with_default(subscriber, || {
        tracing::info!(
            event = "app.ready",
            elapsed_ms = 17,
            "desktop window opened"
        );
        tracing::debug!(event = "ui.page_changed", "workspace page changed");
        tracing::info!(target: "dependency", "verbose");
        tracing::warn!(target: "dependency", "driver warning");
    });
    let text = fs::read_to_string(path)?;
    assert_eq!(text.lines().count(), 2);
    assert!(text.contains("desktop window opened"));
    assert!(text.contains("event=\"app.ready\""));
    assert!(text.contains("elapsed_ms=17"));
    assert!(text.contains("driver warning"));
    assert!(!text.contains('\x1b'));
    Ok(())
}

#[test]
fn log_levels_allow_scoped_diagnostics_and_reject_invalid_settings() {
    let debug = filters(Some(OsStr::new("debug"))).unwrap();
    assert!(debug.would_enable("soular_app::replay", &Level::DEBUG));
    assert!(!debug.would_enable("wgpu", &Level::INFO));
    let selected = filters(Some(OsStr::new("off,soular_app::replay=debug"))).unwrap();
    assert!(selected.would_enable("soular_app::replay::load", &Level::DEBUG));
    assert!(!selected.would_enable("soular_app::app", &Level::ERROR));
    assert!(!selected.would_enable("gpui", &Level::ERROR));
    for invalid in ["", "   ", "debg", "soular_app=typo"] {
        assert!(filters(Some(OsStr::new(invalid))).is_none());
    }
}

#[test]
fn filtered_events_skip_evaluating_fields() {
    let evaluated = Cell::new(false);
    let subscriber = subscriber(filters(Some(OsStr::new("off"))).unwrap(), io::sink);
    with_default(subscriber, || {
        tracing::error!(
            event = "test.filtered",
            value = {
                evaluated.set(true);
                17
            },
            "disabled event"
        );
    });
    assert!(!evaluated.get());
}

#[test]
fn report_errors_keep_only_reviewed_failures_visible_in_the_console() {
    let subscriber = subscriber(filters(None).unwrap(), io::sink);
    with_default(subscriber, || {
        tracing::error!(
            event = "artwork.failed",
            path = "private.dem",
            "private path"
        );
        tracing::warn!(event = "replay.failed", reason = "private", "private name");
        tracing::error!(target: "dependency", event = "replay.failed", "external");
        tracing::warn!(event = "storage.slow", "slow query");
        tracing::error!(event = "private", "unreviewed");
        tracing::info!(event = "replay.failed", "informational");
        let errors = recent_errors();
        assert_eq!(errors.len(), 2);
        assert_eq!(errors[0].event, "replay.failed");
        assert_eq!(errors[0].level, Level::WARN);
        assert_eq!(errors[1].event, "artwork.failed");
        assert_eq!(errors[1].level, Level::ERROR);
        assert!(errors.iter().all(|e| !e.description.contains("private")));
    });
    let disabled = super::subscriber(levels(LevelFilter::OFF), io::sink);
    with_default(disabled, || {
        tracing::error!(event = "artwork.failed", "filtered");
        assert!(recent_errors().is_empty());
    });
}

#[test]
fn report_errors_evict_the_oldest_failure_and_preserve_existing_snapshots() {
    let subscriber = subscriber(levels(LevelFilter::WARN), io::sink);
    with_default(subscriber, || {
        tracing::error!(event = "storage.worker_failed");
        let before = recent_errors();
        for _ in 0..10 {
            tracing::warn!(event = "storage.failed");
        }
        assert_eq!(before.len(), 1);
        assert_eq!(before[0].event, "storage.worker_failed");
        let after = recent_errors();
        assert_eq!(after.len(), 10);
        assert!(after.iter().all(|e| e.event == "storage.failed"));
    });
}
