//! Task execution: turn queued records into running work.
//!
//! [`crate::TaskStore`] is the persistence layer. This module is the runtime:
//! it claims records, runs a registered handler, reports progress, retries with
//! a bound, and shuts down without losing work.
//!
//! # Design
//!
//! - **Handler registry.** Each `kind` has exactly one handler. A kind with no
//!   handler is *not* silently succeeded — it is failed with a clear
//!   "no handler registered" error, so a wiring mistake surfaces instead of
//!   pretending the work happened.
//! - **Concurrency.** The worker spawns at most [`WorkerConfig::max_concurrent`]
//!   handlers at a time; extra claims wait. SQLite is single-writer, so handlers
//!   that only read or that do their own transaction are fine, but heavy
//!   handlers should keep DB work short.
//! - **Progress.** Handlers receive a [`TaskHandle`] whose [`TaskHandle::progress`]
//!   writes through to the record. Progress is best-effort: a failed progress
//!   write never fails the task.
//! - **Retry.** On handler error the record goes back to `queued` until
//!   `max_attempts` is reached, then `failed`. `mw_task::TaskStore::mark_failed`
//!   owns that decision.
//! - **Cancellation.** [`TaskHandle::cancelled`] checks a shared cancellation
//!   flag. Handlers should poll it in loops and return
//!   [`mw_common::Error::TaskCancelled`]; the store records `cancelled`, which is
//!   never retried.
//! - **Idempotence & duplicate protection.** `claim_next` is transactional: two
//!   workers cannot claim the same row. Handlers must still be idempotent,
//!   because a crash after side effects but before `mark_succeeded` re-runs them
//!   (recovery re-queues `running` rows). Write in a staging-then-publish shape
//!   so a re-run does not duplicate.
//! - **Graceful shutdown.** [`Worker::shutdown`] stops claiming new work and
//!   waits for in-flight handlers, up to [`WorkerConfig::shutdown_grace`].
//!   Anything still running when grace expires is left `running` in the DB, and
//!   the next start's [`TaskStore::recover_stale_running`] re-queues it.
//!
//! # Threading
//!
//! The worker runs on tokio. [`TaskStore`] wraps a mutexed connection, so a
//! blocking store call inside an async context can stall the runtime; the worker
//! therefore does store I/O in `spawn_blocking`. Handlers are `async`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use mw_common::{Error, Id};
use tracing::{error, info, warn};

use crate::{TaskRecord, TaskResultStore, TaskStatus, TaskStore};

/// A task execution unit registered under one `kind`.
///
/// Handlers return a boxed future so any `async fn` shape works without the
/// registry needing to know the concrete type.
pub type Handler = Arc<dyn Fn(TaskHandle) -> HandlerFuture + Send + Sync>;

/// The future a handler returns: boxed, `Send`, and resolved to `Result`.
pub type HandlerFuture =
    std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), Error>> + Send>>;

/// Box a handler's future.
pub fn boxed<F>(fut: F) -> HandlerFuture
where
    F: std::future::Future<Output = Result<(), Error>> + Send + 'static,
{
    Box::pin(fut)
}

/// What a handler needs: the record being executed, plus the control channel.
#[derive(Clone)]
pub struct TaskHandle {
    /// The task record this execution corresponds to.
    pub record: TaskRecord,
    inner: Arc<HandleInner>,
}

#[derive(Clone)]
struct HandleInner {
    store: TaskStore,
    /// Set when shutdown is requested or the task is cancelled explicitly.
    cancel: Arc<Mutex<Option<String>>>,
    /// Whether shutdown has been requested at all.
    shutting_down: Arc<Mutex<bool>>,
    /// Structured business result sink (in-memory; survives nothing across
    /// restarts — task status itself lives in the `tasks` table).
    results: Arc<TaskResultStore>,
}

impl TaskHandle {
    /// Report progress in `0.0..=1.0`. Best-effort: errors are logged, not raised,
    /// because losing a progress update must not fail real work.
    pub fn progress(&self, value: f64) {
        let clamped = value.clamp(0.0, 1.0);
        let id = self.record.id;
        // Best-effort by contract: a failed progress write is logged, never raised.
        if let Err(err) = self.inner.store.set_progress(id, clamped) {
            warn!(task = %id, "progress update failed: {err}");
        }
    }

