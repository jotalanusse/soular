use std::path::PathBuf;
use std::thread;

use async_channel::{Receiver, Sender, TrySendError, bounded};

use crate::configuration::Configuration;
use crate::database::{Database, DatabaseError, Result, preferences, timing::Request};

const QUEUE_LIMIT: usize = 64;

pub(super) struct Worker {
    pub(super) root: PathBuf,
    queue: Sender<Job>,
    thread: thread::JoinHandle<()>,
}

impl Worker {
    pub(super) async fn open(root: PathBuf) -> Result<(Self, Configuration)> {
        let (queue, pending) = bounded::<Job>(QUEUE_LIMIT);
        let (ready, configuration) = bounded(1);
        let directory = root.clone();
        let thread = thread::Builder::new()
            .name("soular-library".into())
            .spawn(move || {
                let initialized = Request::new("open").run(|| initialize(&directory));
                match initialized {
                    Ok((mut database, profile, config)) => {
                        if ready.send_blocking(Ok(config)).is_ok() {
                            while let Ok(job) = pending.recv_blocking() {
                                job(&mut database, &profile);
                            }
                        }
                    }
                    Err(error) => {
                        let _ = ready.send_blocking(Err(error));
                    }
                }
            })
            .map_err(|_| DatabaseError::Disconnected)?;
        let config = configuration
            .recv()
            .await
            .map_err(|_| DatabaseError::Disconnected)??;
        Ok((
            Self {
                root,
                queue,
                thread,
            },
            config,
        ))
    }

    pub(super) fn submit<T: Send + 'static>(
        &self,
        operation: &'static str,
        action: impl FnOnce(&mut Database, &str) -> Result<T> + Send + 'static,
    ) -> Result<Receiver<Result<T>>> {
        let (reply, receiver) = bounded(1);
        let request = Request::new(operation);
        self.queue
            .try_send(Box::new(move |db, profile| {
                let _ = reply.try_send(request.run(|| action(db, profile)));
            }))
            .map_err(|error| match error {
                TrySendError::Full(_) => DatabaseError::Busy,
                TrySendError::Closed(_) => DatabaseError::Disconnected,
            })?;
        Ok(receiver)
    }

    pub(super) fn shutdown(self) {
        self.queue.close();
        if self.thread.join().is_err() {
            tracing::error!(
                event = "storage.worker_failed",
                "local database worker stopped unexpectedly"
            );
        }
    }
}

type Job = Box<dyn FnOnce(&mut Database, &str) + Send>;

fn initialize(root: &std::path::Path) -> Result<(Database, String, Configuration)> {
    let mut database = Database::open(root)?;
    let (profile, config) = database
        .connection
        .immediate_transaction(preferences::load)?;
    Ok((database, profile, config))
}
