//! A SQLite connection lives on one dedicated thread with a bounded mailbox.
//! Async callers never wait on a SQLite mutex or occupy the blocking thread pool.
use rusqlite::Connection;
use std::{
    error::Error,
    fmt, io,
    num::NonZeroU16,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    thread::{self, JoinHandle},
};
use tokio::sync::{mpsc, oneshot, watch};

pub type OperationError = Box<dyn Error + Send + Sync>;
type Job = Box<dyn FnOnce(&mut Connection) + Send>;

/// Keeps any authority needed by a connection alive until the worker drains.
pub trait ConnectionOwner: Send + 'static {
    fn connection_mut(&mut self) -> &mut Connection;
}

impl ConnectionOwner for Connection {
    fn connection_mut(&mut self) -> &mut Connection {
        self
    }
}

#[derive(Debug)]
pub enum DatabaseError {
    Busy,
    Closed,
    WorkerUnavailable,
    WorkerPanicked,
    Operation(OperationError),
}

impl fmt::Display for DatabaseError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Busy => "database queue is full",
            Self::Closed => "database worker is closed",
            Self::WorkerUnavailable => "database worker is unavailable",
            Self::WorkerPanicked => "database operation panicked",
            Self::Operation(_) => "database operation failed",
        })
    }
}

impl Error for DatabaseError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Operation(error) => Some(error.as_ref()),
            _ => None,
        }
    }
}

type WorkerThread = (JoinHandle<()>, watch::Sender<Option<bool>>);

struct WorkerLane {
    sender: Mutex<Option<mpsc::Sender<Job>>>,
    finished: watch::Receiver<Option<bool>>,
    thread: Mutex<Option<WorkerThread>>,
}

impl WorkerLane {
    fn spawn(name: String, mut owner: impl ConnectionOwner, capacity: NonZeroU16) -> io::Result<Self> {
        let (sender, mut receiver) = mpsc::channel::<Job>(usize::from(capacity.get()));
        let (finished, completion) = watch::channel(None);
        let thread = thread::Builder::new().name(name).spawn(move || {
            while let Some(job) = receiver.blocking_recv() {
                job(owner.connection_mut());
            }
            drop(owner);
        })?;
        Ok(Self {
            sender: Mutex::new(Some(sender)),
            finished: completion,
            thread: Mutex::new(Some((thread, finished))),
        })
    }

    fn try_enqueue(&self, job: Job) -> Result<(), (DatabaseError, Option<Job>)> {
        let sender = self
            .sender
            .lock()
            .map_err(|_| (DatabaseError::WorkerUnavailable, None))?;
        let Some(sender) = sender.as_ref() else {
            return Err((DatabaseError::Closed, None));
        };
        sender.try_send(job).map_err(|error| match error {
            mpsc::error::TrySendError::Full(job) => (DatabaseError::Busy, Some(job)),
            mpsc::error::TrySendError::Closed(_) => (DatabaseError::WorkerUnavailable, None),
        })
    }

    fn close(&self) -> Result<(), DatabaseError> {
        self.sender
            .lock()
            .map_err(|_| DatabaseError::WorkerUnavailable)?
            .take();
        Ok(())
    }

    fn start_join(&self) -> Result<(), DatabaseError> {
        let mut thread = self
            .thread
            .lock()
            .map_err(|_| DatabaseError::WorkerUnavailable)?;
        if let Some((thread, finished)) = thread.take() {
            tokio::task::spawn_blocking(move || {
                finished.send_replace(Some(thread.join().is_ok()));
            });
        }
        Ok(())
    }

    async fn wait_joined(&self) -> Result<(), DatabaseError> {
        let mut finished = self.finished.clone();
        let result = *finished
            .wait_for(Option::is_some)
            .await
            .map_err(|_| DatabaseError::WorkerUnavailable)?;
        if result != Some(true) {
            return Err(DatabaseError::WorkerUnavailable);
        }
        Ok(())
    }
}

struct Inner {
    writer: WorkerLane,
    readers: Vec<WorkerLane>,
    next_reader: AtomicUsize,
}

