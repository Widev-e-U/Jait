//! Unregistered draft: bounded ownership and draining for Unix session supervisors.
//!
//! The caller must retain this registry until drain completes, and keep the Tokio
//! runtime alive. Naturally exited children complete through the supervisor and
//! remain accounted until their result is retired.
#![cfg(unix)]

use std::{collections::BTreeMap, io, sync::{Arc, Mutex}, time::Duration};
use tokio::sync::watch;
use super::session_supervisor::{SessionPipes, SessionSupervisor, ShutdownResult};

type Completion = Result<Arc<ShutdownResult>, String>;

struct Entry {
    stop: watch::Sender<bool>,
    completion: watch::Receiver<Option<Completion>>,
}
fn track(mut supervisor: SessionSupervisor) -> Entry {
    let (stop, mut stop_rx) = watch::channel(false);
    let (result_tx, completion) = watch::channel(None);
    tokio::spawn(async move {
        let stop_requested = async {
            if !*stop_rx.borrow() { let _ = stop_rx.changed().await; }
        };
        let result = tokio::select! {
            result = supervisor.observe() => result,
            _ = stop_requested => supervisor.shutdown().await,
        };
        // An error reports missing supervision, never successful cleanup.
        result_tx.send_replace(Some(result.map_err(|error| error.to_string())));
    });
    Entry { stop, completion }
}

struct State {
    draining: bool,
    next_id: u64,
    entries: BTreeMap<u64, Entry>,
    memory_by_id: BTreeMap<u64, u64>,
    aggregate_memory_bytes: u64,
}

/// Retains all admitted supervisors and their outcomes until the registry drops.
/// Capacity bounds both active and completed entries; callers must explicitly
/// retrieve and retire completed results to reclaim capacity. An optional memory
/// budget bounds the sum of memory bytes reported for retained entries and is
/// released only when an entry is retired, not when its child happens to exit.
pub struct SessionSupervisorRegistry {
    capacity: usize,
    memory_budget: Option<u64>,
    state: Mutex<State>,
}

pub struct DrainReport {
    pub completed: BTreeMap<u64, Completion>,
    /// IDs still awaiting a result when the deadline expired.
    pub pending: Vec<u64>,
}

impl SessionSupervisorRegistry {
    pub fn new(capacity: usize) -> Self {
        Self::with_memory_budget(capacity, None)
    }

    /// Construct a registry whose retained sessions may collectively report at
    /// most `memory_budget` bytes. Child processes are not inspected by this
    /// registry; callers report their admitted or estimated footprint.
    pub fn with_memory_budget(capacity: usize, memory_budget: Option<u64>) -> Self {
        Self {
            capacity,
            memory_budget,
            state: Mutex::new(State {
                draining: false,
                next_id: 1,
                entries: BTreeMap::new(),
                memory_by_id: BTreeMap::new(),
                aggregate_memory_bytes: 0,
            }),
        }
    }

    /// Spawn and admit atomically against drain. No child is spawned once drain
    /// starts or the registry is full. The mutex is held only during spawn/setup.
    pub fn spawn(&self, command: &mut tokio::process::Command, escalation_delay: Duration) -> io::Result<(u64, SessionPipes)> {
        self.spawn_inner(command, escalation_delay, None)
    }

    /// Atomically admit and spawn only if charging `memory_bytes` keeps the
    /// aggregate footprint within the configured budget. The charge is retained
    /// until `take_completed` retires the entry.
    pub fn spawn_with_memory(
        &self,
        command: &mut tokio::process::Command,
        escalation_delay: Duration,
        memory_bytes: u64,
    ) -> io::Result<(u64, SessionPipes)> {
        self.spawn_inner(command, escalation_delay, Some(memory_bytes))
    }

    fn spawn_inner(
        &self,
        command: &mut tokio::process::Command,
        escalation_delay: Duration,
        memory_bytes: Option<u64>,
    ) -> io::Result<(u64, SessionPipes)> {
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        if state.draining { return Err(io::Error::new(io::ErrorKind::BrokenPipe, "session registry is draining")); }
        if state.entries.len() >= self.capacity { return Err(io::Error::new(io::ErrorKind::WouldBlock, "session registry is full")); }
        if state.next_id == u64::MAX { return Err(io::Error::new(io::ErrorKind::Other, "session IDs exhausted")); }
        let charge = memory_bytes.unwrap_or(0);
        let aggregate = state.aggregate_memory_bytes.checked_add(charge)
            .ok_or_else(|| io::Error::new(io::ErrorKind::WouldBlock, "session memory budget exceeded"))?;
        if self.memory_budget.is_some_and(|budget| aggregate > budget) {
            return Err(io::Error::new(io::ErrorKind::WouldBlock, "session memory budget exceeded"));
        }
        tokio::runtime::Handle::try_current().map_err(|_| io::Error::new(io::ErrorKind::Other, "session registry requires a Tokio runtime"))?;
        let (supervisor, pipes) = SessionSupervisor::spawn(command, escalation_delay)?;
        let id = state.next_id;
        state.next_id += 1;
        state.entries.insert(id, track(supervisor));
        if charge != 0 {
            state.memory_by_id.insert(id, charge);
            state.aggregate_memory_bytes = aggregate;
        }
        Ok((id, pipes))
    }

