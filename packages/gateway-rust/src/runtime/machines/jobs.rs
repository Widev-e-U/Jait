use super::*;
use crate::{
    security::consent_executor::{ToolDispatchPermit, ToolResult, watch_project_authority},
    services::background_command_monitor::{Completion, ExternalOptions},
};
use futures_util::{StreamExt, stream};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Outcome {
    state: String,
    exit_code: Option<i32>,
    output: String,
    truncated: bool,
    revision: Option<String>,
    #[serde(default)]
    cleaned: bool,
    artifacts: Option<String>,
}

pub(super) type ActiveJobs =
    Arc<Mutex<std::collections::HashMap<String, (String, ProcessCancellation)>>>;

/// The UI and terminal monitor signal the same supervisor. Registration
/// never substitutes for the database checks made at dispatch and delivery.
struct ActiveJob(ActiveJobs, String);
impl Drop for ActiveJob {
    fn drop(&mut self) {
        if let Ok(mut active) = self.0.lock() {
            active.remove(&self.1);
        }
    }
}

struct CancelOnDrop(Option<ProcessCancellation>);
impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        if let Some(token) = self.0.take() {
            token.cancel();
        }
    }
}

fn fail(msg: &str) -> ToolResult {
    ToolResult::message(false, msg)
}

impl Machines {
    pub(crate) async fn cancel(&self, owner: String, id: String) -> bool {
        if let Ok(active) = self.active.lock()
            && let Some((user, token)) = active.get(&id)
        {
            if *user != owner {
                return false;
            }
            token.cancel();
            return true;
        }
        // The reservation may exist before the supervisor was scheduled.
        self.auth
            .with_database(move |db| Ok(store::cancel(db, &owner, &id)?))
            .await
            .unwrap_or(false)
    }

    async fn signal(&self, dispatch: &Dispatch, job: &str, signal: &str) -> bool {
        let mut d = dispatch.clone();
        d.timeout = Duration::from_secs(5);
        let request = self.worker(
            &d,
            Operation::Control,
            json!({"job":job,"signal":signal}),
            ProcessCancellation::default(),
        );
        matches!(tokio::time::timeout(d.timeout,request).await,Ok(Ok(reply)) if reply["signalled"]==true)
    }

