//! Production runtime mount for local preview process management.
//! Connects `routes/preview.rs` to `LocalPreviewScope`, `LocalPreviewRunner`,
//! `PreviewHost`, `PreviewPortRegistry`, and owner-scoped `preview.session` WS events.
use crate::routes::{auth::AuthState, preview::PreviewRoutes, preview_proxy::PreviewPortRegistry};
use crate::security::consent_manager::ConsentManager;
use std::sync::{Arc, Mutex};

#[cfg(not(unix))]
pub fn preview_routes(
    auth: AuthState,
    _consent: ConsentManager,
    _preview_ports: PreviewPortRegistry,
    _ws_hub: Arc<Mutex<Option<Arc<crate::ws::WsHub>>>>,
) -> PreviewRoutes {
    PreviewRoutes::new(auth)
}

#[cfg(unix)]
pub fn preview_routes(
    auth: AuthState,
    consent: ConsentManager,
    preview_ports: PreviewPortRegistry,
    ws_hub: Arc<Mutex<Option<Arc<crate::ws::WsHub>>>>,
) -> PreviewRoutes {
    unix_impl::preview_routes(auth, consent, preview_ports, ws_hub)
}

#[cfg(unix)]
mod unix_impl {
    use super::super::{blocking::BlockingLane, preview_authority::LocalPreviewScope};
    use crate::{
        execution::process_runner::{ProcessCancellation, ProcessPool},
        routes::{
            auth::AuthState,
            preview::{
                PreviewCall, PreviewFailure, PreviewOperation, PreviewPort, PreviewReply,
                PreviewRoutes,
            },
            preview_proxy::PreviewPortRegistry,
        },
        security::consent_manager::ConsentManager,
        services::{
            preview::{OwnedPreview, PreviewLogStream, PreviewStatus},
            preview_host::{LocalStart, PreviewHost},
            preview_process::LocalPreviewRunner,
        },
        ws::WsHub,
    };
    use serde_json::{Value, json};
    use std::{
        collections::HashMap,
        num::NonZeroU16,
        path::PathBuf,
        sync::{Arc, Mutex},
        time::Duration,
    };
    use tokio::sync::Mutex as AsyncMutex;

    const MAX_SESSIONS_PER_OWNER: usize = 4;
    const MAX_CONCURRENT_PROCESSES: u16 = 8;

    #[derive(Clone)]
    struct StartParams {
        project_root: Option<String>,
        target: Option<String>,
        command: Option<String>,
        port: Option<u16>,
        framework_hint: Option<String>,
        shared_with_agent: bool,
    }

    struct SessionMeta {
        created_at: String,
        updated_at: String,
        project_root: String,
        target: Option<String>,
        command: Option<String>,
        port: Option<u16>,
        url: Option<String>,
        registered_port: Option<u16>,
        last_start: StartParams,
    }

    struct OwnerPreviews {
        owner_id: String,
        host: PreviewHost,
        meta: HashMap<String, SessionMeta>,
        preview_ports: PreviewPortRegistry,
    }

    impl OwnerPreviews {
        fn new(
            owner_id: String,
            runner: Arc<LocalPreviewRunner>,
            preview_ports: PreviewPortRegistry,
        ) -> Result<Self, &'static str> {
            Ok(Self {
                owner_id: owner_id.clone(),
                host: PreviewHost::new(owner_id, MAX_SESSIONS_PER_OWNER, runner)?,
                meta: HashMap::new(),
                preview_ports,
            })
        }

        fn unregister_port(&mut self, session_id: &str) {
            if let Some(meta) = self.meta.get_mut(session_id)
                && let Some(port) = meta.registered_port.take()
            {
                self.preview_ports.unregister(&self.owner_id, port);
            }
        }

        fn sync_session(&mut self, session_id: &str) {
            let _ = self.host.collect_output(session_id);
            let exited = self.host.observe_exit(session_id);
            if exited {
                self.unregister_port(session_id);
                if let Some(meta) = self.meta.get_mut(session_id) {
                    meta.updated_at = now_iso();
                }
            } else if let Some((port, url, command)) = self.host.running_endpoint(session_id) {
                let url = url.to_owned();
                let command = command.to_owned();
                if let Some(meta) = self.meta.get_mut(session_id) {
                    if meta.registered_port != Some(port) {
                        if let Some(old) = meta.registered_port.take() {
                            self.preview_ports.unregister(&self.owner_id, old);
                        }
                        self.preview_ports.register(&self.owner_id, port);
                        meta.registered_port = Some(port);
                    }
                    meta.port = Some(port);
                    meta.url = Some(url);
                    meta.command = Some(command);
                    meta.updated_at = now_iso();
                }
            }
        }