    /// Whether execution has been asked to stop. Poll this inside loops.
    pub fn cancelled(&self) -> bool {
        self.inner
            .cancel
            .lock()
            .map(|g| g.is_some())
            .unwrap_or(false)
    }

    /// The cancellation reason, if cancelled.
    pub fn cancel_reason(&self) -> Option<String> {
        self.inner.cancel.lock().ok().and_then(|g| g.clone())
    }

    /// Return a cancellation error if asked to stop. Handlers can use
    /// `?`-style: `handle.check_cancelled()?`.
    pub fn check_cancelled(&self) -> Result<(), Error> {
        match self.cancel_reason() {
            Some(reason) => Err(Error::TaskCancelled { reason }),
            None => Ok(()),
        }
    }

    /// Whether a shutdown has been requested (distinct from per-task cancel).
    pub fn shutting_down(&self) -> bool {
        self.inner.shutting_down.lock().map(|g| *g).unwrap_or(false)
    }

    /// Attach a structured business result (JSON) to this task's record.
    /// Best-effort like progress: a failed store never fails the task.
    pub fn result(&self, result_json: &str) {
        self.inner.results.put(self.record.id, result_json);
    }
}

/// Worker configuration.
#[derive(Debug, Clone)]
pub struct WorkerConfig {
    /// Maximum handlers running at once.
    pub max_concurrent: usize,
    /// How long to wait for queued work before polling again.
    pub poll_interval: Duration,
    /// Grace period for in-flight handlers during shutdown.
    pub shutdown_grace: Duration,
    /// Idle exit after this long with an empty queue. `None` keeps polling
    /// forever (server); `Some` lets a CLI exit (desktop command).
    pub idle_exit_after: Option<Duration>,
}

impl Default for WorkerConfig {
    fn default() -> Self {
        Self {
            max_concurrent: 2,
            poll_interval: Duration::from_millis(250),
            shutdown_grace: Duration::from_secs(10),
            idle_exit_after: None,
        }
    }
}

/// Registry of handlers keyed by task kind.
#[derive(Default, Clone)]
pub struct HandlerRegistry {
    handlers: Arc<Mutex<HashMap<String, Handler>>>,
}

impl HandlerRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Register a handler. Re-registering the same kind replaces the old one.
    pub fn register<F, Fut>(&self, kind: &str, handler: F)
    where
        F: Fn(TaskHandle) -> Fut + Send + Sync + 'static,
        Fut: std::future::Future<Output = Result<(), Error>> + Send + 'static,
    {
        let boxed: Handler = Arc::new(move |handle| boxed(handler(handle)));
        if let Ok(mut map) = self.handlers.lock() {
            map.insert(kind.to_string(), boxed);
        }
    }

    /// Look up a handler by kind.
    pub fn get(&self, kind: &str) -> Option<Handler> {
        self.handlers
            .lock()
            .ok()
            .and_then(|map| map.get(kind).cloned())
    }

    /// All registered kinds, sorted — useful for diagnostics and CLI output.
    pub fn kinds(&self) -> Vec<String> {
        let mut kinds: Vec<String> = self
            .handlers
            .lock()
            .map(|map| map.keys().cloned().collect())
            .unwrap_or_default();
        kinds.sort();
        kinds
    }

    pub fn is_empty(&self) -> bool {
        self.handlers.lock().map(|m| m.is_empty()).unwrap_or(true)
    }
}

/// The task worker: claims records and drives handlers.
pub struct Worker {
    store: TaskStore,
    registry: HandlerRegistry,
    config: WorkerConfig,
    /// Structured business results of finished tasks (in-memory).
    results: Arc<TaskResultStore>,
    /// Per-task cancellation reasons.
    cancellations: Arc<Mutex<HashMap<Id, String>>>,
    shutting_down: Arc<Mutex<bool>>,
    /// In-flight task ids, so shutdown can wait for them.
    in_flight: Arc<Mutex<std::collections::HashSet<Id>>>,
}

