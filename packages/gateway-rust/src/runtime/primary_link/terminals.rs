//! PTYs for one explicit, authenticated node connection. Their handles and
//! output channel are never reused on reconnect, including after a revocation.
use super::{BlockingLane, NonZeroU16};
use crate::{
    routes::terminals::{TerminalControl, TerminalHandle, TerminalSpawn},
    services::primary_link::{
        StartDecision, TerminalOp, TerminalSnapshot, decide_start, not_running_result,
        parse_terminal_op, terminal_error_response, terminal_exit_message, terminal_output_message,
        terminal_result_response,
    },
    surfaces::{
        local_terminal::{LocalTerminalControl, PairedOutput},
        registry::{SurfaceRef, SurfaceRegistry},
    },
};
use serde_json::{Map, Value, json};
use std::{path::Path, sync::Arc, time::Duration};
use tokio::{sync::mpsc, time::timeout};

const MAX_SHELLS: usize = 32;
const MAX_INPUT: usize = 1024 * 1024;
const OUTPUT_QUEUE: usize = 64;
const INPUT_DEADLINE: Duration = Duration::from_secs(4);

pub(super) struct Terminals {
    owner: String,
    control: Arc<LocalTerminalControl>,
    registry: SurfaceRegistry,
    work: BlockingLane,
    pub output: mpsc::Receiver<PairedOutput>,
}

impl Drop for Terminals {
    fn drop(&mut self) {
        self.output.close();
        self.control.close_device();
    }
}

impl Terminals {
    pub fn new(node: &str) -> Self {
        let (tx, output) = mpsc::channel(OUTPUT_QUEUE);
        Self {
            owner: node.to_owned(),
            control: LocalTerminalControl::paired_device(tx),
            registry: SurfaceRegistry::default(),
            work: BlockingLane::new(NonZeroU16::MIN),
            output,
        }
    }

    fn shell(&self, id: &str) -> Option<(SurfaceRef, Arc<dyn TerminalHandle>)> {
        let (surface, owner) = self.registry.surface_with_owner(id)?;
        if owner.as_deref() != Some(&self.owner) {
            return None;
        }
        let handle = self.control.handle_for_surface(&surface)?;
        Some((surface, handle))
    }

    pub async fn event(&self, event: PairedOutput) -> Option<Value> {
        let source = event.source.upgrade()?;
        let id = source.id();
        let (current, handle) = self.shell(id)?;
        if !Arc::ptr_eq(&source, &current) {
            return None;
        }
        if let Some(data) = event.data {
            return Some(terminal_output_message(id, &data));
        }
        // The last read can precede waitpid's exit status by a scheduler tick.
        let mut code = handle.output_since(usize::MAX).exit_code;
        for _ in 0..10 {
            if code.is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
            code = handle.output_since(usize::MAX).exit_code;
        }
        self.registry
            .stop_surface_instance(id, current, None)
            .await
            .ok()?;
        Some(terminal_exit_message(id, code.map(i64::from), None))
    }

    pub async fn reply(
        &self,
        request: Option<Value>,
        op: &str,
        params: Map<String, Value>,
    ) -> Option<Value> {
        let request =
            request.filter(|v| v.as_str().is_some_and(|s| !s.is_empty() && s.len() <= 256));
        let result = if valid(op, &params) {
            match parse_terminal_op(op, &params) {
                Ok(command) => self.execute(command).await,
                Err(_) => Err("Invalid terminal operation"),
            }
        } else {
            Err("Invalid terminal parameters")
        };
        match result {
            Ok(data) => terminal_result_response(request, data),
            Err(error) => terminal_error_response(request, error),
        }
    }