#[derive(Clone)]
pub struct DatabaseWorker {
    inner: Arc<Inner>,
    job_guard: Option<Arc<dyn Send + Sync>>,
}

impl DatabaseWorker {
    /// Takes an explicit connection; never discovers state paths or opens live data.
    pub fn new(connection: Connection, capacity: NonZeroU16) -> io::Result<Self> {
        Self::new_owned(connection, capacity)
    }

    /// Own the connection and its backing authority through all admitted work.
    pub fn new_owned(owner: impl ConnectionOwner, capacity: NonZeroU16) -> io::Result<Self> {
        let writer = WorkerLane::spawn("jait-sqlite".into(), owner, capacity)?;
        Ok(Self {
            job_guard: None,
            inner: Arc::new(Inner {
                writer,
                readers: Vec::new(),
                next_reader: AtomicUsize::new(0),
            }),
        })
    }

    /// Own the primary writer connection plus a bounded pool of read-only WAL reader
    /// connections that share the same shutdown lifecycle and backing authority.
    pub fn new_owned_with_readers<W, R>(
        owner: W,
        readers: Vec<R>,
        writer_capacity: NonZeroU16,
        reader_capacity: NonZeroU16,
    ) -> io::Result<Self>
    where
        W: ConnectionOwner,
        R: ConnectionOwner,
    {
        let writer = WorkerLane::spawn("jait-sqlite".into(), owner, writer_capacity)?;
        let mut reader_lanes = Vec::with_capacity(readers.len());
        for (index, reader) in readers.into_iter().enumerate() {
            match WorkerLane::spawn(format!("jait-sqlite-r{index}"), reader, reader_capacity) {
                Ok(lane) => reader_lanes.push(lane),
                Err(error) => {
                    let _ = writer.close();
                    for lane in &reader_lanes {
                        let _ = lane.close();
                    }
                    return Err(error);
                }
            }
        }
        Ok(Self {
            job_guard: None,
            inner: Arc::new(Inner {
                writer,
                readers: reader_lanes,
                next_reader: AtomicUsize::new(0),
            }),
        })
    }

    /// Retain an admission lease through queued/started SQL even if its caller
    /// drops the future. Shares the existing connection, thread and mailbox.
    pub fn with_job_guard(&self, guard: Arc<dyn Send + Sync>) -> Self {
        Self {
            inner: self.inner.clone(),
            job_guard: Some(Arc::new((self.job_guard.clone(), guard))),
        }
    }

