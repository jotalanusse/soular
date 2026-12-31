use std::cell::Cell;
use std::marker::PhantomData;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

use crate::memory::available_memory_bytes;
use crate::{JobsError, ResourceLimits};

const AVAILABLE_MEMORY_POLL_INTERVAL: Duration = Duration::from_millis(250);

thread_local! {
    static HELD_PERMIT_COUNT: Cell<usize> = const { Cell::new(0) };
}

/// Admits as many tasks at once as the job count allows, and holds a task back while
/// the memory estimates of the admitted tasks and its own exceed the memory limit, or
/// while the system has less memory available than its estimate. A task that fits no
/// limit is still admitted when nothing else is. Every scan of a process shares one
/// pool ([`Pool::shared`]), so tests that run at once share one budget.
#[derive(Debug)]
pub struct Pool {
    limits: ResourceLimits,
    available_memory_bytes: fn() -> Option<u64>,
    admitted: Mutex<Admitted>,
    released: Condvar,
}

impl Pool {
    pub fn new(limits: ResourceLimits) -> Self {
        Self::with_memory_reading(limits, available_memory_bytes)
    }

    /// The pool of this process, with the limits of the environment.
    pub fn shared() -> Result<&'static Self, JobsError> {
        static SHARED: OnceLock<Result<Pool, JobsError>> = OnceLock::new();
        SHARED
            .get_or_init(|| ResourceLimits::from_environment().map(Self::new))
            .as_ref()
            .map_err(Clone::clone)
    }

    pub fn limits(&self) -> ResourceLimits {
        self.limits
    }

    /// Waits until one task with this estimate may run, and admits it until the permit
    /// is dropped. A thread that already holds a permit gets another at once, and it
    /// counts as the same task.
    pub fn acquire(&self, estimate_bytes: u64) -> Permit<'_> {
        let admitted_bytes = (HELD_PERMIT_COUNT.get() == 0).then(|| {
            self.admit(estimate_bytes);
            estimate_bytes
        });
        HELD_PERMIT_COUNT.set(HELD_PERMIT_COUNT.get() + 1);
        Permit {
            pool: self,
            admitted_bytes,
            thread: PhantomData,
        }
    }

    /// Runs `task` on every item, each under its own permit, and returns the results
    /// in the order of `items`. A free thread takes the next item. A panic in a task
    /// stops the items not yet started and is resumed in the caller. A scan started
    /// by a thread that holds a permit runs on that thread, one item at a time.
    pub fn map<Item: Sync, Output: Send>(
        &self,
        items: &[Item],
        estimate_bytes: impl Fn(&Item) -> u64 + Sync,
        task: impl Fn(&Item) -> Output + Sync,
    ) -> Vec<Output> {
        self.run(items, estimate_bytes, task, &AtomicBool::new(false))
    }

    /// Runs `task` as [`map`](Self::map) does until one fails: the items not yet
    /// started are then skipped, and the failure of the earliest item that ran is
    /// returned.
    pub fn try_map<Item: Sync, Output: Send, Failure: Send>(
        &self,
        items: &[Item],
        estimate_bytes: impl Fn(&Item) -> u64 + Sync,
        task: impl Fn(&Item) -> Result<Output, Failure> + Sync,
    ) -> Result<Vec<Output>, Failure> {
        let has_failed = AtomicBool::new(false);
        let run_task = |item: &Item| {
            let result = task(item);
            if result.is_err() {
                has_failed.store(true, Ordering::Relaxed);
            }
            result
        };
        self.run(items, estimate_bytes, run_task, &has_failed)
            .into_iter()
            .collect()
    }

    fn run<Item: Sync, Output: Send>(
        &self,
        items: &[Item],
        estimate_bytes: impl Fn(&Item) -> u64 + Sync,
        task: impl Fn(&Item) -> Output + Sync,
        has_stopped: &AtomicBool,
    ) -> Vec<Output> {
        if HELD_PERMIT_COUNT.get() > 0 {
            return items
                .iter()
                .take_while(|_| !has_stopped.load(Ordering::Relaxed))
                .map(task)
                .collect();
        }
        let next_position = AtomicUsize::new(0);
        let work = || {
            let mut outputs = Vec::new();
            while !has_stopped.load(Ordering::Relaxed) {
                let position = next_position.fetch_add(1, Ordering::Relaxed);
                let Some(item) = items.get(position) else {
                    break;
                };
                let _permit = self.acquire(estimate_bytes(item));
                let _stop = StopOnPanic(has_stopped);
                outputs.push((position, task(item)));
            }
            outputs
        };
        let worker_count = self.limits.job_count.get().min(items.len());
        let mut outputs = std::thread::scope(|scope| {
            let workers: Vec<_> = (0..worker_count).map(|_| scope.spawn(work)).collect();
            let mut outputs = Vec::with_capacity(items.len());
            let mut first_panic = None;
            for worker in workers {
                match worker.join() {
                    Ok(worker_outputs) => outputs.extend(worker_outputs),
                    Err(panic) => {
                        first_panic.get_or_insert(panic);
                    }
                }
            }
            if let Some(panic) = first_panic {
                std::panic::resume_unwind(panic);
            }
            outputs
        });
        outputs.sort_unstable_by_key(|(position, _)| *position);
        outputs.into_iter().map(|(_, output)| output).collect()
    }

    fn with_memory_reading(
        limits: ResourceLimits,
        available_memory_bytes: fn() -> Option<u64>,
    ) -> Self {
        Self {
            limits,
            available_memory_bytes,
            admitted: Mutex::default(),
            released: Condvar::new(),
        }
    }

    fn admit(&self, estimate_bytes: u64) {
        let mut admitted = self.lock();
        loop {
            let fits_the_limits = admitted.task_count < self.limits.job_count.get()
                && self.limits.memory_limit_bytes.is_none_or(|limit| {
                    admitted.estimate_bytes.saturating_add(estimate_bytes) <= limit
                });
            let is_available = || {
                (self.available_memory_bytes)().is_none_or(|available| available >= estimate_bytes)
            };
            if admitted.task_count == 0 || fits_the_limits && is_available() {
                break;
            }
            admitted = if fits_the_limits {
                self.released
                    .wait_timeout(admitted, AVAILABLE_MEMORY_POLL_INTERVAL)
                    .unwrap_or_else(PoisonError::into_inner)
                    .0
            } else {
                self.released
                    .wait(admitted)
                    .unwrap_or_else(PoisonError::into_inner)
            };
        }
        admitted.task_count += 1;
        admitted.estimate_bytes = admitted.estimate_bytes.saturating_add(estimate_bytes);
    }

    fn release(&self, estimate_bytes: u64) {
        let mut admitted = self.lock();
        admitted.task_count -= 1;
        admitted.estimate_bytes = admitted.estimate_bytes.saturating_sub(estimate_bytes);
        drop(admitted);
        self.released.notify_all();
    }

    fn lock(&self) -> MutexGuard<'_, Admitted> {
        self.admitted.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// One admitted task. It belongs to the thread that acquired it.