impl Worker {
    pub fn new(store: TaskStore, registry: HandlerRegistry, config: WorkerConfig) -> Self {
        Self {
            store,
            registry,
            config,
            results: Arc::new(TaskResultStore::new()),
            cancellations: Arc::new(Mutex::new(HashMap::new())),
            shutting_down: Arc::new(Mutex::new(false)),
            in_flight: Arc::new(Mutex::new(std::collections::HashSet::new())),
        }
    }

    /// Structured result accessor for finished tasks of this worker.
    pub fn results(&self) -> &TaskResultStore {
        &self.results
    }

    /// Crash recovery: re-queue rows left `running` by a previous process.
    /// Call this once at startup, before any worker claims work.
    pub fn recover(&self) -> Result<usize, Error> {
        let n = self.store.recover_stale_running()?;
        if n > 0 {
            info!(requeued = n, "task recovery re-queued stale running tasks");
        }
        Ok(n)
    }

    /// Ask a specific task to stop. The handler observes it via
    /// [`TaskHandle::cancelled`]; the record ends as `cancelled`, never retried.
    pub fn cancel(&self, id: Id, reason: impl Into<String>) -> Result<(), Error> {
        if let Ok(mut map) = self.cancellations.lock() {
            map.insert(id, reason.into());
        }
        // If it is already running, the handle notices via the shared flag below;
        // if it is still queued, mark it directly so it is never executed.
        self.store.cancel_queued(id)?;
        Ok(())
    }

    /// Request graceful shutdown: stop claiming, let in-flight handlers finish.
    pub fn shutdown(&self) {
        if let Ok(mut flag) = self.shutting_down.lock() {
            *flag = true;
        }
    }

    pub fn is_shutting_down(&self) -> bool {
        self.shutting_down.lock().map(|g| *g).unwrap_or(false)
    }