    pub(super) async fn run(
        &self,
        ctx: &ToolExecutionContext,
        permit: ToolDispatchPermit,
        mut req: store::Request,
        pins: Vec<(String, ProviderDispatchCheck)>,
        wait: u64,
    ) -> Result<ToolResult, &'static str> {
        let slot = self
            .jobs
            .clone()
            .try_acquire_owned()
            .map_err(|_| CAPACITY)?;
        // A stale or disconnected candidate is safe to skip here. After the
        // transport receives the operation there is no implicit retry.
        for (version, check) in &pins {
            if !check().await {
                req.versions.remove(version);
            }
        }
        let tool = if req.task.is_some() {
            "machine.run"
        } else {
            "machine.exec"
        };
        let revision = req.revision.clone();
        let attempt = req.clone();
        let lease = match self
            .auth
            .with_database(move |db| store::reserve(db, &attempt, now()))
            .await
            .map_err(|_| FAILED)?
        {
            Ok(lease) => lease,
            Err(reason) => {
                // No reservation was made. Warm up new or stale candidates once,
                // bounded to one probe batch. Never replay dispatched work.
                let pending = req.clone();
                let candidates = self
                    .auth
                    .with_database(move |db| {
                        let time = now();
                        Ok(store::list(db, &pending.owner, Some(&pending.project))?
                            .into_iter()
                            .filter(|m| {
                                pending.versions.contains(&m.version)
                                    && pending.id.as_ref().is_none_or(|id| id == &m.id)
                                    && (m.doctor.checked_at == 0
                                        || (m.doctor.health.is_some()
                                            && time.saturating_sub(m.doctor.checked_at)
                                                >= machines::MAX_AGE_MS))
                            })
                            .take(4)
                            .collect::<Vec<_>>())
                    })
                    .await
                    .map_err(|_| FAILED)?;
                if candidates.is_empty() || ctx.cancellation.is_cancelled() {
                    return Err(reason);
                }
                stream::iter(candidates)
                    .for_each_concurrent(4, |m| async move {
                        let _ = self
                            .check(&ctx.user_id, m, Some(&ctx.session_id), true)
                            .await;
                    })
                    .await;
                for (version, check) in &pins {
                    if !check().await {
                        req.versions.remove(version);
                    }
                }
                if ctx.cancellation.is_cancelled() {
                    return Err(BLOCKED);
                }
                self.auth
                    .with_database(move |db| store::reserve(db, &req, now()))
                    .await
                    .map_err(|_| FAILED)??
            }
        };
        let id = lease.id.clone();
        let machine = lease.machine.id.clone();
        let task = lease.task.name.clone();
        let label = format!("{} · {}", lease.machine.config.name, task);
        let selected = pins
            .into_iter()
            .find(|(version, _)| version == &lease.machine.version);
        let Some((_, pin)) = selected else {
            return Err(BLOCKED);
        };
        let cancel = ProcessCancellation::default();
        let registered = ActiveJob(self.active.clone(), id.clone());
        self.active
            .lock()
            .map_err(|_| CAPACITY)?
            .insert(id.clone(), (ctx.user_id.clone(), cancel.clone()));
        let mut guard = CancelOnDrop(Some(cancel.clone()));
        let mut background = ctx.clone();
        background.cancellation = cancel.clone();
        let service = self.clone();
        let started_at = now() as f64;
        let mut job = self.runtime.spawn(async move {
            let _slot = slot;
            let _registered = registered;
            let authority = permit.authority.clone();
            let running = service.execute_job(&background, tool, lease, pin, revision);
            tokio::pin!(running);
            if let Some(authority) = authority {
                tokio::select! {biased;
                    result=&mut running=>result,
                    Some(_)=watch_project_authority(&authority,&background)=>{
                        background.cancellation.cancel();
                        running.await
                    }
                }
            } else {
                running.await
            }
        });
        tokio::select! {biased;
            _=ctx.cancellation.wait_cancelled()=>{
                cancel.cancel();
                return job.await.map_err(|_|UNAVAILABLE);
            }
            result=&mut job=>return result.map_err(|_|UNAVAILABLE),
            _=tokio::time::sleep(Duration::from_millis(wait))=>{}
        }
        let terminal_id = format!("machine-{id}");
        let (send, done) = tokio::sync::oneshot::channel::<Completion>();
        let stop = cancel.clone();
        let watched = {
            let _runtime = self.runtime.enter();
            self.monitor.track_chat_external(
                ctx.user_id.clone(),
                ExternalOptions {
                    session_id: ctx.session_id.clone(),
                    terminal_id: terminal_id.clone(),
                    command: label.clone(),
                    started_at,
                    should_notify: None,
                    on_cancel: Some(Arc::new(move || {
                        stop.cancel();
                        Ok(())
                    })),
                    execution_id: Some(ctx.action_id.clone()),
                    get_output: None,
                },
                Box::pin(async move { done.await.map_err(|e| e.to_string()) }),
            )
        };
        if !watched {
            return tokio::select! {
                result=&mut job=>result.map_err(|_|UNAVAILABLE),
                _=ctx.cancellation.wait_cancelled()=>{cancel.cancel();job.await.map_err(|_|UNAVAILABLE)}
            };
        }
        self.runtime.spawn(async move {
            let result = job.await.unwrap_or_else(|_| fail(UNAVAILABLE));
            let data = result.data.unwrap_or_default();
            let _ = send.send(Completion {
                // A disk guard or cancelled command can still exit zero.
                // Keep such an outcome from becoming a successful receipt.
                exit_code: data["exitCode"]
                    .as_f64()
                    .filter(|code| result.ok || *code != 0.0),
                timed_out: data["timedOut"] == true,
                output: format!(
                    "{}\n{}",
                    result.message,
                    data["output"].as_str().unwrap_or_default()
                )
                .into(),
            });
        });
        guard.0 = None;
        Ok(ToolResult {
            ok: true,
            message: format!("{label} is running. Jait will report completion."),
            data: Some(
                json!({"jobId":id,"machineId":machine,"task":task,"terminalId":terminal_id,
            "executionId":ctx.action_id,"isBackground":true,"watched":true,"exitCode":null}),
            ),
        })
    }

    async fn execute_job(
        &self,
        ctx: &ToolExecutionContext,
        tool: &'static str,
        lease: store::Reservation,
        pin: ProviderDispatchCheck,
        revision: Option<String>,
    ) -> ToolResult {
        let user = ctx.user_id.clone();
        let id = lease.id.clone();
        let mut result = fail(BLOCKED);
        let mut state = "blocked".to_string();
        let mut exit = None;
        let mut actual = None;
        let mut cleaned = true;
        let mut has_artifacts = false;
        let m = &lease.machine;
        let p = &m.config.policy;
        if let Ok(mut d) = self
            .dispatch(&user, m, tool, Some(&ctx.session_id), Some(&id))
            .await
            && pin().await
            && !ctx.cancellation.is_cancelled()
        {
            d.check = WsHub::check_provider_socket(d.check, pin);
            // The process runner's ceiling also includes transport setup,
            // stop and cleanup. Keep the final 15 seconds for that work.
            let task_seconds = u64::from(p.timeout_seconds).min(86_400 - 15);
            d.timeout = Duration::from_secs(task_seconds + 15);
            let budget = json!({"timeoutSeconds":task_seconds,"cpu":p.cpu,"memoryMib":p.memory_mib,
                "diskMib":p.disk_mib,"reserveDiskMib":p.reserve_disk_mib,"isolated":p.isolated,"strictLimits":p.strict_limits});
            let args = json!({"job":id,"command":lease.task.command,"revision":revision,
                "desktop":lease.task.desktop,"budget":budget});
            let mut args = args;
            if d.renew {
                args["leaseSeconds"] = json!(65);
            }
            let cancel = ProcessCancellation::default();
            let worker = tokio::time::timeout(
                d.timeout + Duration::from_secs(8),
                self.worker(&d, Operation::Job, args, cancel.clone()),
            );
            tokio::pin!(worker);
            let check = async {
                let mut renewed = tokio::time::Instant::now();
                loop {
                    tokio::time::sleep(Duration::from_secs(2)).await;
                    if !(d.check)().await {
                        return;
                    }
                    // Desktop bridges lack the native command cancellation frame.
                    // Expiry terminates work independently if their socket goes away.
                    if d.renew && renewed.elapsed() >= Duration::from_secs(20) {
                        if !self.signal(&d, &id, "renew").await {
                            return;
                        }
                        renewed = tokio::time::Instant::now();
                    }
                }
            };
            let stop = async {
                ctx.cancellation.wait_cancelled().await;
                // Keep driving the original worker for a confirmed stop and cleanup.
                // A failed signal falls back to transport cancellation and quarantine.
                if self.signal(&d, &id, "stop").await {
                    tokio::time::sleep(Duration::from_secs(5)).await;
                }
            };
            cleaned = false;
            let response = tokio::select! {biased;
                report=&mut worker=>report.unwrap_or(Err("Machine response timed out. The outcome is unconfirmed.")),
                _=stop=>{cancel.cancel();Err("Cancellation requested. The remote outcome is unconfirmed.")},
                _=check=>{cancel.cancel();Err("The job was stopped or its permissions changed. The outcome is unconfirmed.")},
            };
            state = "interrupted".to_owned();
            result = match response {
                Err(error) => fail(error),
                Ok(v) if v.get("error").is_some() && (d.check)().await => {
                    let reason = v["error"].as_str();
                    state = "blocked".into();
                    cleaned = matches!(reason, Some("revision" | "disk" | "commandLength"));
                    fail(match reason {
                        Some("revision") => {
                            "Checkout changed before dispatch. Refresh health and review the revision."
                        }
                        Some("disk") => "The machine reached its disk reserve.",
                        Some("commandLength") => {
                            "The task is too long for the Windows shell. Use a short command that runs a project script."
                        }
                        _ => "Could not prepare an isolated Git checkout.",
                    })
                }
                Ok(v) => {
                    if let Ok(out) = serde_json::from_value::<Outcome>(v)
                        && matches!(
                            out.state.as_str(),
                            "succeeded"
                                | "failed"
                                | "cancelled"
                                | "timedOut"
                                | "diskLimit"
                                | "interrupted"
                        )
                        && out.output.len() <= 96 * 1024
                        && out.revision.as_deref().is_none_or(machines::valid_revision)
                        && revision
                            .as_ref()
                            .is_none_or(|expected| out.revision.as_ref() == Some(expected))
                        && out.artifacts.as_ref().is_none_or(|s| {
                            s.replace('\\', "/") == format!(".jait/artifacts/machine-results/{id}")
                        })
                        && (out.state != "succeeded" || out.exit_code == Some(0))
                        && (d.check)().await
                    {
                        cleaned = out.cleaned;
                        has_artifacts = out.artifacts.is_some();
                        state = out.state;
                        exit = out.exit_code;
                        actual = out.revision;
                        let ok = state == "succeeded";
                        let mut message = format!(
                            "{} on {} {}",
                            lease.task.name,
                            m.config.name,
                            match state.as_str() {
                                "succeeded" => "completed.",
                                "timedOut" => "timed out.",
                                "diskLimit" => "reached its disk budget.",
                                "cancelled" => "was cancelled.",
                                "interrupted" =>
                                    "lost contact with the gateway. Check results before retrying.",
                                _ => "failed.",
                            }
                        );
                        if !out.cleaned {
                            message.push_str(" Temporary files await cleanup.");
                        }
                        if let Some(path) = &out.artifacts {
                            message
                                .push_str(&format!(" Results remain on this machine in {path}."));
                        }
                        ToolResult {
                            ok,
                            message,
                            data: Some(json!({"jobId":id,"machineId":m.id,"state":state,
                            "output":out.output,"exitCode":exit,"timedOut":state=="timedOut","revision":actual,
                            "cleaned":out.cleaned,"artifacts":out.artifacts,"truncated":out.truncated})),
                        }
                    } else {
                        fail(
                            "The worker outcome could not be verified. Do not retry without checking the machine.",
                        )
                    }
                }
            };
        }
        let job = lease.id;
        let final_state = state.clone();
        let recorded = self
            .auth
            .with_database(move |db| {
                Ok(store::finish(
                    db,
                    &user,
                    &job,
                    now(),
                    store::FinishedJob {
                        state: &state,
                        exit,
                        revision: actual.as_deref(),
                        cleaned,
                        has_artifacts,
                    },
                )?)
            })
            .await;
        if recorded.is_err() {
            result
                .message
                .push_str(" The result could not be saved to machine history.");
        }
        if result.data.is_none() {
            result.data = Some(json!({"jobId":id,"machineId":m.id,"state":final_state}));
        }
        result
    }
}