    async fn execute(&self, operation: TerminalOp) -> Result<Value, &'static str> {
        match operation {
            TerminalOp::Start {
                terminal_id,
                reuse_only,
                project_root,
                session_id,
                shell,
                cols,
                rows,
            } => {
                let existing = match self.shell(&terminal_id) {
                    Some((surface, handle)) => {
                        let snapshot = surface.snapshot().map_err(|_| "Terminal is unavailable")?;
                        if handle.output_since(usize::MAX).closed
                            || snapshot.session_id != session_id
                            || (!project_root.is_empty()
                                && snapshot.metadata["cwd"] != project_root)
                        {
                            return Err("Terminal is unavailable for this session");
                        }
                        Some(TerminalSnapshot {
                            pid: None,
                            shell: snapshot.metadata["shell"].as_str().map(str::to_owned),
                        })
                    }
                    None => None,
                };
                if let StartDecision::Reused(data) =
                    decide_start(existing.as_ref(), reuse_only, &terminal_id)
                        .map_err(|_| "Terminal is not running on this node")?
                {
                    return Ok(data);
                }
                if self.registry.list().len() >= MAX_SHELLS {
                    return Err("Too many terminals on this device");
                }
                let owner = self.owner.clone();
                let control = self.control.clone();
                let registry = self.registry.clone();
                self.work
                    .run(move || {
                        let root = Path::new(&project_root);
                        if !root.is_absolute()
                            || !root.is_dir()
                            || root.canonicalize().ok().as_deref() != Some(root)
                        {
                            return Err("Invalid terminal project root");
                        }
                        let selected = control
                            .shell_list()
                            .into_iter()
                            .find(|candidate| {
                                shell.as_deref().is_none_or(|s| {
                                    s.is_empty() || candidate.shell == s || candidate.label == s
                                })
                            })
                            .ok_or("Unsupported terminal shell")?;
                        let token = registry
                            .reserve_owner(&terminal_id, &owner)
                            .ok_or("Terminal ID in use")?;
                        let result = control.spawn(
                            &registry,
                            &TerminalSpawn {
                                id: &terminal_id,
                                reservation: &token,
                                session_id: &session_id,
                                project_root: &project_root,
                                node_id: "local",
                                shell: Some(&selected.shell),
                                cols: cols as u16,
                                rows: rows as u16,
                            },
                        );
                        if !registry.finish_reservation(&terminal_id, &token, result.is_err())
                            || result.is_err()
                        {
                            return Err("Could not start device terminal");
                        }
                        // This PTY accepts input immediately and uses no shell integration hook.
                        Ok(json!({"ok":true,"pid":null,"shell":selected.shell,"reused":false,"inputReady":true}))
                    })
                    .await
                    .map_err(|_| "Terminal startup unavailable")?
            }
            TerminalOp::Input { terminal_id, data } => {
                let Some((surface, handle)) = self.shell(&terminal_id) else {
                    return Ok(not_running_result());
                };
                if !matches!(
                    timeout(INPUT_DEADLINE, self.work.run(move || handle.write(&data))).await,
                    Ok(Ok(Ok(())))
                ) {
                    let _ = self
                        .registry
                        .stop_surface_instance(&terminal_id, surface, None)
                        .await;
                    return Err("Device terminal input failed");
                }
                Ok(json!({"ok":true}))
            }
            TerminalOp::Resize {
                terminal_id,
                cols,
                rows,
            } => {
                let Some((_, handle)) = self.shell(&terminal_id) else {
                    return Ok(not_running_result());
                };
                handle.resize(cols as u16, rows as u16);
                Ok(json!({"ok":true}))
            }
            TerminalOp::Stop { terminal_id } => {
                if let Some((surface, _)) = self.shell(&terminal_id) {
                    self.registry
                        .stop_surface_instance(&terminal_id, surface, None)
                        .await
                        .map_err(|_| "Device terminal stop failed")?;
                }
                Ok(json!({"ok":true}))
            }
        }
    }
}

fn valid(op: &str, params: &Map<String, Value>) -> bool {
    if !params
        .get("terminalId")
        .and_then(Value::as_str)
        .is_some_and(|id| {
            !id.is_empty()
                && id.len() <= 200
                && id
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.'))
        })
    {
        return false;
    }
    let size = || {
        ["cols", "rows"].iter().all(|key| match params.get(*key) {
            None => op == "start",
            Some(v) => v
                .as_u64()
                .is_some_and(|n| (1..=u64::from(u16::MAX)).contains(&n)),
        })
    };
    match op {
        "start" => {
            size()
                && params.get("reuseOnly").is_none_or(Value::is_boolean)
                && ["projectRoot", "sessionId", "shell"].iter().all(|key| {
                    params.get(*key).is_none_or(|v| {
                        v.as_str()
                            .is_some_and(|s| s.len() <= 4096 && !s.contains('\0'))
                    })
                })
        }
        "input" => params
            .get("data")
            .and_then(Value::as_str)
            .is_some_and(|s| s.len() <= MAX_INPUT),
        "resize" => size(),
        "stop" => true,
        _ => false,
    }
}