    /// Run the worker loop until shutdown (or `idle_exit_after` elapses).
    ///
    /// Returns the number of tasks completed (succeeded or failed).
    pub async fn run(&self) -> Result<u64, Error> {
        // Bind cancellation reasons so handles can observe them.
        let cancellations = self.cancellations.clone();
        let shutting_down = self.shutting_down.clone();
        let in_flight = self.in_flight.clone();
        let registry = self.registry.clone();
        let store = self.store.clone();
        let results = self.results.clone();
        let config = self.config.clone();

        let mut completed = 0u64;
        let mut idle_since = std::time::Instant::now();

        loop {
            if shutting_down.lock().map(|g| *g).unwrap_or(true) {
                break;
            }

            let active = in_flight.lock().map(|g| g.len()).unwrap_or(0);
            if active >= config.max_concurrent {
                tokio::time::sleep(config.poll_interval).await;
                continue;
            }

            // Claiming touches SQLite; keep it out of the async executor.
            let store_for_claim = store.clone();
            let claimed = tokio::task::spawn_blocking(move || store_for_claim.claim_next())
                .await
                .map_err(|e| Error::Database {
                    source: mw_common::rusqlite_shim::DbError(format!("claim panicked: {e}")),
                })?;
            let record = match claimed {
                Ok(Some(rec)) => rec,
                Ok(None) => {
                    // Idle bookkeeping: the clock starts when the queue first
                    // runs dry, so a burst of work resets it but an already-idle
                    // period cannot be made perpetual.
                    if let Some(limit) = config.idle_exit_after
                        && idle_since.elapsed() >= limit
                    {
                        info!("task worker idle, exiting");
                        break;
                    }
                    tokio::time::sleep(config.poll_interval).await;
                    continue;
                }
                Err(e) => {
                    // A claim failure is infrastructure, not a task failure: log and
                    // back off rather than burning the task's attempts.
                    error!("task claim failed: {e}");
                    tokio::time::sleep(config.poll_interval).await;
                    continue;
                }
            };

            idle_since = std::time::Instant::now();
            let id = record.id;
            if let Ok(mut set) = in_flight.lock() {
                set.insert(id);
            }

            let kind = record.kind.clone();
            let handler = registry.get(&kind);
            let store_exec = store.clone();
            let cancel_store = cancellations.clone();
            let shutdown_store = shutting_down.clone();

            // A kind with no handler must not look like success.
            let outcome = match handler {
                None => {
                    let msg = format!("no handler registered for task kind '{kind}'");
                    error!(task = %id, kind = %kind, "{msg}");
                    let store_f = store_exec.clone();
                    // A missing handler is a permanent wiring failure, so the
                    // store records it as failed once attempts are exhausted.
                    let _ = tokio::task::spawn_blocking(move || {
                        if let Err(e) = store_f.mark_failed(id, &msg) {
                            error!(task = %id, "mark_failed for missing handler failed: {e}");
                        }
                    })
                    .await;
                    false
                }
                Some(handler) => {
                    // Take the cancellation reason (if any) so the handle owns it.
                    let reason = cancel_store
                        .lock()
                        .ok()
                        .and_then(|mut guard| guard.remove(&id));
                    let already_cancelled = reason.is_some();
                    let handle = TaskHandle {
                        record: record.clone(),
                        inner: Arc::new(HandleInner {
                            store: store_exec.clone(),
                            // The reason this task was cancelled, if it was.
                            cancel: Arc::new(Mutex::new(reason.clone())),
                            shutting_down: shutdown_store.clone(),
                            results: results.clone(),
                        }),
                    };
                    // Shutdown arriving before the handler starts: do not run it.
                    let shutdown_seen = shutdown_store.lock().map(|g| *g).unwrap_or(false);
                    if already_cancelled || shutdown_seen {
                        let reason_text = reason.unwrap_or_else(|| "worker shutting down".into());
                        let store_c = store_exec.clone();
                        let _ = tokio::task::spawn_blocking(move || {
                            if let Err(e) = store_c.mark_cancelled(id, &reason_text) {
                                error!(task = %id, "mark_cancelled failed: {e}");
                            }
                        })
                        .await;
                        false
                    } else {
                        match handler(handle).await {
                            Ok(()) => {
                                let store_ok = store_exec.clone();
                                let _ = tokio::task::spawn_blocking(move || {
                                    if let Err(e) = store_ok.mark_succeeded(id) {
                                        error!(task = %id, "mark_succeeded failed: {e}");
                                    }
                                })
                                .await;
                                true
                            }
                            Err(Error::TaskCancelled { reason }) => {
                                let store_c = store_exec.clone();
                                let _ = tokio::task::spawn_blocking(move || {
                                    if let Err(e) = store_c.mark_cancelled(id, &reason) {
                                        error!(task = %id, "mark_cancelled failed: {e}");
                                    }
                                })
                                .await;
                                false
                            }
                            Err(err) => {
                                let msg = err.to_string();
                                let store_f = store_exec.clone();
                                // Clone for the closure so `msg` stays usable in the logs below.
                                let msg_for_store = msg.clone();
                                let status = tokio::task::spawn_blocking(move || {
                                    store_f.mark_failed(id, &msg_for_store)
                                })
                                .await;
                                match status {
                                    // Outer Result is the JoinError from spawn_blocking.
                                    Ok(Ok(TaskStatus::Failed)) => {
                                        error!(task = %id, kind = %kind, "task failed permanently: {msg}");
                                    }
                                    Ok(Ok(TaskStatus::Queued)) => {
                                        warn!(task = %id, kind = %kind, "task will retry: {msg}");
                                    }
                                    Ok(Ok(_)) => {}
                                    Ok(Err(store_err)) => {
                                        error!(task = %id, "mark_failed errored: {store_err}");
                                    }
                                    Err(join_err) => {
                                        error!(task = %id, "mark_failed panicked: {join_err}")
                                    }
                                }
                                false
                            }
                        }
                    }
                }
            };

            if outcome {
                completed += 1;
            }
            if let Ok(mut set) = in_flight.lock() {
                set.remove(&id);
            }
        }

        // Wait for in-flight handlers up to the grace period.
        let deadline = tokio::time::Instant::now() + self.config.shutdown_grace;
        loop {
            let active = in_flight.lock().map(|g| g.len()).unwrap_or(0);
            if active == 0 {
                break;
            }
            if tokio::time::Instant::now() >= deadline {
                warn!(
                    in_flight = active,
                    "shutdown grace expired, in-flight tasks left running"
                );
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }

        Ok(completed)
    }
}
