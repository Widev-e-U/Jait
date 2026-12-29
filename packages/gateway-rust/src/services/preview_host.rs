//! Local preview process and isolated public browser ownership.
//! One host belongs to one authenticated owner and must be serialized by its caller.
//! Launch authorization remains the responsibility of `LocalPreviewRunner`'s
//! trusted authority. This slice does not create browsers or implement HTTP APIs.
use super::preview::{
    PreviewAction, PreviewGeneration, PreviewLogStream, PreviewOwner, PreviewResources,
    PreviewStatus,
};
use super::preview_process::{
    LocalPreviewRunner, PreviewProcess, PreviewReadiness, PreviewStartError, PreviewStartInput,
};
use super::preview_runner::ProjectSnapshot;
use crate::execution::process_runner::ProcessCancellation;
use std::{collections::HashMap, net::SocketAddr, sync::Arc};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

pub struct LocalStart {
    pub session_id: String,
    /// Must originate from the authorized filesystem resolver.
    pub project: ProjectSnapshot,
    pub command: Option<String>,
    pub target: String,
    pub port: Option<u16>,
    pub framework_hint: Option<String>,
    pub shared_with_agent: bool,
}

enum Effect {
    Starting {
        cancel: ProcessCancellation,
        task: JoinHandle<Result<PreviewProcess, PreviewStartError>>,
    },
    Running(PreviewProcess),
    /// No project process, port mapping or local readiness probe.
    Public {
        url: url::Url,
        revoked: ProcessCancellation,
    },
    Cleaning(JoinHandle<Result<(), String>>),
    /// A cleanup error cannot be treated as proof that the process group is gone.
    CleanupUnconfirmed,
}

const OUTPUT_QUEUE_CAPACITY: usize = 64;

enum OriginReadiness {
    Project(PreviewReadiness),
    Public(ProcessCancellation),
}

/// A live origin bound to the owner, chat and generation that acquired consent.
/// A project origin also carries its exact readiness peer.
pub struct ReadyPreviewOrigin {
    owner: String,
    session_id: String,
    url: url::Url,
    readiness: OriginReadiness,
}

impl ReadyPreviewOrigin {
    pub fn owner(&self) -> &str {
        &self.owner
    }

    pub fn session_id(&self) -> &str {
        &self.session_id
    }

    pub fn url(&self) -> &url::Url {
        &self.url
    }

    pub fn peer(&self) -> Option<SocketAddr> {
        match &self.readiness {
            OriginReadiness::Project(probe) => Some(probe.peer),
            OriginReadiness::Public(_) => None,
        }
    }

    pub fn is_current(&self) -> bool {
        match &self.readiness {
            OriginReadiness::Project(probe) => probe.is_current(),
            OriginReadiness::Public(revoked) => !revoked.is_cancelled(),
        }
    }
}

pub struct PreviewHost {
    owner_id: String,
    owner: PreviewOwner,
    runner: Arc<LocalPreviewRunner>,
    effects: HashMap<String, Effect>,
    output: HashMap<String, mpsc::Receiver<(PreviewLogStream, String)>>,
}

