//! One-shot device tools for authenticated, explicitly paired Linux nodes.
//! Interactive agent commands use a PTY instead. An execution is scoped to
//! the connection, including while its caller waits for a background result.
use super::{PrimaryLink, files};
use crate::{
    execution::{
        command_timeout::{MAX_COMMAND_TIMEOUT_MS, resolve_command_timeout_ms},
        process_runner::{ProcessCancellation, ProcessPool, ProcessRequest, ProcessResult},
    },
    services::primary_link::{ResponseKind, result_response},
    surfaces::local_terminal::DEVICE_ENVIRONMENT,
};
use serde_json::{Map, Value, json};
use std::{collections::HashMap, io, num::NonZeroU16, path::Path, time::Duration};
use tokio::{sync::oneshot, task::JoinSet};

const MAX_ACTIVE: u16 = 8;
const OUTPUT_LIMIT: usize = 1024 * 1024;
const MAX_COMMAND: usize = 128 * 1024 - 1;

struct Active {
    cancellation: ProcessCancellation,
    background: Option<String>,
    limit: u64,
}

pub(super) struct Commands {
    running: JoinSet<(String, io::Result<ProcessResult>)>,
    active: HashMap<String, Active>,
    pool: ProcessPool,
}

impl Drop for Commands {
    fn drop(&mut self) {
        self.pool.close();
        for job in self.active.values() {
            job.cancellation.cancel();
        }
        // Dropping the JoinSet also terminates the supervised process groups.
    }
}

fn reply(request: &str, result: Value) -> Value {
    result_response(ResponseKind::ToolOp, Some(json!(request)), result)
}

fn failed(request: &str, message: &str) -> Value {
    reply(request, json!({"ok":false,"message":message}))
}

impl Commands {
    pub(super) fn new() -> Self {
        Self {
            running: JoinSet::new(),
            active: HashMap::new(),
            pool: ProcessPool::new(NonZeroU16::new(MAX_ACTIVE).unwrap()),
        }
    }

    pub(super) fn cancel(&self, request: &str) {
        if let Some(active) = self.active.get(request) {
            active.cancellation.cancel();
        }
    }