        fn session_json(&self, session_id: &str) -> Value {
            let Some(state) = self.host.state(session_id) else {
                return Value::Null;
            };
            let meta = self.meta.get(session_id);
            serialize_session(state, meta)
        }

        fn logs_json(&self, session_id: &str, since_id: i64) -> Value {
            let Some(state) = self.host.state(session_id) else {
                return json!([]);
            };
            let since = u64::try_from(since_id).unwrap_or(0);
            Value::Array(
                state
                    .logs
                    .since(since)
                    .into_iter()
                    .map(|entry| {
                        json!({
                            "id": entry.id,
                            "stream": stream_str(entry.stream),
                            "text": entry.text,
                            "timestamp": entry.timestamp,
                        })
                    })
                    .collect(),
            )
        }
    }

    impl Drop for OwnerPreviews {
        fn drop(&mut self) {
            for meta in self.meta.values_mut() {
                if let Some(port) = meta.registered_port.take() {
                    self.preview_ports.unregister(&self.owner_id, port);
                }
            }
        }
    }

    struct PreviewRuntime {
        scope: LocalPreviewScope,
        runner: Arc<LocalPreviewRunner>,
        preview_ports: PreviewPortRegistry,
        ws_hub: Arc<Mutex<Option<Arc<WsHub>>>>,
        owners: AsyncMutex<HashMap<String, Arc<AsyncMutex<OwnerPreviews>>>>,
    }

    impl PreviewRuntime {
        async fn owner(
            &self,
            owner_id: &str,
        ) -> Result<Arc<AsyncMutex<OwnerPreviews>>, PreviewFailure> {
            let mut owners = self.owners.lock().await;
            if let Some(existing) = owners.get(owner_id) {
                return Ok(existing.clone());
            }
            let created = OwnerPreviews::new(
                owner_id.to_owned(),
                self.runner.clone(),
                self.preview_ports.clone(),
            )
            .map_err(|_| PreviewFailure::Failed)?;
            let handle = Arc::new(AsyncMutex::new(created));
            owners.insert(owner_id.to_owned(), handle.clone());
            Ok(handle)
        }

        fn broadcast(&self, owner_id: &str, session_id: &str, session: Value) {
            let hub = self.ws_hub.lock().ok().and_then(|guard| guard.clone());
            if let Some(hub) = hub {
                hub.broadcast_to_user_session(
                    owner_id,
                    session_id,
                    "preview.session",
                    json!({ "session": session }),
                );
            }
        }

        async fn start_with_params(
            &self,
            owner_id: String,
            session_id: String,
            params: StartParams,
            cancel: ProcessCancellation,
        ) -> Result<PreviewReply, PreviewFailure> {
            let requested = params.project_root.as_deref().map(PathBuf::from);
            let snapshot = self
                .scope
                .snapshot(owner_id.clone(), session_id.clone(), requested)
                .await
                .map_err(|_| PreviewFailure::InvalidDestination)?;
            let resolved_root = snapshot.root.to_string_lossy().into_owned();
            let owner_handle = self.owner(&owner_id).await?;

            // Stop any previous preview for this session before starting a new generation.
            {
                let mut guard = owner_handle.lock().await;
                if guard.host.state(&session_id).is_some() {
                    guard.unregister_port(&session_id);
                    guard
                        .host
                        .stop(&session_id)
                        .await
                        .map_err(|_| PreviewFailure::Failed)?;
                }
                let now = now_iso();
                let target_str = params.target.clone().unwrap_or_default();
                guard
                    .host
                    .start(LocalStart {
                        session_id: session_id.clone(),
                        project: snapshot,
                        command: params.command.clone(),
                        target: target_str,
                        port: params.port,
                        framework_hint: params.framework_hint.clone(),
                        shared_with_agent: params.shared_with_agent,
                    })
                    .map_err(|_| PreviewFailure::Failed)?;
                guard.meta.insert(
                    session_id.clone(),
                    SessionMeta {
                        created_at: now.clone(),
                        updated_at: now,
                        project_root: resolved_root,
                        target: params.target.clone(),
                        command: params.command.clone(),
                        port: params.port,
                        url: None,
                        registered_port: None,
                        last_start: params,
                    },
                );
                let starting = guard.session_json(&session_id);
                self.broadcast(&owner_id, &session_id, starting);
            }

            // Poll startup completion without holding the per-owner mutex across awaits so
            // concurrent status/logs/stop calls on the same owner remain responsive.
            loop {
                if cancel.is_cancelled() {
                    let mut guard = owner_handle.lock().await;
                    guard.unregister_port(&session_id);
                    let _ = guard.host.stop(&session_id).await;
                    return Err(PreviewFailure::Failed);
                }
                {
                    let mut guard = owner_handle.lock().await;
                    let completed = guard
                        .host
                        .complete_start(&session_id)
                        .await
                        .map_err(|_| PreviewFailure::Failed)?;
                    guard.sync_session(&session_id);
                    let status = guard.host.state(&session_id).map(|s| s.status);
                    if completed || !matches!(status, Some(PreviewStatus::Starting)) {
                        let session = guard.session_json(&session_id);
                        self.broadcast(&owner_id, &session_id, session.clone());
                        return Ok(PreviewReply::Value(session));
                    }
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        }

        async fn handle(
            self: Arc<Self>,
            call: PreviewCall,
            cancel: ProcessCancellation,
        ) -> Result<PreviewReply, PreviewFailure> {
            match call.operation {
                PreviewOperation::Session => {
                    let owner_handle = self.owner(&call.owner_id).await?;
                    let mut guard = owner_handle.lock().await;
                    let _ = guard.host.complete_start(&call.session_id).await;
                    guard.sync_session(&call.session_id);
                    Ok(PreviewReply::Value(guard.session_json(&call.session_id)))
                }
                PreviewOperation::Logs { since_id } => {
                    let owner_handle = self.owner(&call.owner_id).await?;
                    let mut guard = owner_handle.lock().await;
                    let _ = guard.host.complete_start(&call.session_id).await;
                    guard.sync_session(&call.session_id);
                    Ok(PreviewReply::Value(
                        guard.logs_json(&call.session_id, since_id),
                    ))
                }
                PreviewOperation::Start {
                    project_root,
                    target,
                    command,
                    port,
                    framework_hint,
                } => {
                    let port = match port {
                        None => None,
                        Some(p)
                            if p.is_finite()
                                && (1.0..=65535.0).contains(&p)
                                && p.fract() == 0.0 =>
                        {
                            Some(p as u16)
                        }
                        Some(_) => return Err(PreviewFailure::InvalidDestination),
                    };
                    self.start_with_params(
                        call.owner_id,
                        call.session_id,
                        StartParams {
                            project_root,
                            target,
                            command,
                            port,
                            framework_hint,
                            shared_with_agent: false,
                        },
                        cancel,
                    )
                    .await
                }
                PreviewOperation::Restart => {
                    let owner_handle = self.owner(&call.owner_id).await?;
                    let params = {
                        let guard = owner_handle.lock().await;
                        guard
                            .meta
                            .get(&call.session_id)
                            .map(|meta| meta.last_start.clone())
                    };
                    let Some(params) = params else {
                        return Ok(PreviewReply::Value(Value::Null));
                    };
                    self.start_with_params(call.owner_id, call.session_id, params, cancel)
                        .await
                }
                PreviewOperation::Share { shared_with_agent } => {
                    let owner_handle = self.owner(&call.owner_id).await?;
                    let mut guard = owner_handle.lock().await;
                    if !guard.host.set_shared(&call.session_id, shared_with_agent) {
                        return Ok(PreviewReply::Value(Value::Null));
                    }
                    if let Some(meta) = guard.meta.get_mut(&call.session_id) {
                        meta.last_start.shared_with_agent = shared_with_agent;
                        meta.updated_at = now_iso();
                    }
                    let session = guard.session_json(&call.session_id);
                    self.broadcast(&call.owner_id, &call.session_id, session.clone());
                    Ok(PreviewReply::Value(session))
                }
                PreviewOperation::Stop => {
                    let owner_handle = self.owner(&call.owner_id).await?;
                    let mut guard = owner_handle.lock().await;
                    if guard.host.state(&call.session_id).is_none() {
                        return Ok(PreviewReply::Value(json!(false)));
                    }
                    guard.unregister_port(&call.session_id);
                    guard
                        .host
                        .stop(&call.session_id)
                        .await
                        .map_err(|_| PreviewFailure::Failed)?;
                    let stopped = guard.meta.remove(&call.session_id).map(|meta| {
                        json!({
                            "id": call.session_id,
                            "sessionId": call.session_id,
                            "projectRoot": meta.project_root,
                            "mode": "local",
                            "status": "stopped",
                            "target": meta.target,
                            "command": meta.command,
                            "port": Value::Null,
                            "url": Value::Null,
                            "browserId": Value::Null,
                            "sharedWithAgent": meta.last_start.shared_with_agent,
                            "processId": Value::Null,
                            "containerId": Value::Null,
                            "logs": [],
                            "browserEvents": [],
                            "metrics": Value::Null,
                            "remoteBrowser": Value::Null,
                            "lastError": Value::Null,
                            "createdAt": meta.created_at,
                            "updatedAt": now_iso(),
                        })
                    });
                    if let Some(stopped) = stopped {
                        self.broadcast(&call.owner_id, &call.session_id, stopped);
                    }
                    Ok(PreviewReply::Value(json!(true)))
                }
                PreviewOperation::Screenshot
                | PreviewOperation::Inspect { .. }
                | PreviewOperation::Navigate { .. }
                | PreviewOperation::Reopen { .. }
                | PreviewOperation::History { .. }
                | PreviewOperation::Reload => Err(PreviewFailure::Unavailable),
            }
        }
    }

    pub fn preview_routes(
        auth: AuthState,
        consent: ConsentManager,
        preview_ports: PreviewPortRegistry,
        ws_hub: Arc<Mutex<Option<Arc<WsHub>>>>,
    ) -> PreviewRoutes {
        let filesystem = BlockingLane::new(NonZeroU16::new(4).expect("nonzero"));
        let scope = LocalPreviewScope::new(auth.clone(), filesystem);
        let authority = scope.launch_authority(consent);
        let runner = Arc::new(LocalPreviewRunner::new(
            ProcessPool::new(NonZeroU16::new(MAX_CONCURRENT_PROCESSES).expect("nonzero")),
            authority,
        ));
        let runtime = Arc::new(PreviewRuntime {
            scope,
            runner,
            preview_ports,
            ws_hub,
            owners: AsyncMutex::new(HashMap::new()),
        });
        let port: PreviewPort = Arc::new(move |call, cancel| {
            let runtime = runtime.clone();
            Box::pin(async move { runtime.handle(call, cancel).await })
        });
        PreviewRoutes::new(auth).with_port(port)
    }

    fn now_iso() -> String {
        chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
    }

    fn status_str(status: PreviewStatus) -> &'static str {
        match status {
            PreviewStatus::Starting => "starting",
            PreviewStatus::Ready => "ready",
            PreviewStatus::Stopping | PreviewStatus::Stopped => "stopped",
            PreviewStatus::Error => "error",
        }
    }

    fn stream_str(stream: PreviewLogStream) -> &'static str {
        match stream {
            PreviewLogStream::Stdout => "stdout",
            PreviewLogStream::Stderr => "stderr",
            PreviewLogStream::System => "system",
        }
    }

    fn serialize_session(state: &OwnedPreview, meta: Option<&SessionMeta>) -> Value {
        let now = now_iso();
        let logs: Vec<Value> = state
            .logs
            .since(0)
            .into_iter()
            .map(|entry| {
                json!({
                    "id": entry.id,
                    "stream": stream_str(entry.stream),
                    "text": entry.text,
                    "timestamp": entry.timestamp,
                })
            })
            .collect();
        json!({
            "id": state.session_id,
            "sessionId": state.session_id,
            "projectRoot": meta.map(|m| m.project_root.as_str()),
            "mode": "local",
            "status": status_str(state.status),
            "target": meta.and_then(|m| m.target.as_deref()),
            "command": meta.and_then(|m| m.command.as_deref()),
            "port": meta.and_then(|m| m.port),
            "url": meta.and_then(|m| m.url.as_deref()),
            "browserId": Value::Null,
            "sharedWithAgent": state.shared_with_agent,
            "processId": Value::Null,
            "containerId": Value::Null,
            "logs": logs,
            "browserEvents": [],
            "metrics": Value::Null,
            "remoteBrowser": Value::Null,
            "lastError": state.last_error,
            "createdAt": meta.map(|m| m.created_at.as_str()).unwrap_or(&now),
            "updatedAt": meta.map(|m| m.updated_at.as_str()).unwrap_or(&now),
        })
    }
}