impl PreviewHost {
    pub fn new(
        owner_id: String,
        max_sessions: usize,
        runner: Arc<LocalPreviewRunner>,
    ) -> Result<Self, &'static str> {
        if owner_id.is_empty() || owner_id.len() > 1024 || max_sessions == 0 {
            return Err("invalid preview host configuration");
        }
        Ok(Self {
            owner_id,
            owner: PreviewOwner::new(max_sessions),
            runner,
            effects: HashMap::new(),
            output: HashMap::new(),
        })
    }

    pub fn state(&self, session_id: &str) -> Option<&super::preview::OwnedPreview> {
        self.owner.get(session_id)
    }

    pub fn set_shared(&mut self, session_id: &str, shared: bool) -> bool {
        self.owner.set_shared(session_id, shared)
    }

    pub fn running_endpoint(&self, session_id: &str) -> Option<(u16, &str, &str)> {
        match self.effects.get(session_id) {
            Some(Effect::Running(process)) => Some((process.port, &process.url, &process.command)),
            _ => None,
        }
    }

    /// The launch probe's approved origin for the current ready generation.
    pub fn ready_origin(
        &self,
        session_id: &str,
        generation: PreviewGeneration,
    ) -> Option<ReadyPreviewOrigin> {
        let session = self.owner.get(session_id)?;
        if session.generation != generation || session.status != PreviewStatus::Ready {
            return None;
        }
        let (url, readiness) = match self.effects.get(session_id)? {
            Effect::Running(process) => (
                url::Url::parse(&process.url).ok()?,
                OriginReadiness::Project(process.readiness()?),
            ),
            Effect::Public { url, revoked } if !revoked.is_cancelled() => {
                (url.clone(), OriginReadiness::Public(revoked.clone()))
            }
            _ => return None,
        };
        Some(ReadyPreviewOrigin {
            owner: self.owner_id.clone(),
            session_id: session_id.to_owned(),
            url,
            readiness,
        })
    }

    pub fn ready_origin_peer(
        &self,
        session_id: &str,
        generation: PreviewGeneration,
    ) -> Option<SocketAddr> {
        self.ready_origin(session_id, generation)?.peer()
    }

    /// Transfer a bounded batch of process output into the owning generation's log.
    pub fn collect_output(&mut self, session_id: &str) -> Result<(), &'static str> {
        let Some((session, output)) = self
            .owner
            .get(session_id)
            .zip(self.output.get_mut(session_id))
        else {
            return Ok(());
        };
        let generation = session.generation;
        for _ in 0..OUTPUT_QUEUE_CAPACITY {
            let Ok((stream, text)) = output.try_recv() else {
                break;
            };
            self.owner
                .append_log(session_id, generation, stream, &text, || {
                    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
                })?;
        }
        Ok(())
    }

    /// Observe one running process without consuming its cleanup handle. The
    /// serialized host supervisor must call this for active sessions; no task or
    /// timer is created per preview. Returns true only on the first exit report.
    pub fn observe_exit(&mut self, session_id: &str) -> bool {
        if !matches!(self.effects.get(session_id), Some(Effect::Running(process)) if process.is_finished())
        {
            return false;
        }
        let Some(session) = self.owner.get(session_id) else {
            return false;
        };
        self.owner.process_exited(
            session_id,
            session.generation,
            "Preview process exited".to_owned(),
        )
    }

    /// Reserve a browser slot after URL review. No executable project parameters
    /// are accepted. The viewer stays in Starting until its launch is verified.
    #[cfg(unix)]
    pub(crate) fn start_public(
        &mut self,
        session_id: &str,
        url: url::Url,
    ) -> Result<PreviewGeneration, &'static str> {
        let PreviewAction::Start(generation) = self.owner.start(session_id, true)? else {
            return Err("Cannot reserve browser session");
        };
        self.effects.insert(
            session_id.to_owned(),
            Effect::Public {
                url,
                revoked: ProcessCancellation::default(),
            },
        );
        self.owner.started(
            session_id,
            generation,
            PreviewResources {
                runner: None,
                browser: None,
            },
        );
        Ok(generation)
    }

    /// Admission is synchronous; the caller can subsequently cancel startup.
    pub fn start(&mut self, input: LocalStart) -> Result<PreviewGeneration, &'static str> {
        let PreviewAction::Start(generation) = self
            .owner
            .start(&input.session_id, input.shared_with_agent)?
        else {
            unreachable!()
        };
        let id = input.session_id.clone();
        let owner_id = self.owner_id.clone();
        let runner = self.runner.clone();
        let cancel = ProcessCancellation::default();
        let task_cancel = cancel.clone();
        let (send_output, output) = mpsc::channel(OUTPUT_QUEUE_CAPACITY);
        self.output.insert(id.clone(), output);
        let task = tokio::spawn(async move {
            runner
                .start_with_output(
                    PreviewStartInput {
                        owner_id: &owner_id,
                        session_id: &input.session_id,
                        project: &input.project,
                        command: input.command.as_deref(),
                        target: &input.target,
                        port: input.port,
                        framework_hint: input.framework_hint.as_deref(),
                    },
                    task_cancel,
                    Arc::new(move |stderr, text| {
                        let stream = if stderr {
                            PreviewLogStream::Stderr
                        } else {
                            PreviewLogStream::Stdout
                        };
                        if let Ok(permit) = send_output.try_reserve() {
                            permit.send((stream, text.to_owned()));
                        }
                    }),
                )
                .await
        });
        self.effects.insert(id, Effect::Starting { cancel, task });
        Ok(generation)
    }

    /// Harvest a completed startup without blocking the serialized owner.
    pub async fn complete_start(&mut self, session_id: &str) -> Result<bool, String> {
        let Some(Effect::Starting { task, .. }) = self.effects.get(session_id) else {
            return Ok(false);
        };
        if !task.is_finished() {
            return Ok(false);
        }
        self.await_start(session_id).await
    }

    /// Await an in-flight startup to completion and apply its outcome to state.
    pub async fn await_start(&mut self, session_id: &str) -> Result<bool, String> {
        let Some(Effect::Starting { task, .. }) = self.effects.get_mut(session_id) else {
            return Ok(false);
        };
        let result = task
            .await
            .map_err(|_| {
                PreviewStartError::CleanupUnconfirmed("Preview startup task failed".to_string())
            })
            .and_then(|r| r);
        let generation = self
            .owner
            .get(session_id)
            .ok_or("Preview state missing")?
            .generation;
        match result {
            Ok(mut process) => {
                let resources = PreviewResources {
                    runner: Some(session_id.to_owned()),
                    browser: None,
                };
                match self.owner.started(session_id, generation, resources) {
                    PreviewAction::None => {
                        self.effects
                            .insert(session_id.to_owned(), Effect::Running(process));
                    }
                    _ => {
                        // Store the cleanup task before awaiting it: a dropped caller
                        // must leave a joinable owner for a subsequent stop attempt.
                        let task = tokio::spawn(async move { process.stop().await.map(|_| ()) });
                        self.effects
                            .insert(session_id.to_owned(), Effect::Cleaning(task));
                        if let Some(Effect::Cleaning(task)) = self.effects.get_mut(session_id) {
                            match task.await {
                                Ok(Ok(())) => {
                                    self.effects.remove(session_id);
                                }
                                _ => {
                                    self.effects
                                        .insert(session_id.to_owned(), Effect::CleanupUnconfirmed);
                                    return Err("Preview cleanup unconfirmed".into());
                                }
                            }
                        }
                    }
                }
            }
            Err(error) => {
                let (message, clean) = match error {
                    PreviewStartError::NoProcess(message) => (message, true),
                    PreviewStartError::CleanupUnconfirmed(message) => (message, false),
                };
                let action = self.owner.failed(
                    session_id,
                    generation,
                    message,
                    PreviewResources {
                        runner: None,
                        browser: None,
                    },
                );
                if clean {
                    self.effects.remove(session_id);
                    if matches!(action, PreviewAction::CancelAndCleanup { .. }) {
                        self.owner.finish_stop(session_id, generation, true);
                    }
                } else {
                    self.effects
                        .insert(session_id.to_owned(), Effect::CleanupUnconfirmed);
                }
            }
        }
        Ok(true)
    }

    /// Cancel startup and await its completion, or stop the owned process. If this
    /// future is dropped, handles remain in the host for a subsequent stop call.
    pub async fn stop(&mut self, session_id: &str) -> Result<(), String> {
        let action = self.owner.stop(session_id);
        let generation = match action {
            PreviewAction::CancelAndCleanup { generation, .. } => generation,
            PreviewAction::None => match self.owner.get(session_id) {
                Some(s) => s.generation,
                None => return Ok(()),
            },
            _ => return Err("Unexpected preview stop action".into()),
        };
        self.cleanup(session_id, generation).await
    }

    pub async fn browser_failed(
        &mut self,
        session_id: &str,
        generation: PreviewGeneration,
        error: &str,
    ) -> Result<(), String> {
        if matches!(
            self.owner
                .browser_failed(session_id, generation, error.to_owned()),
            PreviewAction::CancelAndCleanup { .. }
        ) {
            self.cleanup(session_id, generation).await?;
        }
        Ok(())
    }

    async fn cleanup(
        &mut self,
        session_id: &str,
        generation: PreviewGeneration,
    ) -> Result<(), String> {
        self.output.remove(session_id);
        if let Some(Effect::Public { revoked, .. }) = self.effects.get(session_id) {
            revoked.cancel();
            self.effects.remove(session_id);
        }
        if let Some(Effect::Starting { cancel, task }) = self.effects.get_mut(session_id) {
            cancel.cancel();
            let result = task.await;
            match result {
                Ok(Ok(process)) => {
                    self.effects
                        .insert(session_id.to_owned(), Effect::Running(process));
                }
                Ok(Err(PreviewStartError::NoProcess(_))) => {
                    self.effects.remove(session_id);
                }
                Ok(Err(PreviewStartError::CleanupUnconfirmed(_))) => {
                    self.effects
                        .insert(session_id.to_owned(), Effect::CleanupUnconfirmed);
                }
                Err(_) => {
                    self.effects
                        .insert(session_id.to_owned(), Effect::CleanupUnconfirmed);
                }
            }
        }
        if matches!(self.effects.get(session_id), Some(Effect::Running(_))) {
            let Some(Effect::Running(mut process)) = self.effects.remove(session_id) else {
                unreachable!()
            };
            process.revoke();
            let task = tokio::spawn(async move { process.stop().await.map(|_| ()) });
            self.effects
                .insert(session_id.to_owned(), Effect::Cleaning(task));
        }
        if let Some(Effect::Cleaning(task)) = self.effects.get_mut(session_id) {
            match task.await {
                Ok(Ok(())) => {
                    self.effects.remove(session_id);
                }
                _ => {
                    self.effects
                        .insert(session_id.to_owned(), Effect::CleanupUnconfirmed);
                }
            }
        }
        if self.effects.contains_key(session_id) {
            return Err("Preview cleanup unconfirmed".into());
        }
        if !self.owner.finish_stop(session_id, generation, true) {
            return Err("Preview cleanup acknowledgement rejected".into());
        }
        Ok(())
    }
}