    pub(super) async fn start(
        &mut self,
        link: &PrimaryLink,
        request: &str,
        args: Map<String, Value>,
        root: Option<String>,
        background: Option<String>,
    ) -> Option<Value> {
        if self.active.len() >= usize::from(MAX_ACTIVE) || self.active.contains_key(request) {
            return Some(failed(request, "Device command capacity is unavailable"));
        }
        let Some(command) = args
            .get("command")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty() && s.len() <= MAX_COMMAND && !s.contains('\0'))
        else {
            return Some(failed(request, "Missing or invalid device command"));
        };
        let Some(root) = root.filter(|s| !s.is_empty() && s.len() <= 4096) else {
            return Some(failed(request, "Missing device command project"));
        };
        if args
            .get("projectRoot")
            .is_some_and(|s| s.as_str() != Some(root.as_str()))
            || [
                "terminalId",
                "env",
                "environment",
                "shell",
                "user",
                "username",
            ]
            .iter()
            .any(|key| args.get(*key).is_some_and(|v| !v.is_null()))
            || ["elevated", "sandbox"]
                .iter()
                .any(|key| args.get(*key).is_some_and(|v| v != false))
            || args.get("isBackground").is_some_and(|v| !v.is_boolean())
            || args.get("cwd").is_some_and(|v| !v.is_string())
            || background.as_ref().is_some_and(|key| {
                key.is_empty()
                    || key.len() > 256
                    || args.get("isBackground") != Some(&Value::Bool(true))
            })
        {
            return Some(failed(request, "Unsupported device command options"));
        }
        let background_requested = args.get("isBackground") == Some(&Value::Bool(true));
        let cwd = args
            .get("cwd")
            .and_then(Value::as_str)
            .unwrap_or(".")
            .to_owned();
        let Some(state) = link
            .pairing_path
            .parent()
            .and_then(Path::parent)
            .map(Path::to_owned)
        else {
            return Some(failed(request, "Device state unavailable"));
        };
        let Ok(Ok(directory)) = link
            .filesystem_lane
            .run(move || files::working_directory(root, state, &cwd))
            .await
        else {
            return Some(failed(
                request,
                "Device working directory is outside the project or unavailable",
            ));
        };
        let mut environment: HashMap<_, _> = DEVICE_ENVIRONMENT
            .iter()
            .filter_map(|&k| std::env::var(k).ok().map(|value| (k.to_owned(), value)))
            .collect();
        for (key, value) in [
            ("SHELL", "/bin/sh"),
            ("PAGER", "cat"),
            ("GIT_PAGER", "cat"),
            ("GIT_TERMINAL_PROMPT", "0"),
            ("GIT_EDITOR", "true"),
            ("GIT_SEQUENCE_EDITOR", "true"),
            ("SYSTEMD_PAGER", "cat"),
        ] {
            environment.insert(key.into(), value.into());
        }
        let limit = resolve_command_timeout_ms(args.get("timeout"))
            .clamp(1.0, MAX_COMMAND_TIMEOUT_MS) as u64;
        let process = ProcessRequest {
            argv: vec!["/bin/sh".into(), "-c".into(), command.to_owned()],
            cwd: directory.child_working_directory(),
            environment,
            input: None,
            timeout: Duration::from_millis(limit),
            output_limit: OUTPUT_LIMIT,
        };
        let cancellation = ProcessCancellation::default();
        self.active.insert(
            request.to_owned(),
            Active {
                cancellation: cancellation.clone(),
                background: None,
                limit,
            },
        );
        let id = request.to_owned();
        let pool = self.pool.clone();
        let (started, ack) = oneshot::channel();
        self.running.spawn(async move {
            let result = pool.run_notifying(process, cancellation, started).await;
            drop(directory);
            (id, result)
        });
        if !background_requested {
            return None;
        }
        // This only waits for spawn admission, never for the child to finish.
        // On startup failure the join result carries the ordinary error response.
        match tokio::time::timeout(super::IO_TIMEOUT, ack).await {
            Ok(Ok(())) => {}
            Ok(Err(_)) => return None,
            Err(_) => {
                self.cancel(request);
                return None;
            }
        }
        let watched = background.is_some();
        let message = if watched {
            "Background command started on node. You'll be notified when it finishes."
        } else {
            "Background command started on node without a completion notification."
        };
        self.active.get_mut(request)?.background = Some(background.unwrap_or_default());
        Some(reply(
            request,
            json!({"ok":true,"message":message,
            "data":{"output":"(background — running on node)","exitCode":null,"timedOut":false,"watched":watched}}),
        ))
    }

    pub(super) async fn next(&mut self) -> Option<Value> {
        loop {
            if self.running.is_empty() {
                return std::future::pending().await;
            }
            let (request, report) = self.running.join_next().await?.ok()?;
            let active = self.active.remove(&request)?;
            if let Some(background) = active.background {
                if background.is_empty() {
                    continue;
                }
                let (code, output) = match report {
                    Ok(r) if r.timed_out => (
                        None,
                        format!("Command timed out after {}ms\n{}", active.limit, r.output),
                    ),
                    Ok(r) => (r.exit_code.map(i64::from), r.output),
                    Err(_) => (None, "Device command failed".into()),
                };
                return Some(crate::services::primary_link::background_complete_message(
                    &background,
                    code,
                    &output,
                ));
            }
            let Ok(r) = report else {
                return Some(failed(&request, "Device command failed to start or finish"));
            };
            let ok = !r.cancelled && !r.timed_out && r.exit_code == Some(0);
            let message = if r.timed_out {
                format!("Command timed out after {}ms", active.limit)
            } else if r.cancelled {
                "Command was cancelled".to_owned()
            } else if ok {
                "Command completed (exit code 0)".to_owned()
            } else {
                format!(
                    "Command failed (exit code {})",
                    r.exit_code
                        .map_or_else(|| "unknown".to_owned(), |code| code.to_string())
                )
            };
            return Some(reply(
                &request,
                json!({"ok":ok,"message":message,
                "data":{"output":r.output,"exitCode":r.exit_code,"timedOut":r.timed_out,"truncated":r.truncated}}),
            ));
        }
    }
}

/// Mirrors the limited host snapshot returned by a paired node. The socket
/// has no general-purpose OS inspection or package installation handler.
pub(super) fn os_query(request: &str) -> Value {
    let mut info = std::mem::MaybeUninit::<libc::sysinfo>::uninit();
    // SAFETY: sysinfo initializes the entire supplied struct on success.
    if unsafe { libc::sysinfo(info.as_mut_ptr()) } != 0 {
        return failed(request, "System information is unavailable");
    }
    // SAFETY: the successful call above initialized all fields.
    let info = unsafe { info.assume_init() };
    let bytes = |units: libc::c_ulong| {
        u64::try_from(u128::from(units) * u128::from(info.mem_unit)).unwrap_or(u64::MAX)
    };
    let arch = match std::env::consts::ARCH {
        "x86_64" => "x64",
        "x86" => "ia32",
        "aarch64" => "arm64",
        "powerpc64" => "ppc64",
        "powerpc" => "ppc",
        other => other,
    };
    // SAFETY: sysconf has no pointer arguments and the constant is valid on Linux.
    let cpus = unsafe { libc::sysconf(libc::_SC_NPROCESSORS_ONLN) }.max(1);
    reply(
        request,
        json!({"ok":true,"message":"OS query","data":{
            "platform":crate::tools::os_tools::platform(),"arch":arch,
            "hostname":hostname::get().unwrap_or_default().to_string_lossy(),
            "cpus":cpus,"totalMemory":bytes(info.totalram),"freeMemory":bytes(info.freeram),
            "uptime":info.uptime,"homedir":std::env::home_dir(),"tmpdir":std::env::temp_dir(),
        }}),
    )
}