#[derive(Debug)]
pub struct Permit<'pool> {
    pool: &'pool Pool,
    admitted_bytes: Option<u64>,
    thread: PhantomData<*const ()>,
}

impl Drop for Permit<'_> {
    fn drop(&mut self) {
        HELD_PERMIT_COUNT.set(HELD_PERMIT_COUNT.get() - 1);
        if let Some(admitted_bytes) = self.admitted_bytes {
            self.pool.release(admitted_bytes);
        }
    }
}

#[derive(Debug, Default)]
struct Admitted {
    task_count: usize,
    estimate_bytes: u64,
}

struct StopOnPanic<'scan>(&'scan AtomicBool);

impl Drop for StopOnPanic<'_> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            self.0.store(true, Ordering::Relaxed);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroUsize;
    use std::sync::atomic::AtomicU64;
    use std::time::Instant;

    use super::*;

    const PEAK_DEADLINE: Duration = Duration::from_secs(10);

    fn pool(job_count: usize, memory_limit_bytes: Option<u64>) -> Pool {
        Pool::with_memory_reading(
            ResourceLimits {
                job_count: NonZeroUsize::new(job_count).unwrap_or(NonZeroUsize::MIN),
                memory_limit_bytes,
            },
            || None,
        )
    }

    #[derive(Default)]
    struct Running {
        task_count: AtomicUsize,
        peak_task_count: AtomicUsize,
        estimate_bytes: AtomicU64,
        peak_estimate_bytes: AtomicU64,
    }

    impl Running {
        fn hold(&self, estimate_bytes: u64, expected_peak: usize) {
            let task_count = self.task_count.fetch_add(1, Ordering::SeqCst) + 1;
            self.peak_task_count.fetch_max(task_count, Ordering::SeqCst);
            let running_bytes = self
                .estimate_bytes
                .fetch_add(estimate_bytes, Ordering::SeqCst);
            self.peak_estimate_bytes
                .fetch_max(running_bytes + estimate_bytes, Ordering::SeqCst);
            let deadline = Instant::now() + PEAK_DEADLINE;
            while self.peak_task_count.load(Ordering::SeqCst) < expected_peak
                && Instant::now() < deadline
            {
                std::thread::sleep(Duration::from_millis(1));
            }
            self.estimate_bytes
                .fetch_sub(estimate_bytes, Ordering::SeqCst);
            self.task_count.fetch_sub(1, Ordering::SeqCst);
        }
    }

    #[test]
    fn results_keep_the_order_of_the_items() {
        let items: Vec<u64> = (0..100).collect();
        let doubled = pool(8, None).map(&items, |_| 0, |item| item * 2);
        assert_eq!(
            doubled,
            items.iter().map(|item| item * 2).collect::<Vec<_>>()
        );
    }

    #[test]
    fn an_empty_scan_returns_nothing() {
        let outputs = pool(4, None).map(&[], |_: &u8| 0, |item| *item);
        assert_eq!(outputs, Vec::<u8>::new());
    }

    #[test]
    fn as_many_tasks_as_the_job_count_run_at_once_and_no_more() {
        let running = Running::default();
        pool(3, None).map(&[0_u8; 12], |_| 0, |_| running.hold(0, 3));
        assert_eq!(running.peak_task_count.load(Ordering::SeqCst), 3);
    }

    #[test]
    fn the_estimates_running_at_once_stay_within_the_memory_limit() {
        let running = Running::default();
        pool(8, Some(10)).map(
            &[4_u64; 12],
            |estimate| *estimate,
            |estimate| {
                running.hold(*estimate, 2);
            },
        );
        assert_eq!(running.peak_task_count.load(Ordering::SeqCst), 2);
        assert_eq!(running.peak_estimate_bytes.load(Ordering::SeqCst), 8);
    }

    #[test]
    fn a_task_over_the_memory_limit_runs_alone() {
        let running = Running::default();
        let outputs = pool(8, Some(10)).map(
            &[20_u64, 20, 4, 20],
            |estimate| *estimate,
            |estimate| {
                running.hold(*estimate, 1);
                *estimate
            },
        );
        assert_eq!(outputs, [20, 20, 4, 20]);
        assert!(running.peak_estimate_bytes.load(Ordering::SeqCst) <= 20);
    }

    #[test]
    fn a_task_waits_while_the_system_has_less_memory_available_than_its_estimate() {
        let running = Running::default();
        let short_of_memory = Pool::with_memory_reading(pool(8, None).limits, || Some(99));
        short_of_memory.map(
            &[100_u64; 4],
            |estimate| *estimate,
            |estimate| {
                running.hold(*estimate, 1);
            },
        );
        assert_eq!(running.peak_task_count.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_panic_reaches_the_caller_and_stops_the_items_not_yet_started() {
        let started_count = AtomicUsize::new(0);
        let items: Vec<usize> = (0..1_000).collect();
        let panic = std::panic::catch_unwind(|| {
            pool(2, None).map(
                &items,
                |_| 0,
                |item| {
                    started_count.fetch_add(1, Ordering::SeqCst);
                    assert!(*item != 0, "item {item} failed");
                    std::thread::sleep(Duration::from_millis(1));
                },
            )
        })
        .unwrap_err();
        assert_eq!(
            panic.downcast_ref::<String>().map(String::as_str),
            Some("item 0 failed")
        );
        assert!(started_count.load(Ordering::SeqCst) < items.len());
    }

    #[test]
    fn a_failure_is_returned_and_stops_the_items_not_yet_started() {
        let started_count = AtomicUsize::new(0);
        let items: Vec<usize> = (0..1_000).collect();
        let result = pool(2, None).try_map(
            &items,
            |_| 0,
            |item| {
                started_count.fetch_add(1, Ordering::SeqCst);
                std::thread::sleep(Duration::from_millis(1));
                if *item == 3 || *item == 5 {
                    Err(*item)
                } else {
                    Ok(*item)
                }
            },
        );
        assert_eq!(result, Err(3));
        assert!(started_count.load(Ordering::SeqCst) < items.len());
    }

    #[test]
    fn a_scan_without_a_failure_returns_every_result_in_order() {
        let items: Vec<u64> = (0..100).collect();
        let result: Result<Vec<u64>, ()> =
            pool(8, None).try_map(&items, |_| 0, |item| Ok(item + 1));
        assert_eq!(result, Ok((1..=100).collect()));
    }

    #[test]
    fn the_permit_of_a_panicked_task_is_free_again() {
        let pool = pool(1, Some(10));
        let panic = std::panic::catch_unwind(|| {
            pool.map(&[10_u64], |estimate| *estimate, |_| panic!("failed"))
        });
        assert!(panic.is_err());
        assert_eq!(
            pool.map(&[10_u64, 10], |estimate| *estimate, |estimate| *estimate),
            [10, 10]
        );
    }

    #[test]
    fn a_held_permit_holds_back_the_scans_of_other_threads_until_it_is_dropped() {
        let pool = pool(1, None);
        let (sender, receiver) = std::sync::mpsc::channel();
        let permit = pool.acquire(0);
        std::thread::scope(|scope| {
            scope.spawn(|| sender.send(pool.map(&[7_u8], |_| 0, |item| *item)));
            assert_eq!(
                receiver.recv_timeout(Duration::from_millis(100)),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout)
            );
            drop(permit);
            assert_eq!(receiver.recv_timeout(PEAK_DEADLINE), Ok(vec![7]));
        });
    }

    #[test]
    fn a_thread_that_holds_a_permit_gets_another_at_once() {
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let pool = pool(1, Some(1));
            let _outer = pool.acquire(1);
            let _inner = pool.acquire(1);
            let _ = sender.send(pool.map(&[1_u64, 2], |_| 1, |item| item * 2));
        });
        assert_eq!(receiver.recv_timeout(PEAK_DEADLINE), Ok(vec![2, 4]));
    }

    #[test]
    fn a_scan_inside_a_task_runs_on_that_task_instead_of_waiting_for_a_permit() {
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let pool = pool(1, Some(1));
            let sums = pool.map(
                &[1_u64, 2],
                |_| 1,
                |outer| {
                    pool.map(&[10_u64, 20, 30], |_| 1, |inner| outer * inner)
                        .into_iter()
                        .sum::<u64>()
                },
            );
            let _ = sender.send(sums);
        });
        assert_eq!(receiver.recv_timeout(PEAK_DEADLINE), Ok(vec![60, 120]));
    }
}