impl Drop for PreviewHost {
    fn drop(&mut self) {
        for effect in self.effects.values_mut() {
            match effect {
                Effect::Starting { cancel, task } => {
                    cancel.cancel();
                    task.abort();
                }
                Effect::Public { revoked, .. } => revoked.cancel(),
                Effect::Cleaning(task) => task.abort(),
                _ => {}
            }
        }
        // Running leases cancel and abort their owned process tasks on drop.
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::execution::process_runner::ProcessPool;
    use std::{
        collections::HashSet,
        num::NonZeroU16,
        sync::atomic::{AtomicUsize, Ordering},
    };

    #[cfg(unix)]
    #[tokio::test]
    async fn public_browser_has_no_project_endpoint_and_revokes_stale_handles() {
        let runner = Arc::new(LocalPreviewRunner::new(
            ProcessPool::new(NonZeroU16::MIN),
            Arc::new(|_| panic!("public browsers must never launch a project command")),
        ));
        let mut host = PreviewHost::new("owner".into(), 1, runner).unwrap();
        let url = url::Url::parse("https://example.com/").unwrap();
        let generation = host.start_public("chat", url.clone()).unwrap();
        let origin = host.ready_origin("chat", generation).unwrap();
        assert_eq!(origin.url(), &url);
        assert!(origin.is_current());
        assert_eq!(origin.peer(), None);
        assert!(host.running_endpoint("chat").is_none());
        assert!(host.ready_origin("other", generation).is_none());
        assert!(host.start_public("other", url.clone()).is_err());
        assert!(host.start_public("chat", url.clone()).is_err());
        assert!(host.set_shared("chat", false));
        assert!(!host.state("chat").unwrap().shared_with_agent);
        host.stop("chat").await.unwrap();
        assert!(!origin.is_current());
        let next = host.start_public("chat", url).unwrap();
        assert!(host.ready_origin("chat", generation).is_none());
        let current = host.ready_origin("chat", next).unwrap();
        drop(host);
        assert!(!current.is_current());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn ready_origin_tracks_the_connected_peer_and_generation() {
        use crate::{
            execution::process_runner::ProcessRequest,
            services::preview_process::ApprovedPreviewLaunch,
        };
        use std::{
            net::Ipv6Addr,
            time::{Duration, Instant},
        };
        use tokio::{
            io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
            net::{TcpListener, TcpSocket},
        };

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let peer = listener.local_addr().unwrap();
        let v6 = (Ipv6Addr::LOCALHOST, peer.port()).into();
        // Reserve the first approved address without listening on it.
        let reserved = TcpSocket::new_v6().unwrap();
        reserved.bind(v6).unwrap();
        let server = tokio::spawn(async move {
            loop {
                let (stream, _) = listener.accept().await.unwrap();
                let mut stream = BufReader::new(stream);
                let mut line = String::new();
                while stream.read_line(&mut line).await.unwrap() != 0 && line != "\r\n" {
                    line.clear();
                }
                stream
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                    .await
                    .unwrap();
            }
        });
        let runner = Arc::new(LocalPreviewRunner::new(
            ProcessPool::new(NonZeroU16::new(1).unwrap()),
            Arc::new(move |launch| {
                Box::pin(async move {
                    Ok(ApprovedPreviewLaunch {
                        process: ProcessRequest {
                            argv: vec!["/bin/sleep".into(), "30".into()],
                            cwd: launch.root,
                            environment: HashMap::new(),
                            input: None,
                            timeout: Duration::from_secs(30),
                            output_limit: 1024,
                        },
                        addresses: vec![v6, peer],
                        expires_at: Instant::now() + Duration::from_secs(30),
                        revalidate: Box::new(|_| Box::pin(std::future::ready(Ok(())))),
                    })
                })
            }),
        ));
        let mut host = PreviewHost::new("owner".into(), 1, runner).unwrap();
        let start = || LocalStart {
            session_id: "session".into(),
            project: ProjectSnapshot {
                root: std::env::current_dir().unwrap(),
                package: None,
                files: HashSet::new(),
                ancestor_locks: vec![],
                applications: vec![],
            },
            command: Some("sleep 30".into()),
            target: format!("http://localhost:{}/", peer.port()),
            port: Some(peer.port()),
            framework_hint: None,
            shared_with_agent: false,
        };
        let first = host.start(start()).unwrap();
        assert_eq!(host.ready_origin_peer("session", first), None);
        assert!(
            tokio::time::timeout(Duration::from_secs(5), host.await_start("session"))
                .await
                .unwrap()
                .unwrap()
        );
        let origin = host.ready_origin("session", first).unwrap();
        assert_eq!(origin.owner(), "owner");
        assert_eq!(origin.session_id(), "session");
        assert_eq!(
            origin.url().as_str(),
            format!("http://localhost:{}/", peer.port())
        );
        assert_eq!(origin.peer(), Some(peer));
        assert!(origin.is_current());
        host.stop("session").await.unwrap();
        assert_eq!(host.ready_origin_peer("session", first), None);

        let second = host.start(start()).unwrap();
        assert_ne!(first, second);
        assert!(
            tokio::time::timeout(Duration::from_secs(5), host.await_start("session"))
                .await
                .unwrap()
                .unwrap()
        );
        assert_eq!(host.ready_origin_peer("session", second), Some(peer));
        assert_eq!(host.ready_origin_peer("session", first), None);
        assert!(!origin.is_current());
        let second_origin = host.ready_origin("session", second).unwrap();
        drop(host);
        assert!(!second_origin.is_current());
        server.abort();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn process_logs_are_available_while_startup_is_pending() {
        use crate::{
            execution::process_runner::ProcessRequest,
            services::preview_process::ApprovedPreviewLaunch,
        };
        use std::time::{Duration, Instant};

        let runner = Arc::new(LocalPreviewRunner::new(
            ProcessPool::new(NonZeroU16::new(1).unwrap()),
            Arc::new(|launch| {
                Box::pin(async move {
                    Ok(ApprovedPreviewLaunch {
                        process: ProcessRequest {
                            argv: vec!["/bin/sh".into(), "-c".into(), launch.command],
                            cwd: launch.root,
                            environment: HashMap::new(),
                            input: None,
                            timeout: Duration::from_secs(30),
                            output_limit: 1024,
                        },
                        addresses: vec![(std::net::Ipv4Addr::LOCALHOST, launch.port).into()],
                        expires_at: Instant::now() + Duration::from_secs(30),
                        revalidate: Box::new(|_| Box::pin(std::future::ready(Ok(())))),
                    })
                })
            }),
        ));
        let mut host = PreviewHost::new("owner".into(), 1, runner).unwrap();
        host.start(LocalStart {
            session_id: "session".into(),
            project: ProjectSnapshot {
                root: std::env::current_dir().unwrap(),
                package: None,
                files: HashSet::new(),
                ancestor_locks: vec![],
                applications: vec![],
            },
            command: Some(
                "printf 'preview stdout\\n'; printf 'preview stderr\\n' >&2; exec /bin/sleep 30"
                    .into(),
            ),
            target: String::new(),
            port: None,
            framework_hint: None,
            shared_with_agent: false,
        })
        .unwrap();
        let logs = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                host.collect_output("session").unwrap();
                let logs = host.state("session").unwrap().logs.since(0);
                if logs.len() >= 2 {
                    break logs;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        assert!(logs.iter().any(
            |entry| entry.stream == PreviewLogStream::Stdout && entry.text == "preview stdout"
        ));
        assert!(logs.iter().any(
            |entry| entry.stream == PreviewLogStream::Stderr && entry.text == "preview stderr"
        ));
        assert_eq!(
            host.state("session").unwrap().logs.since(logs[0].id),
            logs[1..]
        );
        host.stop("session").await.unwrap();
        assert!(host.state("session").is_none());
    }

    #[tokio::test]
    async fn denied_launch_releases_capacity_after_stop_and_never_spawns() {
        let calls = Arc::new(AtomicUsize::new(0));
        let seen = calls.clone();
        let runner = Arc::new(LocalPreviewRunner::new(
            ProcessPool::new(NonZeroU16::new(1).unwrap()),
            Arc::new(move |_| {
                seen.fetch_add(1, Ordering::SeqCst);
                Box::pin(async { Err("denied".into()) })
            }),
        ));
        let mut host = PreviewHost::new("owner".into(), 1, runner).unwrap();
        host.start(LocalStart {
            session_id: "session".into(),
            project: ProjectSnapshot {
                root: "/approved/app".into(),
                package: None,
                files: HashSet::new(),
                ancestor_locks: vec![],
                applications: vec![],
            },
            command: Some("npm run dev".into()),
            target: String::new(),
            port: Some(5173),
            framework_hint: None,
            shared_with_agent: false,
        })
        .unwrap();
        while !host.complete_start("session").await.unwrap() {
            tokio::task::yield_now().await;
        }
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(
            host.state("session").unwrap().last_error.as_deref(),
            Some("denied")
        );
        host.stop("session").await.unwrap();
        assert!(host.state("session").is_none());
        host.start(LocalStart {
            session_id: "next".into(),
            project: ProjectSnapshot {
                root: "/approved/app".into(),
                package: None,
                files: HashSet::new(),
                ancestor_locks: vec![],
                applications: vec![],
            },
            command: Some("npm run dev".into()),
            target: String::new(),
            port: Some(5173),
            framework_hint: None,
            shared_with_agent: false,
        })
        .expect("confirmed no-process denial releases capacity");
    }
    #[tokio::test]
    async fn late_start_cleanup_survives_cancelled_completion() {
        use crate::execution::process_runner::ProcessResult;
        let runner = Arc::new(LocalPreviewRunner::new(
            ProcessPool::new(NonZeroU16::new(1).unwrap()),
            Arc::new(|_| Box::pin(async { Err("unused".into()) })),
        ));
        let mut host = PreviewHost::new("owner".into(), 1, runner).unwrap();
        host.owner.start("late", false).unwrap();
        host.owner.stop("late");
        let (release, wait) = tokio::sync::oneshot::channel::<()>();
        let process_task = tokio::spawn(async move {
            let _ = wait.await;
            Ok(ProcessResult {
                output: String::new(),
                exit_code: Some(0),
                timed_out: false,
                cancelled: true,
                truncated: false,
            })
        });
        let process = PreviewProcess::for_test(process_task);
        let task = tokio::spawn(async move { Ok(process) });
        while !task.is_finished() {
            tokio::task::yield_now().await;
        }
        host.effects.insert(
            "late".into(),
            Effect::Starting {
                cancel: ProcessCancellation::default(),
                task,
            },
        );
        assert!(
            tokio::time::timeout(
                std::time::Duration::from_millis(30),
                host.complete_start("late")
            )
            .await
            .is_err()
        );
        assert!(matches!(
            host.effects.get("late"),
            Some(Effect::Cleaning(_))
        ));
        release.send(()).unwrap();
        host.stop("late").await.unwrap();
        assert!(host.state("late").is_none());
    }
    #[tokio::test]
    async fn dropping_host_aborts_process_during_pending_cleanup() {
        struct DropSignal(Option<tokio::sync::oneshot::Sender<()>>);
        impl Drop for DropSignal {
            fn drop(&mut self) {
                if let Some(sender) = self.0.take() {
                    let _ = sender.send(());
                }
            }
        }
        let runner = Arc::new(LocalPreviewRunner::new(
            ProcessPool::new(NonZeroU16::new(1).unwrap()),
            Arc::new(|_| Box::pin(async { Err("unused".into()) })),
        ));
        let mut host = PreviewHost::new("owner".into(), 1, runner).unwrap();
        let (dropped_tx, dropped_rx) = tokio::sync::oneshot::channel();
        let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();
        let process_task = tokio::spawn(async move {
            let _guard = DropSignal(Some(dropped_tx));
            let _ = ready_tx.send(());
            std::future::pending::<Result<crate::execution::process_runner::ProcessResult, String>>(
            )
            .await
        });
        ready_rx.await.unwrap();
        let mut process = PreviewProcess::for_test(process_task);
        let cleanup = tokio::spawn(async move { process.stop().await.map(|_| ()) });
        tokio::task::yield_now().await;
        host.effects
            .insert("pending".into(), Effect::Cleaning(cleanup));
        drop(host);
        tokio::time::timeout(std::time::Duration::from_secs(1), dropped_rx)
            .await
            .expect("process task must be aborted with host")
            .unwrap();
    }
    #[tokio::test]
    async fn observing_exit_marks_error_and_retains_cleanup() {
        use super::super::preview::PreviewStatus;
        use crate::execution::process_runner::ProcessResult;
        let runner = Arc::new(LocalPreviewRunner::new(
            ProcessPool::new(NonZeroU16::new(1).unwrap()),
            Arc::new(|_| Box::pin(async { Err("unused".into()) })),
        ));
        let mut host = PreviewHost::new("owner".into(), 1, runner).unwrap();
        let PreviewAction::Start(generation) = host.owner.start("session", false).unwrap() else {
            unreachable!()
        };
        assert_eq!(
            host.owner.started(
                "session",
                generation,
                PreviewResources {
                    runner: Some("session".into()),
                    browser: None
                }
            ),
            PreviewAction::None
        );
        let (release, wait) = tokio::sync::oneshot::channel::<()>();
        let task = tokio::spawn(async move {
            let _ = wait.await;
            Ok(ProcessResult {
                output: String::new(),
                exit_code: Some(1),
                timed_out: false,
                cancelled: false,
                truncated: false,
            })
        });
        host.effects.insert(
            "session".into(),
            Effect::Running(PreviewProcess::for_test(task)),
        );
        assert!(!host.observe_exit("session"));
        release.send(()).unwrap();
        while !matches!(host.effects.get("session"), Some(Effect::Running(process)) if process.is_finished())
        {
            tokio::task::yield_now().await;
        }
        assert!(host.observe_exit("session"));
        assert_eq!(host.state("session").unwrap().status, PreviewStatus::Error);
        assert!(!host.observe_exit("session"));
        assert!(matches!(
            host.effects.get("session"),
            Some(Effect::Running(_))
        ));
        host.stop("session").await.unwrap();
        assert!(host.state("session").is_none());
    }
}
