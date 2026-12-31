#[cfg(test)]
mod tests;

use std::cell::Cell;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use diesel::connection::{Instrumentation, InstrumentationEvent};
use diesel::{Connection as _, SqliteConnection};

use super::Result;

const SLOW_QUERY: Duration = Duration::from_millis(50);
const SLOW_REQUEST: Duration = Duration::from_millis(100);
static NEXT_REQUEST: AtomicU64 = AtomicU64::new(1);

thread_local! {
    static ACTIVE: Cell<Operation> = const { Cell::new(Operation::new("direct", 0)) };
}

pub(crate) struct Request {
    operation: &'static str,
    queued: Option<Instant>,
}

impl Request {
    pub(crate) fn new(operation: &'static str) -> Self {
        Self {
            operation,
            queued: tracing::enabled!(tracing::Level::WARN).then(Instant::now),
        }
    }

    pub(crate) fn run<T>(self, action: impl FnOnce() -> Result<T>) -> Result<T> {
        let Some(queued) = self.queued else {
            return action();
        };
        let started = Instant::now();
        let id = NEXT_REQUEST.fetch_add(1, Ordering::Relaxed);
        let _scope = Scope(ACTIVE.replace(Operation::new(self.operation, id)));
        let result = action();
        ACTIVE
            .get()
            .finish(started - queued, started.elapsed(), &result);
        result
    }
}

struct Scope(Operation);

impl Drop for Scope {
    fn drop(&mut self) {
        ACTIVE.set(self.0);
    }
}

#[derive(Clone, Copy)]
struct Operation {
    name: &'static str,
    id: u64,
    queries: u64,
}

impl Operation {
    const fn new(name: &'static str, id: u64) -> Self {
        Self {
            name,
            id,
            queries: 0,
        }
    }

    fn finish<T>(self, queue: Duration, execution: Duration, result: &Result<T>) {
        let success = result.is_ok();
        let total = queue + execution;
        let operation = self.name;
        let request_id = self.id;
        let query_count = self.queries;
        if total >= SLOW_REQUEST {
            tracing::warn!(
                event = "storage.slow",
                operation,
                request_id,
                query_count,
                success,
                queue_us = queue.as_micros(),
                execution_us = execution.as_micros(),
                total_us = total.as_micros(),
                "slow storage request"
            );
        } else {
            tracing::debug!(
                event = "storage.completed",
                operation,
                request_id,
                query_count,
                success,
                queue_us = queue.as_micros(),
                execution_us = execution.as_micros(),
                total_us = total.as_micros(),
                "storage request completed"
            );
        }
    }
}

#[derive(Default)]
struct QueryTimer {
    started: Option<Instant>,
    name: Option<&'static str>,
}

impl Instrumentation for QueryTimer {
    fn on_connection_event(&mut self, event: InstrumentationEvent<'_>) {
        if matches!(event, InstrumentationEvent::StartQuery { .. }) {
            self.started = Some(Instant::now());
        } else if let InstrumentationEvent::FinishQuery { error, .. } = event
            && let Some(start) = self.started.take()
        {
            finish_query(self.name.take(), start.elapsed(), error);
        }
    }
}

pub(super) fn install(connection: &mut SqliteConnection) {
    if !tracing::enabled!(tracing::Level::WARN) {
        return;
    }
    connection.set_instrumentation(QueryTimer::default());
}

pub(super) fn named<'a>(
    connection: &'a mut SqliteConnection,
    name: &'static str,
) -> &'a mut SqliteConnection {
    if let Some(timer) = connection
        .instrumentation()
        .as_any_mut()
        .downcast_mut::<QueryTimer>()
    {
        timer.name = Some(name);
    }
    connection
}

fn finish_query(
    query: Option<&'static str>,
    elapsed: Duration,
    error: Option<&diesel::result::Error>,
) {
    let success = error.is_none();
    let mut active = ACTIVE.get();
    active.queries += 1;
    ACTIVE.set(active);
    let operation = active.name;
    let request_id = active.id;
    let query_index = active.queries;
    if elapsed >= SLOW_QUERY {
        tracing::warn!(
            event = "storage.query_slow",
            operation,
            request_id,
            query_index,
            query,
            success,
            elapsed_us = elapsed.as_micros(),
            "slow database query"
        );
    } else {
        tracing::trace!(
            event = "storage.query",
            operation,
            request_id,
            query_index,
            query,
            success,
            elapsed_us = elapsed.as_micros(),
            "database query completed"
        );
    }
}