    /// Record the current aggregate footprint of one retained session. A revised
    /// charge is accepted only when all charges still fit the configured budget;
    /// rejected updates leave the prior charge intact.
    pub fn set_memory_bytes(&self, id: u64, memory_bytes: u64) -> io::Result<()> {
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        if !state.entries.contains_key(&id) {
            return Err(io::Error::new(io::ErrorKind::NotFound, "session is not owned by this registry"));
        }
        let current = state.memory_by_id.get(&id).copied().unwrap_or(0);
        let without_current = state.aggregate_memory_bytes - current;
        let aggregate = without_current.checked_add(memory_bytes)
            .ok_or_else(|| io::Error::new(io::ErrorKind::WouldBlock, "session memory budget exceeded"))?;
        if self.memory_budget.is_some_and(|budget| aggregate > budget) {
            return Err(io::Error::new(io::ErrorKind::WouldBlock, "session memory budget exceeded"));
        }
        if memory_bytes == 0 {
            state.memory_by_id.remove(&id);
        } else {
            state.memory_by_id.insert(id, memory_bytes);
        }
        state.aggregate_memory_bytes = aggregate;
        Ok(())
    }

    /// Current sum of memory bytes reported for retained sessions.
    pub fn aggregate_memory_bytes(&self) -> u64 {
        self.state.lock().unwrap_or_else(|error| error.into_inner()).aggregate_memory_bytes
    }

    /// Retrieve and retire a completed entry. Pending or unknown IDs return
    /// None; pending entries remain owned. The caller must inspect the outcome.
    pub fn take_completed(&self, id: u64) -> Option<Completion> {
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        let entry = state.entries.get(&id)?;
        let result = match entry.completion.borrow().clone() {
            Some(result) => result,
            None if entry.completion.has_changed().is_err() => {
                // The sender may publish and close between the first borrow and
                // the closed check, so inspect its final value once more.
                entry.completion.borrow().clone().unwrap_or_else(||
                    Err("supervisor task ended without a result".into()))
            }
            None => return None,
        };
        state.entries.remove(&id);
        if let Some(charge) = state.memory_by_id.remove(&id) {
            state.aggregate_memory_bytes -= charge;
        }
        Some(result)
    }

    /// Stop one session. Its outcome remains available to a later drain.
    pub fn request_stop(&self, id: u64) -> bool {
        let state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        state.entries.get(&id).is_some_and(|entry| entry.stop.send(true).is_ok())
    }

    /// Synchronously close admission and request all existing sessions stop.
    /// This may be called from a shutdown guard before any async drain is polled.
    pub fn begin_drain(&self) {
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        state.draining = true;
        for entry in state.entries.values() { let _ = entry.stop.send(true); }
    }