    /// Run a read-only operation against the WAL read pool when configured, or fall
    /// back to the primary worker connection when running without a read pool (e.g. `:memory:`).
    pub async fn run_read<T: Send + 'static>(
        &self,
        operation: impl FnOnce(&Connection) -> Result<T, OperationError> + Send + 'static,
    ) -> Result<T, DatabaseError> {
        if self.inner.readers.is_empty() {
            return self.run(operation).await;
        }
        let (response, receive) = oneshot::channel();
        let guard = self.job_guard.clone();
        let mut job: Job = Box::new(move |connection| {
            if response.is_closed() {
                return;
            }
            let result = match catch_unwind(AssertUnwindSafe(|| operation(connection))) {
                Ok(result) => result.map_err(DatabaseError::Operation),
                Err(_) => Err(DatabaseError::WorkerPanicked),
            };
            drop(guard);
            let _ = response.send(result);
        });
        let count = self.inner.readers.len();
        let start = self.inner.next_reader.fetch_add(1, Ordering::Relaxed) % count;
        let mut last_error = DatabaseError::Busy;
        let mut enqueued = false;
        for offset in 0..count {
            let lane = &self.inner.readers[(start + offset) % count];
            match lane.try_enqueue(job) {
                Ok(()) => {
                    enqueued = true;
                    break;
                }
                Err((DatabaseError::Busy, Some(returned))) => {
                    job = returned;
                    last_error = DatabaseError::Busy;
                }
                Err((error, _)) => return Err(error),
            }
        }
        if !enqueued {
            return Err(last_error);
        }
        receive
            .await
            .map_err(|_| DatabaseError::WorkerUnavailable)?
    }

    /// Jobs cancelled before dispatch are skipped. Once started, a transaction can
    /// finish even if the caller disconnects; arbitrary blocking closures cannot be aborted.
    pub async fn run<T: Send + 'static>(
        &self,
        operation: impl FnOnce(&Connection) -> Result<T, OperationError> + Send + 'static,
    ) -> Result<T, DatabaseError> {
        self.run_mut(move |connection| operation(connection)).await
    }

    pub async fn run_mut<T: Send + 'static>(
        &self,
        operation: impl FnOnce(&mut Connection) -> Result<T, OperationError> + Send + 'static,
    ) -> Result<T, DatabaseError> {
        let (response, receive) = oneshot::channel();
        let guard = self.job_guard.clone();
        let job: Job = Box::new(move |connection| {
            if response.is_closed() {
                return;
            }
            let result = match catch_unwind(AssertUnwindSafe(|| operation(connection))) {
                Ok(result) => result.map_err(DatabaseError::Operation),
                Err(_) => Err(DatabaseError::WorkerPanicked),
            };
            // SQL and captured work have finished. Release job admission before
            // waking the caller, so a completed call can admit its successor.
            // Cancelled jobs still hold the guard until this completion point.
            drop(guard);
            let _ = response.send(result);
        });
        self.inner
            .writer
            .try_enqueue(job)
            .map_err(|(error, _)| error)?;
        receive
            .await
            .map_err(|_| DatabaseError::WorkerUnavailable)?
    }

    /// Blocking counterpart of [`Self::run_mut`] for synchronous callers.
    ///
    /// Admission is the same non-blocking `try_send`; completion arrives on a
    /// std channel. The dedicated worker thread makes progress without the
    /// caller's async runtime, so this is safe from any thread, including a
    /// current-thread runtime thread where `block_in_place` would panic.
    pub fn run_blocking<T: Send + 'static>(
        &self,
        operation: impl FnOnce(&mut Connection) -> Result<T, OperationError> + Send + 'static,
    ) -> Result<T, DatabaseError> {
        let (response, receive) = std::sync::mpsc::channel();
        let guard = self.job_guard.clone();
        let job: Job = Box::new(move |connection| {
            let result = match catch_unwind(AssertUnwindSafe(|| operation(connection))) {
                Ok(result) => result.map_err(DatabaseError::Operation),
                Err(_) => Err(DatabaseError::WorkerPanicked),
            };
            drop(guard);
            let _ = response.send(result);
        });
        self.inner
            .writer
            .try_enqueue(job)
            .map_err(|(error, _)| error)?;
        receive
            .recv()
            .map_err(|_| DatabaseError::WorkerUnavailable)?
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn queued_jobs(&self) -> usize {
        let sender = self.inner.writer.sender.lock().unwrap();
        let sender = sender.as_ref().unwrap();
        sender.max_capacity() - sender.capacity()
    }

    /// Stop admitting jobs. The worker drains jobs already in the mailbox.
    pub fn close(&self) -> Result<(), DatabaseError> {
        self.inner.writer.close()?;
        for reader in &self.inner.readers {
            reader.close()?;
        }
        Ok(())
    }

    /// Stop admission, drain accepted jobs, close SQLite, and join the worker.
    /// Concurrent shutdown callers all observe the same completed database close.
    pub async fn shutdown(&self) -> Result<(), DatabaseError> {
        self.close()?;
        // Transfer the join to an independent task before yielding. The task owns
        // the completion sender even if the initiating shutdown future is dropped.
        self.inner.writer.start_join()?;
        for reader in &self.inner.readers {
            reader.start_join()?;
        }
        let mut first_error = None;
        if let Err(error) = self.inner.writer.wait_joined().await {
            first_error = Some(error);
        }
        for reader in &self.inner.readers {
            if let Err(error) = reader.wait_joined().await
                && first_error.is_none()
            {
                first_error = Some(error);
            }
        }
        match first_error {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn worker(capacity: u16) -> DatabaseWorker {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE counter(value INTEGER); INSERT INTO counter VALUES(0);")
            .unwrap();
        DatabaseWorker::new(db, NonZeroU16::new(capacity).unwrap()).unwrap()
    }

    /// A job cancelled by its caller stays in the bounded mailbox until the worker
    /// thread pops it, which happens only after the previous job has returned its
    /// response. Wait for that free slot instead of racing it.
    async fn wait_for_mailbox_space(worker: &DatabaseWorker) {
        for _ in 0..1_000 {
            let has_space = {
                let sender = worker.inner.writer.sender.lock().unwrap();
                sender.as_ref().unwrap().capacity() > 0
            };
            if has_space {
                return;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        panic!("worker mailbox did not drain the cancelled job");
    }

    #[tokio::test]
    async fn serializes_transactions_and_closes_for_all_clones() {
        let worker = worker(32);
        let mut tasks = Vec::new();
        for _ in 0..16 {
            let worker = worker.clone();
            tasks.push(tokio::spawn(async move {
                worker
                    .run(|db| {
                        db.execute("UPDATE counter SET value=value+1", [])?;
                        Ok(())
                    })
                    .await
                    .unwrap();
            }));
        }
        for task in tasks {
            task.await.unwrap();
        }
        assert_eq!(
            worker
                .run(|db| Ok(
                    db.query_row("SELECT value FROM counter", [], |row| row.get::<_, i64>(0))?
                ))
                .await
                .unwrap(),
            16
        );
        let clone = worker.clone();
        let (first, second) = tokio::join!(worker.shutdown(), clone.shutdown());
        first.unwrap();
        second.unwrap();
        assert!(matches!(
            clone.run(|_| Ok(())).await,
            Err(DatabaseError::Closed)
        ));
    }

    #[tokio::test]
    async fn overload_and_cancelled_queued_writes_have_no_effect() {
        let worker = worker(1);
        let (entered, started) = oneshot::channel();
        let (release, wait) = std::sync::mpsc::channel();
        let active = worker.clone();
        let first = tokio::spawn(async move {
            active
                .run(move |db| {
                    let _ = entered.send(());
                    let _ = wait.recv();
                    db.execute("UPDATE counter SET value=value+1", [])?;
                    Ok(())
                })
                .await
                .unwrap();
        });
        tokio::time::timeout(Duration::from_secs(5), started)
            .await
            .unwrap()
            .unwrap();
        let queued = worker.clone();
        let second = tokio::spawn(async move {
            queued
                .run(|db| {
                    db.execute("UPDATE counter SET value=value+100", [])?;
                    Ok(())
                })
                .await
        });
        tokio::task::yield_now().await;
        assert_eq!(
            worker
                .inner
                .writer
                .sender
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .capacity(),
            0
        );
        assert!(matches!(
            worker.run(|_| Ok(())).await,
            Err(DatabaseError::Busy)
        ));
        second.abort();
        let _ = second.await;
        release.send(()).unwrap();
        first.await.unwrap();
        wait_for_mailbox_space(&worker).await;
        assert_eq!(
            worker
                .run(|db| Ok(
                    db.query_row("SELECT value FROM counter", [], |row| row.get::<_, i64>(0))?
                ))
                .await
                .unwrap(),
            1
        );
        worker.shutdown().await.unwrap();
    }

    struct BlockingDropOwner {
        connection: Connection,
        entered: Option<oneshot::Sender<()>>,
        release: std::sync::mpsc::Receiver<()>,
        panic_on_drop: bool,
    }

    impl ConnectionOwner for BlockingDropOwner {
        fn connection_mut(&mut self) -> &mut Connection {
            &mut self.connection
        }
    }

    impl Drop for BlockingDropOwner {
        fn drop(&mut self) {
            self.entered.take().unwrap().send(()).unwrap();
            self.release.recv_timeout(Duration::from_secs(5)).unwrap();
            assert!(!self.panic_on_drop, "fixture worker panic");
        }
    }

    async fn shutdown_waiters_share_join_result(panic_on_drop: bool) {
        let (entered, dropping) = oneshot::channel();
        let (release, wait) = std::sync::mpsc::channel();
        let worker = DatabaseWorker::new_owned(
            BlockingDropOwner {
                connection: Connection::open_in_memory().unwrap(),
                entered: Some(entered),
                release: wait,
                panic_on_drop,
            },
            NonZeroU16::new(1).unwrap(),
        )
        .unwrap();
        let first_worker = worker.clone();
        let first = tokio::spawn(async move { first_worker.shutdown().await });
        tokio::time::timeout(Duration::from_secs(5), dropping)
            .await
            .unwrap()
            .unwrap();
        first.abort();
        assert!(first.await.unwrap_err().is_cancelled());

        let other_worker = worker.clone();
        let second = tokio::spawn(async move { other_worker.shutdown().await });
        let other_worker = worker.clone();
        let third = tokio::spawn(async move { other_worker.shutdown().await });
        tokio::task::yield_now().await;
        assert!(!second.is_finished());
        assert!(!third.is_finished());
        release.send(()).unwrap();
        for result in [
            second.await.unwrap(),
            third.await.unwrap(),
            worker.shutdown().await,
        ] {
            if panic_on_drop {
                assert!(matches!(result, Err(DatabaseError::WorkerUnavailable)));
            } else {
                result.unwrap();
            }
        }
    }

    #[tokio::test]
    async fn cancelled_and_concurrent_shutdown_wait_for_join() {
        shutdown_waiters_share_join_result(false).await;
    }

    #[tokio::test]
    async fn cancelled_and_concurrent_shutdown_share_worker_panic() {
        shutdown_waiters_share_join_result(true).await;
    }

    #[tokio::test]
    async fn operation_errors_and_panics_do_not_kill_the_worker() {
        let worker = worker(1);
        let failure = worker
            .run(|db| {
                db.execute("INSERT INTO absent_table VALUES('private value')", [])?;
                Ok(())
            })
            .await
            .unwrap_err();
        assert_eq!(failure.to_string(), "database operation failed");
        assert!(failure.source().is_some());
        assert!(matches!(
            worker.run::<()>(|_| panic!("fixture panic")).await,
            Err(DatabaseError::WorkerPanicked)
        ));
        assert_eq!(worker.run(|_| Ok(42)).await.unwrap(), 42);
        worker.shutdown().await.unwrap();
    }
}

#[cfg(test)]
mod guarded_tests {
    use super::*;
    use std::time::Duration;
    #[tokio::test]
    async fn started_cancelled_job_retains_nested_guards_through_commit() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch("CREATE TABLE counter(value INTEGER)")
            .unwrap();
        let worker = DatabaseWorker::new(c, NonZeroU16::new(2).unwrap()).unwrap();
        let outer = Arc::new(());
        let inner = Arc::new(());
        let weak_outer = Arc::downgrade(&outer);
        let weak_inner = Arc::downgrade(&inner);
        let scoped = worker.with_job_guard(outer).with_job_guard(inner);
        let (entered, started) = oneshot::channel();
        let (release, wait) = std::sync::mpsc::channel();
        let task = tokio::spawn(async move {
            scoped
                .run(move |c| {
                    entered.send(()).unwrap();
                    wait.recv_timeout(Duration::from_secs(5)).unwrap();
                    c.execute("INSERT INTO counter VALUES(42)", [])?;
                    Ok(())
                })
                .await
        });
        tokio::time::timeout(Duration::from_secs(5), started)
            .await
            .unwrap()
            .unwrap();
        task.abort();
        let _ = task.await;
        assert!(weak_outer.upgrade().is_some());
        assert!(weak_inner.upgrade().is_some());
        release.send(()).unwrap();
        assert_eq!(
            worker
                .run(|c| Ok(c.query_row("SELECT value FROM counter", [], |r| r.get::<_, i64>(0))?))
                .await
                .unwrap(),
            42
        );
        assert!(weak_outer.upgrade().is_none());
        assert!(weak_inner.upgrade().is_none());
        worker.shutdown().await.unwrap();
    }
}
