#[cfg(test)]
pub(crate) mod capture;
mod recent;
#[cfg(test)]
mod tests;

use std::ffi::OsStr;
use std::io;

use tracing::Subscriber;
use tracing_subscriber::filter::{LevelFilter, Targets};
use tracing_subscriber::fmt::{self, MakeWriter};
use tracing_subscriber::prelude::*;

pub(crate) use recent::{ReportError, recent_errors};

const APP: &str = env!("CARGO_CRATE_NAME");

pub(crate) fn init() {
    let setting = std::env::var_os("SOULAR_LOG");
    let filters = filters(setting.as_deref());
    let invalid = filters.is_none();
    let subscriber = subscriber(
        filters.unwrap_or_else(|| levels(LevelFilter::INFO)),
        io::stderr,
    );
    if subscriber.try_init().is_err() {
        tracing::warn!(
            event = "logging.install_failed",
            "could not install the desktop log subscriber"
        );
    } else if invalid {
        tracing::warn!(
            event = "logging.invalid_filter",
            "invalid SOULAR_LOG setting, using defaults"
        );
    }
}

#[cfg(all(test, feature = "history-bench"))]
pub(crate) fn benchmark() -> tracing::subscriber::DefaultGuard {
    let setting = std::env::var_os("SOULAR_LOG");
    let levels = filters(setting.as_deref()).unwrap_or_else(|| levels(LevelFilter::INFO));
    tracing::subscriber::set_default(subscriber(levels, io::sink))
}

fn filters(setting: Option<&OsStr>) -> Option<Targets> {
    let Some(setting) = setting else {
        return Some(levels(LevelFilter::INFO));
    };
    let setting = setting.to_str()?.trim();
    if setting.contains('=') {
        setting.parse().ok()
    } else if setting.is_empty() {
        None
    } else {
        setting.parse().ok().map(levels)
    }
}

fn levels(level: LevelFilter) -> Targets {
    Targets::new()
        .with_default(level.min(LevelFilter::WARN))
        .with_target(APP, level)
}

fn subscriber(
    filters: Targets,
    writer: impl for<'a> MakeWriter<'a> + Send + Sync + 'static,
) -> impl Subscriber + Send + Sync {
    tracing_subscriber::registry()
        .with(fmt::layer().with_ansi(false).with_writer(writer))
        .with(recent::RecentErrors::default())
        .with(filters)
}