    /// Begin draining when first polled, then await outcomes until the deadline.
    /// Cancellation after polling does not cancel the independent shutdown tasks.
    pub async fn drain(&self, timeout: Duration) -> DrainReport {
        self.begin_drain();
        let entries: Vec<_> = {
            let state = self.state.lock().unwrap_or_else(|error| error.into_inner());
            state.entries.iter().map(|(&id, entry)| (id, entry.completion.clone())).collect()
        };
        let deadline = tokio::time::Instant::now() + timeout;
        let mut completed = BTreeMap::new();
        let mut pending = Vec::new();
        for (id, mut receiver) in entries {
            let result = loop {
                if let Some(result) = receiver.borrow().clone() { break Some(result); }
                match tokio::time::timeout_at(deadline, receiver.changed()).await {
                    Ok(Ok(())) => {},
                    Ok(Err(_)) => break Some(Err("supervisor task ended without a result".into())),
                    Err(_) => break None,
                }
            };
            match result { Some(result) => { completed.insert(id, result); }, None => pending.push(id) }
        }
        DrainReport { completed, pending }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::process::Command;

    fn spawn(registry: &SessionSupervisorRegistry, delay: Duration) -> io::Result<u64> {
        let mut command = Command::new("sh");
        command.arg("-c").arg("exec sleep 30");
        registry.spawn(&mut command, delay).map(|(id, _)| id)
    }

    fn spawn_with_memory(
        registry: &SessionSupervisorRegistry,
        delay: Duration,
        memory_bytes: u64,
    ) -> io::Result<u64> {
        let mut command = Command::new("sh");
        command.arg("-c").arg("exec sleep 30");
        registry
            .spawn_with_memory(&mut command, delay, memory_bytes)
            .map(|(id, _)| id)
    }

    #[tokio::test]
    async fn drain_rejects_admission_and_retains_results() {
        let registry = SessionSupervisorRegistry::new(2);
        let id = spawn(&registry, Duration::from_millis(20)).unwrap();
        let report = registry.drain(Duration::from_secs(2)).await;
        assert!(report.pending.is_empty());
        assert!(report.completed[&id].as_ref().unwrap().exit.is_ok());
        assert_eq!(spawn(&registry, Duration::from_millis(1)).unwrap_err().kind(), io::ErrorKind::BrokenPipe);
        assert!(registry.drain(Duration::ZERO).await.completed.contains_key(&id));
    }

    #[tokio::test]
    async fn begin_drain_works_without_polling_drain_future() {
        let registry = SessionSupervisorRegistry::new(2);
        let first = spawn(&registry, Duration::from_millis(1)).unwrap();
        let unpolled = registry.drain(Duration::from_secs(1));
        drop(unpolled);
        // Constructing and dropping an unpolled future does not start draining.
        let second = spawn(&registry, Duration::from_millis(1)).unwrap();
        registry.begin_drain();
        assert_eq!(spawn(&registry, Duration::ZERO).unwrap_err().kind(), io::ErrorKind::BrokenPipe);
        let report = registry.drain(Duration::from_secs(2)).await;
        assert!(report.pending.is_empty());
        for id in [first, second] {
            assert!(report.completed[&id].as_ref().unwrap().exit.is_ok());
        }
    }

    #[tokio::test]
    async fn deadline_and_cancelled_wait_preserve_cleanup_for_retry() {
        let registry = SessionSupervisorRegistry::new(1);
        let id = spawn(&registry, Duration::from_millis(100)).unwrap();
        let mut drain = Box::pin(registry.drain(Duration::from_secs(2)));
        assert!(tokio::time::timeout(Duration::from_millis(5), &mut drain).await.is_err());
        drop(drain);
        let report = registry.drain(Duration::ZERO).await;
        assert_eq!(report.pending, vec![id]);
        let report = registry.drain(Duration::from_secs(2)).await;
        assert!(report.pending.is_empty());
        assert!(report.completed[&id].as_ref().unwrap().exit.is_ok());
    }

    #[tokio::test]
    async fn completed_result_can_be_retired_to_reclaim_capacity() {
        let registry = SessionSupervisorRegistry::new(1);
        let id = spawn(&registry, Duration::from_millis(1)).unwrap();
        assert!(registry.take_completed(id).is_none());
        assert_eq!(spawn(&registry, Duration::ZERO).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert!(registry.request_stop(id));
        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        loop {
            if let Some(result) = registry.take_completed(id) { assert!(result.unwrap().exit.is_ok()); break; }
            assert!(tokio::time::Instant::now() < deadline);
            tokio::task::yield_now().await;
        }
        let next = spawn(&registry, Duration::from_millis(1)).unwrap();
        assert_ne!(id, next);
        assert!(registry.drain(Duration::from_secs(2)).await.completed[&next].as_ref().unwrap().exit.is_ok());
    }

    #[tokio::test]
    async fn inner_task_failure_is_visible_without_stop() {
        let registry = SessionSupervisorRegistry::new(1);
        registry.state.lock().unwrap().entries.insert(99, track(SessionSupervisor::failed_for_test()));
        let deadline = tokio::time::Instant::now() + Duration::from_secs(1);
        let failure = loop {
            if let Some(result) = registry.take_completed(99) { break result.unwrap_err(); }
            assert!(tokio::time::Instant::now() < deadline);
            tokio::task::yield_now().await;
        };
        assert!(failure.contains("stopped before cleanup"));
        let id = spawn(&registry, Duration::from_millis(1)).unwrap();
        assert!(registry.drain(Duration::from_secs(2)).await.completed[&id].as_ref().unwrap().exit.is_ok());
    }

    #[tokio::test]
    async fn task_failure_can_be_retrieved_and_retired() {
        let registry = SessionSupervisorRegistry::new(1);
        let (stop, _stop_rx) = watch::channel(false);
        let (result_tx, completion) = watch::channel(None);
        registry.state.lock().unwrap().entries.insert(99, Entry { stop, completion });
        assert!(registry.take_completed(99).is_none());
        drop(result_tx);
        assert_eq!(registry.take_completed(99).unwrap().unwrap_err(), "supervisor task ended without a result");
        assert!(registry.take_completed(99).is_none());
        let id = spawn(&registry, Duration::from_millis(1)).unwrap();
        assert!(registry.drain(Duration::from_secs(2)).await.completed[&id].as_ref().unwrap().exit.is_ok());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn concurrent_spawn_and_drain_do_not_lose_a_child() {
        let registry = Arc::new(SessionSupervisorRegistry::new(1));
        let barrier = Arc::new(tokio::sync::Barrier::new(2));
        let worker_registry = registry.clone();
        let worker_barrier = barrier.clone();
        let worker = tokio::spawn(async move {
            worker_barrier.wait().await;
            spawn(&worker_registry, Duration::from_millis(1))
        });
        barrier.wait().await;
        let report = registry.drain(Duration::from_secs(2)).await;
        match worker.await.unwrap() {
            Ok(id) => assert!(report.completed.contains_key(&id)),
            Err(error) => assert_eq!(error.kind(), io::ErrorKind::BrokenPipe),
        }
        assert!(report.pending.is_empty());
    }

    #[tokio::test]
    async fn aggregate_memory_budget_rejects_updates_and_releases_on_retire() {
        let registry = SessionSupervisorRegistry::with_memory_budget(3, Some(10));
        let first = spawn_with_memory(&registry, Duration::from_millis(1), 6).unwrap();
        assert_eq!(registry.aggregate_memory_bytes(), 6);
        let rejected = spawn_with_memory(&registry, Duration::from_millis(1), 5).unwrap_err();
        assert_eq!(rejected.kind(), io::ErrorKind::WouldBlock);
        assert_eq!(registry.state.lock().unwrap().entries.len(), 1);
        assert_eq!(registry.aggregate_memory_bytes(), 6);

        let second = spawn_with_memory(&registry, Duration::from_millis(1), 4).unwrap();
        assert_eq!(registry.aggregate_memory_bytes(), 10);
        assert_eq!(
            registry.set_memory_bytes(first, 7).unwrap_err().kind(),
            io::ErrorKind::WouldBlock
        );
        assert_eq!(registry.aggregate_memory_bytes(), 10);
        registry.set_memory_bytes(first, 3).unwrap();
        assert_eq!(registry.aggregate_memory_bytes(), 7);
        assert_eq!(
            registry.set_memory_bytes(u64::MAX, 1).unwrap_err().kind(),
            io::ErrorKind::NotFound
        );

        assert!(registry.request_stop(first));
        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        let first_result = loop {
            if let Some(result) = registry.take_completed(first) { break result; }
            assert!(tokio::time::Instant::now() < deadline);
            tokio::task::yield_now().await;
        };
        assert!(first_result.unwrap().exit.is_ok());
        assert_eq!(registry.aggregate_memory_bytes(), 4);

        let third = spawn_with_memory(&registry, Duration::from_millis(1), 6).unwrap();
        assert_eq!(registry.aggregate_memory_bytes(), 10);
        assert!(registry.request_stop(second));
        assert!(registry.request_stop(third));
        let report = registry.drain(Duration::from_secs(2)).await;
        assert!(report.pending.is_empty());
        assert_eq!(registry.aggregate_memory_bytes(), 10);
        assert!(registry.take_completed(second).unwrap().unwrap().exit.is_ok());
        assert!(registry.take_completed(third).unwrap().unwrap().exit.is_ok());
        assert_eq!(registry.aggregate_memory_bytes(), 0);
    }

    #[tokio::test]
    async fn aggregate_memory_budget_rejects_overflow_without_wrapping() {
        let registry = SessionSupervisorRegistry::with_memory_budget(2, Some(u64::MAX));
        let first = spawn_with_memory(&registry, Duration::from_millis(1), 1).unwrap();
        let second = spawn_with_memory(&registry, Duration::from_millis(1), 1).unwrap();
        let error = registry.set_memory_bytes(second, u64::MAX).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
        assert_eq!(registry.aggregate_memory_bytes(), 2);
        assert!(registry.request_stop(first));
        assert!(registry.request_stop(second));
        let report = registry.drain(Duration::from_secs(2)).await;
        assert!(report.pending.is_empty());
        assert!(registry.take_completed(first).unwrap().unwrap().exit.is_ok());
        assert!(registry.take_completed(second).unwrap().unwrap().exit.is_ok());
        assert_eq!(registry.aggregate_memory_bytes(), 0);
    }
}
