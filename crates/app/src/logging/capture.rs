use std::cell::RefCell;
use std::sync::Once;

use serde_json::{Value, json};
use tracing::field::{Field, Visit};
use tracing::{Event, Subscriber};
use tracing_subscriber::Layer;
use tracing_subscriber::layer::{Context, SubscriberExt as _};

use super::{APP, LevelFilter, Targets};

static INSTALL: Once = Once::new();

thread_local! {
    static RECORDS: RefCell<Option<Vec<Value>>> = const { RefCell::new(None) };
}

struct Capture;

impl<S: Subscriber> Layer<S> for Capture {
    fn on_event(&self, event: &Event<'_>, _: Context<'_, S>) {
        RECORDS.with_borrow_mut(|records| {
            if let Some(records) = records {
                let mut fields = Fields(json!({"level": event.metadata().level().as_str()}));
                event.record(&mut fields);
                records.push(fields.0);
            }
        });
    }
}

struct Fields(Value);

impl Visit for Fields {
    fn record_i64(&mut self, field: &Field, value: i64) {
        self.0[field.name()] = value.into();
    }

    fn record_u64(&mut self, field: &Field, value: u64) {
        self.0[field.name()] = value.into();
    }

    fn record_u128(&mut self, field: &Field, value: u128) {
        self.0[field.name()] = json!(value);
    }

    fn record_bool(&mut self, field: &Field, value: bool) {
        self.0[field.name()] = value.into();
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        self.0[field.name()] = value.into();
    }

    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.0[field.name()] = format!("{value:?}").into();
    }
}

pub(crate) fn install() {
    INSTALL.call_once(|| {
        let subscriber = tracing_subscriber::registry()
            .with(Capture)
            .with(Targets::new().with_target(APP, LevelFilter::TRACE));
        tracing::subscriber::set_global_default(subscriber).unwrap();
    });
}

pub(crate) fn events(run: impl FnOnce()) -> Vec<Value> {
    install();
    assert!(RECORDS.replace(Some(Vec::new())).is_none());
    run();
    RECORDS.take().unwrap()
}

pub(crate) fn console() -> tracing::subscriber::DefaultGuard {
    tracing::subscriber::set_default(super::subscriber(
        super::levels(LevelFilter::INFO),
        std::io::sink,
    ))
}
