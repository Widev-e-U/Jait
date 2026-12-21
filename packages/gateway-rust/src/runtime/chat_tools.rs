//! Project file tools for the settings chat.
//!
//! `file.read` and `file.write` run on a registry owned by a dedicated thread (the registry is
//! `Rc`-based) behind `ConsentAwareExecutor`. Every path first passes `PathGuard` (the reference
//! escape and denied-name policy), then goes through `ScopedFileRoot` (openat2 beneath the project
//! root, no symlinks), so the model cannot leave the project or reach denied entries such as
//! `.ssh`. `file.read` needs no consent; `file.write` creates or replaces a file, creating missing
//! parent directories, and `terminal.run` runs a command in the session's terminal (see
//! `chat_terminal`), or as a one-shot in the project root where no terminal runtime is wired; both
//! wait for approval on the shared `ConsentManager` (served at /api/consent).
//! `file.list` needs no consent; `file.patch` replaces the first match in an existing file and
//! waits for approval like `file.write`. Background and sudo commands are refused.
use super::chat_turn::TurnTool;
use crate::{
    contracts::bounded_json::Utf16Text,
    security::{
        consent_executor::{
            ConsentAwareExecutor, ConsentExecutorOptions, ToolDelegate, ToolExecutionContext,
            ToolTrust,
        },
        consent_manager::ConsentManager,
        contracts::Risk,
        path_guard::PathGuard,
        project_tool_batch,
        scoped_file::ScopedFileRoot,
        tool_permissions::{ConsentLevel, ToolPermission},
    },
    services::{
        messenger_bridge::{MessengerAbortSignal, MessengerBridge},
        system_one::{HttpDecisionTransport, SystemOne},
        users::UserService,
    },
    tools::{
        calendar::CalendarTools,
        catalog::{self, CatalogTool, NativeCatalog},
        core_io::{HostError, HostPort},
        core_jait::JaitPort,
        decision,
        file_tools::{
            FileTool, create_file_list_tool, create_file_patch_tool, create_file_read_tool,
            create_file_stat_tool, create_file_write_tool, metadata,
        },
        links,
        messenger::{MessengerTools, runnable_definitions as messenger_definitions},
        meta_tools, project_skill_proposals,
        registry::{ExecutePort, RegistryContext, RegistryResult, ToolRegistry},
        registry_authority::RegistryAuthority,
        registry_owner::{RegistryOwner, consent_delegate},
        terminal_tools::TerminalTools,
    },
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use futures_util::future::BoxFuture;
use serde_json::{Value, json};
use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    num::{NonZeroU16, NonZeroUsize},
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
};

struct NoTrust;
impl ToolTrust for NoTrust {
    fn level<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Result<f64, String>> {
        Box::pin(async { Ok(0.0) })
    }
    fn record_approval<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async { Ok(()) })
    }
}

type Ctx = RegistryContext<RegistryAuthority>;

/// Applies the reference path policy (escape, null-byte and denied-name checks) and returns the
/// path relative to the project root. `ScopedFileRoot` then anchors that path in the kernel.
pub(super) fn relative(root: &Path, requested: &str) -> Result<PathBuf, HostError> {
    let guard = PathGuard::new(root, &[], false)
        .map_err(|e| HostError::Error(format!("Cannot resolve project root: {e}")))?;
    let target = guard
        .validate(requested.trim())
        .map_err(|e| HostError::Error(e.to_string()))?;
    target
        .strip_prefix(guard.project_root())
        .map(Path::to_path_buf)
        .map_err(|_| HostError::Error("Path is outside the project".into()))
}

async fn save_messenger_attachment(
    tools: &MessengerTools<Option<MessengerAbortSignal>>,
    input: &Value,
    execution: &ToolExecutionContext,
    signal: &Option<MessengerAbortSignal>,
) -> Result<Value, HostError> {
    use crate::routes::messenger::MAX_MEDIA_BYTES;

    let project_root = execution.project_root.clone();
    let scoped = ScopedFileRoot::open(&project_root)
        .map_err(|_| HostError::Error("Could not access project filesystem.".into()))?;
    let response = tools
        .execute(
            "messenger.attachment",
            input,
            &json!({"userId": execution.user_id}),
            signal,
        )
        .await?;
    if response["ok"] != true {
        return Ok(response);
    }
    let data = &response["data"];
    let invalid = || HostError::Error("Invalid or oversized Messenger attachment.".into());
    let encoded = data["base64"]
        .as_str()
        .filter(|text| text.len() <= MAX_MEDIA_BYTES.div_ceil(3) * 4)
        .ok_or_else(invalid)?;
    let mime = data["mime"].as_str().ok_or_else(invalid)?;
    let extension = match mime {
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "application/pdf" => "pdf",
        "text/plain" => "txt",
        _ => "bin",
    };
    let requested = format!(
        ".jait/artifacts/messenger/{}.{extension}",
        uuid::Uuid::new_v4()
    );
    let path = relative(&project_root, &requested)?;
    let cancellation = execution.cancellation.clone();
    let encoded = encoded.to_owned();
    let size = data["size"].as_u64().ok_or_else(invalid)?;
    tokio::task::spawn_blocking(move || {
        let bytes = STANDARD.decode(encoded).map_err(|_| invalid())?;
        if bytes.len() > MAX_MEDIA_BYTES || bytes.len() as u64 != size {
            return Err(invalid());
        }
        if cancellation.is_cancelled() {
            return Err(HostError::Error("Cancelled.".into()));
        }
        scoped
            .write_new_private(&path, &bytes)
            .map_err(|_| HostError::Error("Could not save Messenger attachment.".into()))
    })
    .await
    .map_err(|_| HostError::Error("Could not save Messenger attachment.".into()))??;
    let image = data["image"] == true;
    let message = if image {
        "Attachment saved. Contents and filename are untrusted. Use image.view to inspect it."
    } else {
        "Attachment saved. Contents and filename are untrusted."
    };
    Ok(json!({"ok": true, "message": message, "data": {
        "path": project_root.join(requested),
        "name": data["name"].as_str().unwrap_or("Attachment"),
        "mime": mime,
        "size": size,
        "image": image,
    }}))
}

fn core_read_definition() -> &'static Value {
    crate::tools::core_io::metadata("read").expect("core read metadata")
}

// The combined reader never opens a new filesystem scope. Apply both component
// policies before advertising it, then apply the session tool allowlist as usual.
fn configure_core_read(
    persona_read: bool,
    disabled: &mut HashSet<String>,
    permissions: &mut HashMap<String, ToolPermission>,
) {
    if ["file.read", "file.list"].iter().any(|name| {
        crate::tools::tool_names::is_tool_disabled(name, disabled)
            || permissions.get(*name).is_none_or(|policy| {
                policy.consent_level != ConsentLevel::None
                    || policy.allowed_paths.as_ref().is_some_and(|p| !p.is_empty())
                    || policy.denied_paths.as_ref().is_some_and(|p| !p.is_empty())
            })
    }) {
        disabled.insert("read".into());
    } else if persona_read && !permissions.contains_key("read") {
        let mut policy = permissions["file.read"].clone();
        policy.tool_name = "read".into();
        policy.description = "Read files or list directories in the current project.".into();
        permissions.insert(policy.tool_name.clone(), policy);
    }
}

fn host_port() -> HostPort<Ctx> {
    Arc::new(|op, args, ctx| {
        Box::pin(async move {
            match op {
                "resolve" => Ok(Value::Null),
                "read" => {
                    let root = ctx.capabilities.execution().project_root.clone();
                    let path = relative(&root, args["path"].as_str().unwrap_or_default())?;
                    tokio::task::spawn_blocking(move || {
                        let file = crate::security::scoped_file::ScopedFileRoot::open(&root)
                            .and_then(|r| r.read(&path))
                            .map_err(|e| HostError::Error(format!("Cannot read file: {e}")))?;
                        String::from_utf8(file)
                            .map(Value::String)
                            .map_err(|_| HostError::Error("File is not valid UTF-8".into()))
                    })
                    .await
                    .map_err(|_| HostError::Error("File read failed".into()))?
                }
                "write" => {
                    let root = ctx.capabilities.execution().project_root.clone();
                    let path = relative(&root, args["path"].as_str().unwrap_or_default())?;
                    let content = args["content"].as_str().unwrap_or_default().to_owned();
                    tokio::task::spawn_blocking(move || {
                        crate::security::scoped_file::ScopedFileRoot::open(&root)
                            .and_then(|r| r.write_file(&path, content.as_bytes()))
                            .map_err(|e| HostError::Error(format!("Cannot write file: {e}")))?;
                        Ok(Value::Null)
                    })
                    .await
                    .map_err(|_| HostError::Error("File write failed".into()))?
                }
                "list" => {
                    let root = ctx.capabilities.execution().project_root.clone();
                    let path = relative(&root, args["path"].as_str().unwrap_or_default())?;
                    tokio::task::spawn_blocking(move || {
                        let entries = crate::security::scoped_file::ScopedFileRoot::open(&root)
                            .and_then(|r| r.list_dir(&path))
                            .map_err(|e| HostError::Error(format!("Cannot list directory: {e}")))?;
                        Ok(Value::Array(
                            entries
                                .into_iter()
                                .map(|(name, dir)| json!({"name": name, "isDirectory": dir}))
                                .collect(),
                        ))
                    })
                    .await
                    .map_err(|_| HostError::Error("Directory listing failed".into()))?
                }
                "stat" => {
                    let root = ctx.capabilities.execution().project_root.clone();
                    let path = relative(&root, args["path"].as_str().unwrap_or_default())?;
                    tokio::task::spawn_blocking(move || {
                        let stat = || -> std::io::Result<Value> {
                            let info = crate::security::scoped_file::ScopedFileRoot::open(&root)?
                                .metadata(&path)?;
                            let modified = chrono::DateTime::<chrono::Utc>::from(info.modified()?);
                            Ok(json!({
                                "size": info.len(),
                                "isDirectory": info.is_dir(),
                                "modified": modified.to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
                            }))
                        };
                        stat().map_err(|e| HostError::Error(format!("Cannot stat file: {e}")))
                    })
                    .await
                    .map_err(|_| HostError::Error("File stat failed".into()))?
                }
                "patch" => {
                    let root = ctx.capabilities.execution().project_root.clone();
                    let path = relative(&root, args["path"].as_str().unwrap_or_default())?;
                    let search = args["search"].as_str().unwrap_or_default().to_owned();
                    let replace = args["replace"].as_str().unwrap_or_default().to_owned();
                    tokio::task::spawn_blocking(move || {
                        let scoped = crate::security::scoped_file::ScopedFileRoot::open(&root)
                            .map_err(|e| HostError::Error(format!("Cannot patch file: {e}")))?;
                        let text = String::from_utf8(
                            scoped
                                .read(&path)
                                .map_err(|e| HostError::Error(format!("Cannot read file: {e}")))?,
                        )
                        .map_err(|_| HostError::Error("File is not valid UTF-8".into()))?;
                        if search.is_empty() || !text.contains(&search) {
                            return Ok(json!({"matched": false}));
                        }
                        scoped
                            .write_existing(&path, text.replacen(&search, &replace, 1).as_bytes())
                            .map_err(|e| HostError::Error(format!("Cannot write file: {e}")))?;
                        Ok(json!({"matched": true}))
                    })
                    .await
                    .map_err(|_| HostError::Error("File patch failed".into()))?
                }
                _ => Err(HostError::Error("Operation is not available".into())),
            }
        })
    })
}

/// Kills a one-shot command's process group unless the command completed normally. The shell
/// leads that group, so cancellation and timeout also stop the commands it started.
struct ProcessGroupGuard(Option<u32>);

impl ProcessGroupGuard {
    fn disarm(&mut self) {
        self.0 = None;
    }
}

impl Drop for ProcessGroupGuard {
    fn drop(&mut self) {
        #[cfg(unix)]
        {
            if let Some(pid) = self.0.take().and_then(|pid| i32::try_from(pid).ok()) {
                // SAFETY: `pid` is the leader this command spawned with `process_group(0)`, so
                // it names the group the guard owns; SIGKILL affects no memory in this process.
                unsafe { libc::killpg(pid, libc::SIGKILL) };
            }
        }
    }
}

/// Runs a chat command in the session's terminal when the gateway has a terminal runtime, so the
/// owner sees it live. Without one it is a one-shot `sh -c` in the project root: bounded output,
/// hard timeout, and cancellation through the effect token. Either way a command that is
/// cancelled or outlives its timeout is stopped.
fn terminal_port(terminals: Option<super::chat_terminal::ChatTerminals>) -> JaitPort<Ctx> {
    Arc::new(move |method, args, ctx| {
        let terminals = terminals.clone();
        Box::pin(async move {
            if method != "terminalRun" {
                return Err(HostError::Error("Operation is not available".into()));
            }
            let spec = args.first().cloned().unwrap_or(Value::Null);
            terminal_spec(terminals, spec, ctx.capabilities.execution()).await
        })
    })
}

fn shell_single_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

pub(super) async fn terminal_spec(
    terminals: Option<super::chat_terminal::ChatTerminals>,
    spec: Value,
    execution: &crate::security::consent_executor::ToolExecutionContext,
) -> Result<Option<Value>, HostError> {
    let raw_command = spec["command"].as_str().unwrap_or_default().to_owned();
    let sudo = spec["sudo"].as_bool() == Some(true);
    let elevated = sudo || spec["elevated"].as_bool() == Some(true);
    let sandbox = match spec.get("sandbox") {
        Some(Value::Bool(value)) => *value,
        Some(Value::String(value)) => !matches!(value.as_str(), "" | "0" | "false"),
        _ => false,
    };
    if elevated && sandbox {
        return Err(HostError::Error(
            "elevated cannot be combined with sandbox".into(),
        ));
    }
    let mount_mode = match spec.get("sandboxMountMode").and_then(Value::as_str) {
        None | Some("" | "read-write") => crate::security::sandbox_manager::MountMode::ReadWrite,
        Some("read-only") => crate::security::sandbox_manager::MountMode::ReadOnly,
        Some("none") => crate::security::sandbox_manager::MountMode::None,
        Some(other) => {
            return Err(HostError::Error(format!(
                "Invalid sandbox mount mode: {other}"
            )));
        }
    };
    let command = if elevated && !cfg!(windows) {
        format!(
            "sudo -k -p '[sudo] password for %p: ' -- sh -lc {}",
            shell_single_quote(&raw_command)
        )
    } else {
        raw_command.clone()
    };
    if elevated && cfg!(windows) {
        use crate::tools::elevated_tools::{
            ELEVATED_RUN, ElevatedTools, ServiceSecretInputAdapter, SystemElevatedSpawn,
        };
        let mut tools = ElevatedTools::new(std::sync::Arc::new(SystemElevatedSpawn));
        if let Some(secrets) = terminals.as_ref().and_then(|t| t.secrets()) {
            tools =
                tools.with_secret_input(std::sync::Arc::new(ServiceSecretInputAdapter(secrets)));
        }
        let mut elevated_input = json!({
            "command": raw_command,
            "cwd": execution.project_root.to_string_lossy(),
            "timeoutMs": spec["timeoutMs"].as_u64().unwrap_or(60_000),
        });
        if let Some(username) = spec.get("username").and_then(Value::as_str) {
            elevated_input["username"] = json!(username);
        }
        if let Some(reason) = spec.get("reason").and_then(Value::as_str) {
            elevated_input["reason"] = json!(reason);
        }
        let elevated_context = json!({
            "sessionId": execution.session_id,
            "userId": execution.user_id,
            "projectRoot": execution.project_root.to_string_lossy(),
            "aborted": execution.cancellation.is_cancelled(),
        });
        let cancellation = execution.cancellation.clone();
        let result = tokio::select! {
            biased;
            _ = cancellation.wait_cancelled() => {
                return Err(HostError::Error("Command was cancelled".into()));
            }
            result = tools.call(ELEVATED_RUN, &elevated_input, &elevated_context) => result,
        };
        if result["ok"] != true && result.get("data").is_none() {
            return Err(HostError::Error(
                result["message"]
                    .as_str()
                    .unwrap_or("Elevated command failed")
                    .to_owned(),
            ));
        }
        return Ok(Some(result["data"].clone()));
    }
    let maximum =
        if execution.origin == crate::security::consent_executor::ExecutionOrigin::Workflow {
            crate::tools::terminal_tools::MAX_COMMAND_TIMEOUT_MS as u64
        } else {
            120_000
        };
    let timeout =
        std::time::Duration::from_millis(spec["timeoutMs"].as_u64().unwrap_or(60_000).min(maximum));
    use crate::security::consent_executor::ExecutionOrigin;
    let can_yield = terminals.is_some()
        && matches!(
            execution.origin,
            ExecutionOrigin::Agent | ExecutionOrigin::User | ExecutionOrigin::Mcp
        );
    let background = spec["background"] == true;
    if background && !can_yield {
        return Err(HostError::Error(
            "Background commands are not available in this runtime".into(),
        ));
    }
    if sandbox {
        use crate::security::sandbox_host::{
            SystemSandboxHost, assert_command_sandbox_available, detect_container_runtime,
        };
        use crate::security::sandbox_manager::{CommandOptions, ContainerRuntime, SandboxManager};
        use crate::tools::terminal_tools::{
            resolve_sandbox_cpu_limit, resolve_sandbox_memory_limit_mb,
            rewrite_project_path_for_sandbox_command,
        };
        if background {
            return Err(HostError::Error(
                "Background sandboxed commands are not available in this runtime".into(),
            ));
        }
        if spec["terminalId"]
            .as_str()
            .is_some_and(|terminal_id| !terminal_id.is_empty())
        {
            return Err(HostError::Error(
                "Sandboxed commands cannot target an interactive terminal".into(),
            ));
        }
        let runtime = detect_container_runtime()
            .await
            .unwrap_or(ContainerRuntime::Docker);
        assert_command_sandbox_available(runtime).await?;
        let root = std::path::Path::new(&execution.project_root);
        let root_str = root.to_string_lossy().into_owned();
        let host = SystemSandboxHost::for_authorized_root(root, &root.join(".jait"))?;
        let manager = SandboxManager::new(std::sync::Arc::new(host), runtime);
        let options = CommandOptions {
            command: rewrite_project_path_for_sandbox_command(&raw_command, &root_str),
            project_root: root_str,
            timeout_ms: timeout.as_millis() as u64,
            mount_mode,
            network_enabled: true,
            memory_limit_mb: Some(resolve_sandbox_memory_limit_mb(|k| std::env::var(k).ok())),
            cpu_limit: Some(resolve_sandbox_cpu_limit(|k| std::env::var(k).ok())),
        };
        let cancellation = execution.cancellation.clone();
        let result = tokio::select! {
            biased;
            _ = cancellation.wait_cancelled() => {
                return Err(HostError::Error("Command was cancelled".into()));
            }
            result = manager.run_command(&options) => result?,
        };
        if result.timed_out {
            return Ok(Some(json!({
                "error": format!(
                    "Command timed out after {}ms and was stopped",
                    timeout.as_millis()
                ),
                "timedOut": true,
                "sandbox": true,
                "containerName": result.container_name,
                "hostUnaffected": true,
            })));
        }
        return Ok(Some(json!({
            "output": String::from_utf16_lossy(&result.output.0),
            "exitCode": result.exit_code,
            "timedOut": false,
            "sandbox": true,
            "containerName": result.container_name,
            "hostUnaffected": true,
        })));
    }
    if let Some(terminals) = terminals {
        let preferred = spec["terminalId"].as_str().filter(|id| !id.is_empty());
        let initial_wait = can_yield.then(|| super::chat_terminal::initial_wait(&spec));
        return terminals
            .run(
                execution,
                &command,
                preferred,
                timeout,
                initial_wait,
                background,
            )
            .await
            .map(Some)
            .map_err(HostError::Error);
    }
    let root = execution.project_root.clone();
    let cancellation = execution.cancellation.clone();
    let mut process = if cfg!(windows) {
        let shell = std::env::var_os("COMSPEC").unwrap_or_else(|| "cmd.exe".into());
        let mut cmd = tokio::process::Command::new(shell);
        cmd.arg("/C").arg(&command);
        cmd
    } else {
        let mut cmd = tokio::process::Command::new("sh");
        cmd.arg("-c").arg(&command);
        cmd
    };
    process
        .current_dir(&root)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        process.as_std_mut().process_group(0);
    }
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        process.creation_flags(CREATE_NO_WINDOW);
    }
    let child = process
        .spawn()
        .map_err(|e| HostError::Error(format!("Cannot run command: {e}")))?;
    let mut group = ProcessGroupGuard(child.id());
    let run = child.wait_with_output();
    let outcome = tokio::select! {
        biased;
        _ = cancellation.wait_cancelled() => {
            return Err(HostError::Error("Command was cancelled".into()));
        }
        outcome = tokio::time::timeout(timeout, run) => outcome,
    };
    Ok(Some(match outcome {
        Ok(Ok(output)) => {
            group.disarm();
            let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
            text.push_str(&String::from_utf8_lossy(&output.stderr));
            json!({"output": text, "exitCode": output.status.code(), "timedOut": false})
        }
        Ok(Err(e)) => return Err(HostError::Error(format!("Cannot run command: {e}"))),
        Err(_) => {
            json!({"error": format!("Command timed out after {}ms and was stopped", timeout.as_millis())})
        }
    }))
}

pub(super) fn turn_tool(definition: &Value, fallback: &str) -> TurnTool {
    turn_tool_with_parameters(
        definition,
        fallback,
        Cow::Owned(definition["parameters"].clone()),
    )
}

fn borrowed_turn_tool(definition: &'static Value, fallback: &str) -> TurnTool {
    turn_tool_with_parameters(definition, fallback, Cow::Borrowed(&definition["parameters"]))
}

fn turn_tool_with_parameters(
    definition: &Value,
    fallback: &str,
    parameters: Cow<'static, Value>,
) -> TurnTool {
    TurnTool {
        name: definition["name"].as_str().unwrap_or(fallback).into(),
        description: definition["description"]
            .as_str()
            .unwrap_or_default()
            .into(),
        parameters,
        compatibility_only: false,
    }
}

fn execute_port(tool: Rc<FileTool<Ctx>>) -> ExecutePort<RegistryAuthority> {
    Rc::new(move |_definition, input, ctx| {
        let tool = tool.clone();
        let input = input.value();
        Box::pin(async move {
            let out = tool.execute(&input, ctx).await;
            Ok(RegistryResult {
                ok: json!(out["ok"].as_bool().unwrap_or(true)),
                message: Utf16Text::from(out["message"].as_str().unwrap_or_default().to_owned()),
                data: out.get("data").cloned(),
                change_fields: out.get("changeFields").cloned(),
            })
        })
    })
}

fn calendar_definitions() -> &'static [Value] {
    crate::tools::calendar::metadata()
        .as_array()
        .expect("calendar tool definitions must be an array")
}

pub(super) fn rendered_result(out: Value) -> RegistryResult {
    RegistryResult {
        ok: out["ok"].clone(),
        message: Utf16Text::from(out["message"].as_str().unwrap_or_default().to_owned()),
        data: out.get("data").cloned(),
        change_fields: out.get("changeFields").cloned(),
    }
}

/// Full definitions of the tools the gateway can execute today (the same set `project_tools` mounts).
pub fn project_tool_definitions() -> Result<Vec<Value>, String> {
    let read = metadata("read")
        .ok_or("file.read definition missing")?
        .clone();
    let write = metadata("write")
        .ok_or("file.write definition missing")?
        .clone();
    let terminal = TerminalTools::<Ctx>::metadata()
        .as_array()
        .and_then(|a| a.iter().find(|e| e["name"] == "terminal.run"))
        .ok_or("terminal.run definition missing")?
        .clone();
    let list = metadata("list")
        .ok_or("file.list definition missing")?
        .clone();
    let patch = metadata("patch")
        .ok_or("file.patch definition missing")?
        .clone();
    let stat = metadata("stat")
        .ok_or("file.stat definition missing")?
        .clone();
    Ok([
        read,
        core_read_definition().clone(),
        write,
        terminal,
        list,
        patch,
        stat,
        links::metadata().clone(),
        crate::tools::session_todos::metadata().clone(),
        catalog::metadata().clone(),
        meta_tools::list_metadata().clone(),
        meta_tools::search_metadata().clone(),
        project_tool_batch::definition(),
        project_skill_proposals::definition(),
        decision::metadata().clone(),
        super::team_chat_mount::notify_definition(),
        crate::tools::team_chat::metadata().clone(),
    ]
    .into_iter()
    .chain(cfg!(unix).then(|| crate::tools::terminal_execution::metadata().clone()))
    .chain(messenger_definitions().cloned())
    .chain(calendar_definitions().iter().cloned())
    .chain(super::query_tools::definitions())
    .chain(cfg!(unix).then(|| crate::tools::core_search::metadata().clone()))
    .chain(super::floorplan_tools::definitions())
    .chain(
        crate::tools::homeassistant_tools::definitions()
            .iter()
            .cloned(),
    )
    .chain(super::browser_tools::public_definitions())
    .chain(super::chat_attachments::definitions())
    .collect())
}

/// Start with the shared core taxonomy and the common local chat controls.
pub(super) fn initial_chat_tool_names() -> Result<HashSet<String>, String> {
    static INITIAL: std::sync::LazyLock<Result<HashSet<String>, String>> =
        std::sync::LazyLock::new(|| {
            let core = project_tool_definitions()?
                .into_iter()
                .filter_map(|definition| {
                    (definition["tier"] == "core")
                        .then(|| definition["name"].as_str().map(str::to_owned))
                        .flatten()
                });
            Ok(core
                .chain(
                    [
                        "file.read",
                        "file.write",
                        "terminal.run",
                        "terminal.execution",
                        "tools.search",
                        "tools.list",
                        "jait.catalog",
                        "tools.execute",
                        "user.ask",
                        "todo",
                        "loop.goal",
                        "loop.status",
                        "loop.progress",
                        "loop.pause",
                        "loop.resume",
                        "loop.check",
                    ]
                    .into_iter()
                    .map(str::to_owned),
                )
                .collect())
        });
    INITIAL.clone()
}

/// Recheck session and project authority after consent, immediately before dispatch.
/// This does not serialize project changes with the effect itself.
pub(crate) fn enforce_session_authority(
    executor: &mut Arc<ConsentAwareExecutor>,
    auth: crate::routes::auth::AuthState,
    default_root: std::path::PathBuf,
) {
    enforce_project_authority(executor, auth, default_root, None);
}

pub(crate) fn enforce_project_authority(
    executor: &mut Arc<ConsentAwareExecutor>,
    auth: crate::routes::auth::AuthState,
    default_root: std::path::PathBuf,
    pinned_project: Option<String>,
) {
    let executor = Arc::get_mut(executor).expect("new executor must be uniquely owned");
    executor.set_effect_authority(project_session_authority(
        auth.clone(),
        default_root,
        pinned_project,
    ));
    executor.set_agent_scope(Arc::new(move |ctx| {
        let auth = auth.clone();
        let owner = ctx.user_id.clone();
        let id = ctx.session_id.clone();
        Box::pin(async move {
            auth.with_database(move |db| execution_actor(db, &owner, &id))
                .await
                .map_err(|_| "Could not verify agent execution scope".to_owned())
        })
    }));
}

/// Derive approval scope from the owned session, never tool arguments. Refuse
/// ambiguous links instead of borrowing another actor's saved approval.
pub(crate) fn execution_actor(
    db: &rusqlite::Connection,
    owner: &str,
    session_id: &str,
) -> Result<Option<crate::security::consent_executor::AgentActor>, crate::routes::auth::Error> {
    use crate::security::consent_executor::AgentActor;
    let session = crate::services::sessions::SessionService::new(db)
        .get(session_id, Some(owner))?
        .filter(|s| s.status.as_deref() == Some("active"))
        .ok_or("Chat is no longer active")?;
    let metadata = serde_json::from_str::<Value>(session.metadata.as_deref().unwrap_or("{}"))?;
    let mut stmt = db.prepare(
        "SELECT id,persona_agent_id FROM agent_threads WHERE user_id=?1 AND session_id=?2 LIMIT 2",
    )?;
    let mut rows = stmt.query(rusqlite::params![owner, session_id])?;
    if let Some(thread) = rows.next()? {
        let actor = AgentActor {
            thread: Some(thread.get(0)?),
            persona: thread.get(1)?,
        };
        if rows.next()?.is_some() {
            return Err("Ambiguous agent thread".into());
        }
        return Ok(Some(actor));
    }
    let persona = if !metadata["teamWork"].is_null() {
        Some(
            metadata["teamWork"]["agentId"]
                .as_str()
                .ok_or("Invalid team actor")?
                .to_owned(),
        )
    } else {
        match metadata.get("chatPersonaAgentId") {
            Some(Value::String(id)) if !id.trim().is_empty() => Some(id.clone()),
            Some(Value::Null) => None,
            Some(_) => return Err("Invalid chat actor".into()),
            None => {
                let mut stmt = db.prepare(
                    "SELECT id FROM persona_agents WHERE user_id=?1 AND json_valid(data)
                    AND json_extract(data, '$.chatSessionId')=?2 LIMIT 2",
                )?;
                let mut rows = stmt.query(rusqlite::params![owner, session_id])?;
                let profile = rows
                    .next()?
                    .map(|row| row.get::<_, String>(0))
                    .transpose()?;
                if rows.next()?.is_some() {
                    return Err("Ambiguous chat actor".into());
                }
                profile
            }
        }
    };
    Ok(persona.map(|id| AgentActor {
        persona: Some(id),
        thread: None,
    }))
}

pub(crate) fn session_effect_authority(
    auth: crate::routes::auth::AuthState,
    default_root: std::path::PathBuf,
) -> crate::security::consent_executor::EffectAuthority {
    project_session_authority(auth, default_root, None)
}

pub(crate) fn project_session_authority(
    auth: crate::routes::auth::AuthState,
    default_root: std::path::PathBuf,
    pinned_project: Option<String>,
) -> crate::security::consent_executor::EffectAuthority {
    Arc::new(move |ctx| {
        let pinned_project = pinned_project.clone();
        let auth = auth.clone();
        let owner = ctx.user_id.clone();
        let id = ctx.session_id.clone();
        let root = ctx.project_root.clone();
        let default_root = default_root.clone();
        Box::pin(async move {
            let allowed = auth
                .with_database(move |db| {
                    let session = crate::services::sessions::SessionService::new(db)
                        .get(&id, Some(&owner))?
                        .filter(|session| session.status.as_deref() == Some("active"));
                    let Some(session) = session else {
                        return Ok(false);
                    };
                    let current_root = session
                        .project_path
                        .as_deref()
                        .map(std::path::Path::new)
                        .unwrap_or(default_root.as_path());
                    if current_root != root
                        || (pinned_project.is_some() && session.project_id != pinned_project)
                    {
                        return Ok(false);
                    }
                    Ok(session.allows_local_execution(db, &owner)?)
                })
                .await
                .map_err(|_| "Could not verify project execution authority".to_string())?;
            if allowed {
                Ok(())
            } else {
                Err("Project execution authority is no longer available".into())
            }
        })
    })
}

/// Tool definitions offered to the model, and the consent executor that runs them.
pub fn project_tools(
    user_id: &str,
    session_id: &str,
    consent: ConsentManager,
) -> Result<(Vec<TurnTool>, Arc<ConsentAwareExecutor>), String> {
    project_tools_with_questions(user_id, session_id, consent, None)
}

pub fn project_tools_with_questions(
    user_id: &str,
    session_id: &str,
    consent: ConsentManager,
    questions: Option<crate::services::input_requests::UserQuestionService>,
) -> Result<(Vec<TurnTool>, Arc<ConsentAwareExecutor>), String> {
    project_tools_with_policy(user_id, session_id, consent, questions, HashSet::new())
}

pub fn project_tools_with_policy(
    user_id: &str,
    session_id: &str,
    consent: ConsentManager,
    questions: Option<crate::services::input_requests::UserQuestionService>,
    disabled_tools: HashSet<String>,
) -> Result<(Vec<TurnTool>, Arc<ConsentAwareExecutor>), String> {
    project_tools_with_terminals(
        user_id,
        session_id,
        consent,
        ProjectToolOptions {
            questions,
            disabled_tools,
            ..Default::default()
        },
    )
}

#[derive(Default)]
pub(crate) struct ProjectToolOptions<'a> {
    #[cfg(target_os = "linux")]
    pub secret_files: Option<super::secret_files::SecretFiles>,
    pub mcp_manager: Option<super::external_mcp::Hub>,
    pub chat_reviewer: Option<crate::security::consent_executor::ActionReviewer>,
    pub personal_tools: Option<super::tools_mount::PersonalTools>,
    pub external: Vec<super::external_mcp::BoundTool>,
    pub questions: Option<crate::services::input_requests::UserQuestionService>,
    pub question_resume: Option<crate::services::input_requests::QuestionResume>,
    pub disabled_tools: HashSet<String>,
    pub terminals: Option<super::chat_terminal::ChatTerminals>,
    pub proposal_db: Option<crate::db::worker::DatabaseWorker>,
    pub decision_db: Option<crate::db::worker::DatabaseWorker>,
    pub attachment_db: Option<crate::db::worker::DatabaseWorker>,
    pub meeting_notes_db: Option<crate::db::worker::DatabaseWorker>,
    pub messenger: Option<Arc<MessengerBridge>>,
    pub calendar: Option<Arc<CalendarTools>>,
    pub team_tools: Option<super::team_chat_mount::TeamTools>,
    pub homeassistant: Option<Arc<super::homeassistant::HomeAssistant>>,
    pub browser_tools: Option<super::browser_tools::BrowserTools>,
    pub query_tools: Option<super::query_tools::QueryTools>,
    pub floorplan: Option<Arc<crate::services::floorplan::FloorplanService>>,
    pub allowed_tools: Option<&'a HashSet<String>>,
    /// Origin session of a stored team handoff: consent prompts and approve-all
    /// lookups are keyed to it, and supervised handoffs suppress approve-all.
    pub consent_session_id: Option<String>,
    pub supervised_team_handoff: bool,
    pub persona_read: bool,
}

pub(super) fn decision_engine() -> Option<&'static SystemOne> {
    static ENGINE: std::sync::OnceLock<Option<SystemOne>> = std::sync::OnceLock::new();
    ENGINE
        .get_or_init(|| {
            HttpDecisionTransport::new(1 << 20)
                .ok()
                .map(|http| SystemOne::new(Arc::new(http)))
        })
        .as_ref()
}

pub(super) async fn run_decision(
    database: crate::db::worker::DatabaseWorker,
    owner: String,
    input: Value,
    screenshot: Option<Vec<u8>>,
) -> Value {
    let Some(engine) = decision_engine() else {
        return decision::failure("unavailable", None);
    };
    let Ok(keys) = database
        .run(move |db| Ok(UserService::new(db).get_settings(&owner)?.api_keys))
        .await
    else {
        return decision::failure("unavailable", None);
    };
    let keys = keys.into_iter().collect();
    decision::evaluate_with_screenshot(&input, Some(&keys), None, engine, screenshot).await
}

/// Default tool permissions for the gateway's native project tools, preserving display order.
pub(crate) fn default_project_permissions() -> Vec<ToolPermission> {
    let permission = |name: &str, consent_level, risk, description: &str| ToolPermission {
        tool_name: name.into(),
        consent_level,
        risk,
        allowed_commands: None,
        denied_commands: None,
        allowed_paths: None,
        denied_paths: None,
        description: description.into(),
    };
    let mut permissions = vec![
        permission(
            "user.notify",
            ConsentLevel::None,
            Risk::Low,
            "Post an owner-only update in the saved agent's direct chat",
        ),
        permission(
            "team.chat",
            ConsentLevel::Once,
            Risk::Medium,
            "Read or update a persistent team room and send work to saved agents",
        ),
        permission(
            "browser.profiles",
            ConsentLevel::None,
            Risk::High,
            "List browser profiles. Changes always require individual approval.",
        ),
        permission(
            project_tool_batch::NAME,
            ConsentLevel::None,
            Risk::Medium,
            "Execute a declared batch with each step checked independently",
        ),
        permission(
            project_skill_proposals::NAME,
            ConsentLevel::None,
            Risk::Low,
            "Read an existing project skill or stage a change for owner review",
        ),
        permission(
            "user.ask",
            ConsentLevel::None,
            Risk::Low,
            "Ask the user a question",
        ),
        #[cfg(unix)]
        permission(
            "search",
            ConsentLevel::None,
            Risk::Low,
            "Search files within the project",
        ),
        permission(
            "file.read",
            ConsentLevel::None,
            Risk::Low,
            "Read-only access to files inside the project",
        ),
        permission(
            "terminal.run",
            ConsentLevel::Once,
            Risk::High,
            "Run a shell command in the project root",
        ),
        permission(
            "todo",
            ConsentLevel::None,
            Risk::Low,
            "Track a temporary plan for this conversation",
        ),
        permission(
            "terminal.execution",
            ConsentLevel::None,
            Risk::Low,
            "Inspect or cancel an owned tracked terminal execution",
        ),
        permission(
            "file.list",
            ConsentLevel::None,
            Risk::Low,
            "List a directory inside the project",
        ),
        permission(
            "tools.list",
            ConsentLevel::None,
            Risk::Low,
            "List available tools by category",
        ),
        permission(
            "tools.search",
            ConsentLevel::None,
            Risk::Low,
            "Search available tool schemas",
        ),
        permission(
            "jait.catalog",
            ConsentLevel::None,
            Risk::Low,
            "Discover available Jait capabilities",
        ),
        permission(
            "jait.link",
            ConsentLevel::None,
            Risk::Low,
            "Render an internal Jait link",
        ),
        permission(
            "decision.evaluate",
            ConsentLevel::None,
            Risk::Low,
            "Evaluate bounded questions using the owner's configured model",
        ),
        permission(
            "file.stat",
            ConsentLevel::None,
            Risk::Low,
            "Get metadata for a path inside the project",
        ),
        permission(
            "file.patch",
            ConsentLevel::Once,
            Risk::Medium,
            "Replace the first match of a string in an existing project file",
        ),
        permission(
            "file.write",
            ConsentLevel::Once,
            Risk::Medium,
            "Create or overwrite a file inside the project",
        ),
    ];
    #[cfg(unix)]
    permissions.extend([
        permission("browser.extract",ConsentLevel::Always,Risk::High,"Send visible page text to the configured model to extract typed data"),
        permission("browser.observe",ConsentLevel::Always,Risk::High,"Send visible page text and control labels to the configured model for suggestions"),
        permission(
            "browser.task",
            ConsentLevel::Always,
            Risk::High,
            "Send shared page observations to the configured System One model and request each selected browser action",
        ),
        permission(
            "browser.handoff",
            ConsentLevel::None,
            Risk::Low,
            "Return the shared browser to its owner and wait for an explicit answer",
        ),
        permission(
            "browser.check",
            ConsentLevel::None,
            Risk::Low,
            "Check for an expected element or text in the shared preview",
        ),
        permission(
            "browser.open",
            ConsentLevel::None,
            Risk::Low,
            "Inspect the shared preview (navigating also requires browser.navigate)",
        ),
        #[cfg(target_os = "linux")]
        permission(
            "browser.record",
            ConsentLevel::Always,
            Risk::Medium,
            "Record the shared browser and save a new clip in this project",
        ),
        #[cfg(target_os = "linux")]
        permission(
            "browser.screenshot",
            ConsentLevel::Always,
            Risk::Medium,
            "Capture the shared preview and save a new PNG inside the active project",
        ),
        permission(
            "browser.click",
            ConsentLevel::Dangerous,
            Risk::High,
            "Review and click an exact control in the shared preview",
        ),
        permission(
            "browser.network",
            ConsentLevel::Always,
            Risk::Medium,
            "Read or clear the shared preview's network log, including permitted JSON bodies",
        ),
        permission(
            "browser.navigate",
            ConsentLevel::Always,
            Risk::Medium,
            "Navigate within the shared preview's approved origin",
        ),
        permission(
            "browser.snapshot",
            ConsentLevel::None,
            Risk::Low,
            "Read the shared preview",
        ),
        permission(
            "browser.scroll",
            ConsentLevel::Always,
            Risk::Medium,
            "Scroll the shared preview",
        ),
        permission(
            "browser.type",
            ConsentLevel::Always,
            Risk::Medium,
            "Fill one field in the shared preview",
        ),
        permission(
            "browser.select",
            ConsentLevel::Always,
            Risk::Medium,
            "Choose an option in the shared preview",
        ),
        permission(
            "browser.wait",
            ConsentLevel::None,
            Risk::Low,
            "Wait for a visible element or a short delay in the shared preview",
        ),
        permission(
            "browser.inspect",
            ConsentLevel::None,
            Risk::Low,
            "Inspect the shared preview",
        ),
    ]);
    #[cfg(unix)]
    permissions.extend(
        super::browser_workflows::definitions()
            .iter()
            .filter_map(|definition| {
                let name = definition["name"].as_str()?;
                let (level, risk) = match name {
                    "browser.workflow.list" | "browser.workflow.get" | "browser.workflow.runs" => {
                        (ConsentLevel::None, Risk::Low)
                    }
                    _ => (ConsentLevel::Always, Risk::Medium),
                };
                Some(permission(
                    name,
                    level,
                    risk,
                    definition["description"].as_str()?,
                ))
            }),
    );
    permissions.extend(
        super::chat_attachments::definitions()
            .iter()
            .map(|definition| {
                let name = definition["name"].as_str().expect("attachment tool name");
                let (level, risk) = if name == super::chat_attachments::SAVE {
                    (ConsentLevel::Once, Risk::Medium)
                } else {
                    (ConsentLevel::None, Risk::Low)
                };
                permission(
                    name,
                    level,
                    risk,
                    definition["description"].as_str().unwrap_or_default(),
                )
            }),
    );
    let profile =
        crate::security::tool_profiles::get_profile("coding").expect("reviewed coding profile");
    permissions.extend(
        [
            "plan.run.list",
            "plan.run.status",
            "plan.run.attempts",
            "plan.run.integration",
            "plan.template.list",
        ]
        .into_iter()
        .map(|name| {
            profile
                .get(name)
                .expect("reviewed plan read permission")
                .snapshot()
        }),
    );
    permissions.extend(calendar_definitions().iter().filter_map(|definition| {
        let name = definition["name"].as_str()?;
        Some(permission(
            name,
            ConsentLevel::Once,
            Risk::Low,
            definition["description"].as_str().unwrap_or_default(),
        ))
    }));
    permissions.extend(
        crate::tools::meeting_notes_tools::definitions()
            .iter()
            .filter_map(|definition| {
                let name = definition["name"].as_str()?;
                let (level, risk) = match name {
                    "meeting.notes.update" => (ConsentLevel::Once, Risk::Medium),
                    _ => (ConsentLevel::None, Risk::Low),
                };
                Some(permission(
                    name,
                    level,
                    risk,
                    definition["description"].as_str().unwrap_or_default(),
                ))
            }),
    );
    permissions.extend(messenger_definitions().map(|definition| {
        let name = definition["name"].as_str().unwrap_or_default();
        let (level, risk) = match name {
            "messenger.connect" => (ConsentLevel::None, Risk::Low),
            "messenger.open" => (ConsentLevel::Always, Risk::Medium),
            "messenger.attachment" => (ConsentLevel::Once, Risk::Medium),
            _ => (ConsentLevel::Once, Risk::Low),
        };
        permission(
            name,
            level,
            risk,
            definition["description"].as_str().unwrap_or_default(),
        )
    }));
    for def in super::query_tools::definitions() {
        let name = def["name"].as_str().expect("query name");
        let read = matches!(
            name,
            "codegraph.status" | "codegraph.path" | "codegraph.query"
        );
        permissions.push(permission(
            name,
            if read {
                ConsentLevel::None
            } else {
                ConsentLevel::Always
            },
            if read { Risk::Low } else { Risk::High },
            def["description"].as_str().unwrap_or_default(),
        ));
    }
    permissions
}

fn permission_map(messenger_definitions: Vec<Value>) -> HashMap<String, ToolPermission> {
    static BASE: std::sync::LazyLock<HashMap<String, ToolPermission>> =
        std::sync::LazyLock::new(|| {
            default_project_permissions()
                .into_iter()
                .filter(|perm| !perm.tool_name.starts_with("messenger."))
                .map(|perm| (perm.tool_name.clone(), perm))
                .collect()
        });
    let mut permissions = BASE.clone();
    for definition in messenger_definitions {
        let name = definition["name"].as_str().unwrap_or_default();
        let (level, risk) = match name {
            "messenger.connect" => (ConsentLevel::None, Risk::Low),
            "messenger.open" => (ConsentLevel::Always, Risk::Medium),
            "messenger.attachment" => (ConsentLevel::Once, Risk::Medium),
            _ => (ConsentLevel::Once, Risk::Low),
        };
        permissions.insert(
            name.to_owned(),
            ToolPermission {
                tool_name: name.into(),
                consent_level: level,
                risk,
                allowed_commands: None,
                denied_commands: None,
                allowed_paths: None,
                denied_paths: None,
                description: definition["description"]
                    .as_str()
                    .unwrap_or_default()
                    .into(),
            },
        );
    }
    permissions
}

fn build_permissions(messenger_definitions: Vec<Value>) -> HashMap<String, ToolPermission> {
    permission_map(messenger_definitions)
}

// Production descriptors are fixed for the lifetime of the binary. Use
// registry metadata rather than a caller-supplied tool name or source flag.
fn external_tool_names() -> Result<HashSet<String>, String> {
    static EXTERNAL: std::sync::LazyLock<Result<HashSet<String>, String>> =
        std::sync::LazyLock::new(|| {
            Ok(project_tool_definitions()?
                .iter()
                .filter(|d| crate::tools::registry::external(d))
                .filter_map(|d| d["name"].as_str().map(str::to_owned))
                .collect())
        });
    EXTERNAL.clone()
}

/// The project tools, with `terminal.run` in the session's terminal when `terminals` is set.
pub(crate) fn project_tools_with_terminals(
    user_id: &str,
    session_id: &str,
    consent: ConsentManager,
    options: ProjectToolOptions<'_>,
) -> Result<(Vec<TurnTool>, Arc<ConsentAwareExecutor>), String> {
    build_project_tools(user_id, session_id, consent, options, false)
}

pub(super) fn project_tools_for_http_call(
    user_id: &str,
    session_id: &str,
    consent: ConsentManager,
    options: ProjectToolOptions<'_>,
    tool: &str,
) -> Result<Arc<ConsentAwareExecutor>, String> {
    let (_, executor) =
        build_project_tools(user_id, session_id, consent, options, tool == "file.read")?;
    Ok(executor)
}

fn build_project_tools(
    user_id: &str,
    session_id: &str,
    consent: ConsentManager,
    options: ProjectToolOptions<'_>,
    direct_file_read: bool,
) -> Result<(Vec<TurnTool>, Arc<ConsentAwareExecutor>), String> {
    let ProjectToolOptions {
        #[cfg(target_os = "linux")]
        secret_files,
        mcp_manager,
        chat_reviewer,
        personal_tools,
        external,
        questions,
        question_resume,
        mut disabled_tools,
        terminals,
        proposal_db,
        decision_db,
        attachment_db,
        meeting_notes_db,
        messenger,
        calendar,
        browser_tools,
        query_tools,
        floorplan,
        team_tools,
        homeassistant,
        allowed_tools,
        consent_session_id,
        supervised_team_handoff,
        persona_read,
    } = options;
    // An external definition can replace the built-in in the full registry.
    let direct_file_read = direct_file_read
        && !external.iter().any(|tool| tool.definition["name"] == "file.read");
    let read_definition = metadata("read")
        .ok_or("file.read definition missing")?;
    let write_definition = metadata("write")
        .ok_or("file.write definition missing")?;
    let terminal_definition = TerminalTools::<Ctx>::metadata()
        .as_array()
        .and_then(|a| a.iter().find(|e| e["name"] == "terminal.run"))
        .ok_or("terminal.run definition missing")?;
    let list_definition = metadata("list")
        .ok_or("file.list definition missing")?;
    let patch_definition = metadata("patch")
        .ok_or("file.patch definition missing")?;
    let stat_definition = metadata("stat")
        .ok_or("file.stat definition missing")?;
    let mut turn_tools = vec![
        borrowed_turn_tool(read_definition, "file.read"),
        borrowed_turn_tool(core_read_definition(), "read"),
        borrowed_turn_tool(write_definition, "file.write"),
        borrowed_turn_tool(terminal_definition, "terminal.run"),
        borrowed_turn_tool(list_definition, "file.list"),
        borrowed_turn_tool(patch_definition, "file.patch"),
        borrowed_turn_tool(stat_definition, "file.stat"),
        #[cfg(unix)]
        borrowed_turn_tool(crate::tools::core_search::metadata(), "search"),
        borrowed_turn_tool(links::metadata(), "jait.link"),
        borrowed_turn_tool(crate::tools::session_todos::metadata(), "todo"),
        borrowed_turn_tool(catalog::metadata(), "jait.catalog"),
        borrowed_turn_tool(meta_tools::list_metadata(), "tools.list"),
        borrowed_turn_tool(meta_tools::search_metadata(), "tools.search"),
        turn_tool(&project_tool_batch::definition(), project_tool_batch::NAME),
    ];
    if terminals.is_some() {
        turn_tools.push(borrowed_turn_tool(
            crate::tools::terminal_execution::metadata(),
            "terminal.execution",
        ));
    }
    let device_reviewer = terminals
        .as_ref()
        .map(super::chat_terminal::ChatTerminals::device_reviewer);
    let web_reviewer = query_tools
        .as_ref()
        .map(super::query_tools::QueryTools::web_reviewer);
    if query_tools.is_some() {
        turn_tools.extend(
            super::query_tools::definitions()
                .iter()
                .map(|d| turn_tool(d, "")),
        );
    }
    if decision_db.is_some() {
        turn_tools.push(borrowed_turn_tool(decision::metadata(), "decision.evaluate"));
    }
    if attachment_db.is_some() {
        turn_tools.extend(
            super::chat_attachments::definitions()
                .iter()
                .map(|tool| turn_tool(tool, "")),
        );
    }
    if team_tools.is_some() {
        turn_tools.push(turn_tool(crate::tools::team_chat::metadata(), "team.chat"));
        turn_tools.push(turn_tool(
            &super::team_chat_mount::notify_definition(),
            "user.notify",
        ));
    }
    let team_scope = super::team_chat_mount::TeamScope {
        allowed: allowed_tools.cloned(),
        consent_session: consent_session_id.clone(),
        supervised: supervised_team_handoff,
    };
    if floorplan.is_some() {
        turn_tools.extend(
            super::floorplan_tools::definitions()
                .iter()
                .map(|definition| turn_tool(definition, "")),
        );
    }
    if let Some(tools) = &browser_tools {
        turn_tools.extend(tools.registered_definitions().map(
            |(definition, compatibility_only)| TurnTool {
                compatibility_only,
                ..borrowed_turn_tool(definition, "")
            },
        ));
    }
    if calendar.is_some() {
        turn_tools.extend(
            calendar_definitions()
                .iter()
                .map(|definition| borrowed_turn_tool(definition, "")),
        );
    }
    if homeassistant.is_some() {
        turn_tools.extend(
            crate::tools::homeassistant_tools::definitions()
                .iter()
                .map(|definition| borrowed_turn_tool(definition, "")),
        );
    }
    if meeting_notes_db.is_some() {
        turn_tools.extend(
            crate::tools::meeting_notes_tools::definitions()
                .iter()
                .map(|definition| borrowed_turn_tool(definition, "")),
        );
    }
    let question_context = crate::tools::user_ask::AskContext {
        session_id: session_id.to_owned(),
        user_id: Some(user_id.to_owned()),
        requested_by: None,
        resume: question_resume,
    };
    if questions.is_some() {
        turn_tools.push(borrowed_turn_tool(crate::tools::user_ask::metadata(), "user.ask"));
    }
    let proposal_definition = proposal_db
        .as_ref()
        .map(|_| project_skill_proposals::definition());
    if let Some(definition) = &proposal_definition {
        turn_tools.push(turn_tool(definition, project_skill_proposals::NAME));
    }
    let messenger_definitions: Vec<_> = messenger
        .iter()
        .flat_map(|_| messenger_definitions())
        .collect();
    turn_tools.extend(
        messenger_definitions
            .iter()
            .map(|definition| turn_tool(definition, "")),
    );
    let mut external_names = external_tool_names()?;
    let mut permissions =
        build_permissions(messenger_definitions.iter().cloned().cloned().collect());
    let management = mcp_manager
        .as_ref()
        .map(|_| super::external_mcp::Hub::management_definitions());
    let mcp_reviewer = mcp_manager.map(|hub| hub.reviewer());
    let chat_actions = chat_reviewer
        .as_ref()
        .map(|_| crate::routes::chat::actions::definitions());
    external_names.extend(
        external
            .iter()
            .filter_map(|tool| tool.definition["name"].as_str().map(str::to_owned)),
    );
    #[cfg(target_os = "linux")]
    let private = secret_files
        .as_ref()
        .map(|_| super::secret_files::definition());
    #[cfg(not(target_os = "linux"))]
    let private: Option<Value> = None;
    let mail_defs = personal_tools
        .as_ref()
        .map(|_| crate::tools::email_tools::definitions());
    let plan_defs = personal_tools
        .as_ref()
        .map(|_| crate::tools::plan::definitions());
    let account_defs = personal_tools
        .as_ref()
        .map(|_| super::account_tools::definitions());
    let personal_reviewer = if let Some(service) = &personal_tools {
        // Built-in names are fixed. Only the mounted definitions below depend
        // on this turn's configuration and external connections.
        static BUILTIN_TOGGLEABLE: std::sync::LazyLock<Result<HashSet<String>, String>> =
            std::sync::LazyLock::new(|| {
                Ok(project_tool_definitions()?
                    .iter()
                    .filter(|definition| definition["tier"] != "core")
                    .filter_map(|definition| definition["name"].as_str().map(str::to_owned))
                    .collect())
            });
        let mut toggleable = BUILTIN_TOGGLEABLE.as_ref().map_err(Clone::clone)?.clone();
        toggleable.extend(
            management
                .iter()
                .flatten()
                .chain(chat_actions.iter().flatten())
                .chain(private.iter())
                .chain(account_defs.iter().flatten())
                .chain(plan_defs.iter().flatten())
                .chain(mail_defs.iter().flatten())
                .chain(external.iter().map(|tool| &tool.definition))
                .filter(|definition| definition["tier"] != "core")
                .filter_map(|definition| definition["name"].as_str().map(str::to_owned)),
        );
        let account = service.account.clone().reviewer(toggleable);
        let plans = service.plans.clone().reviewer();
        let mail = service.mail.clone().reviewer();
        let reviewer: crate::security::consent_executor::ActionReviewer =
            Arc::new(move |name, input, ctx| {
                if name == super::account_tools::UPDATE {
                    account(name, input, ctx)
                } else if crate::tools::email_tools::is_change(name) {
                    mail(name, input, ctx)
                } else {
                    plans(name, input, ctx)
                }
            });
        Some(reviewer)
    } else {
        None
    };
    for definition in management
        .iter()
        .flatten()
        .chain(chat_actions.iter().flatten())
        .chain(account_defs.iter().flatten())
        .chain(plan_defs.iter().flatten())
        .chain(mail_defs.iter().flatten())
        .chain(private.iter())
        .chain(external.iter().map(|tool| &tool.definition))
    {
        let entry = turn_tool(definition, "");
        let read = entry.name == super::account_tools::GET
            || crate::tools::email_tools::is_read(&entry.name)
            || crate::tools::plan::READS.contains(&entry.name.as_str());
        permissions.insert(
            entry.name.clone(),
            ToolPermission {
                tool_name: entry.name.clone(),
                consent_level: if read {
                    ConsentLevel::None
                } else {
                    ConsentLevel::Dangerous
                },
                risk: if read { Risk::Low } else { Risk::High },
                allowed_commands: None,
                denied_commands: None,
                allowed_paths: None,
                denied_paths: None,
                description: entry.description.clone(),
            },
        );
        turn_tools.push(entry);
    }
    configure_core_read(persona_read, &mut disabled_tools, &mut permissions);
    if let Some(definition) = crate::tools::code_mode::definition() {
        turn_tools.push(turn_tool(&definition, crate::tools::code_mode::NAME));
    }
    if let Some(allowed) = allowed_tools {
        disabled_tools.extend(
            turn_tools
                .iter()
                .filter(|tool| !allowed.contains(&tool.name))
                .map(|tool| tool.name.clone()),
        );
    }
    turn_tools
        .retain(|tool| !crate::tools::tool_names::is_tool_disabled(&tool.name, &disabled_tools));
    let list_disabled = disabled_tools.clone();
    let search_disabled = disabled_tools.clone();
    let catalog_disabled = disabled_tools.clone();
    let messenger_registry_definitions = messenger_definitions.clone();
    #[cfg(unix)]
    let click_reviewer = browser_tools
        .as_ref()
        .map(super::browser_tools::BrowserTools::click_reviewer);
    #[cfg(unix)]
    let browser_operation = browser_tools
        .as_ref()
        .map(super::browser_tools::BrowserTools::operation);
    let (handle_tx, handle_rx) = std::sync::mpsc::channel();
    let start_registry = move || {
        std::thread::Builder::new()
        .name("jait-chat-tools".into())
        .spawn(move || {
            let runtime = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(runtime) => runtime,
                Err(_) => return,
            };
            let local = tokio::task::LocalSet::new();
            local.block_on(&runtime, async move {
                let mut registry: ToolRegistry<RegistryAuthority> =
                    ToolRegistry::new(Rc::new(|| uuid::Uuid::new_v4().to_string()));
                registry.register(
                    read_definition.clone(),
                    execute_port(Rc::new(create_file_read_tool(host_port()))),
                );
                let start_owner = |registry: Rc<ToolRegistry<RegistryAuthority>>| {
                    let (owner, handle) =
                        RegistryOwner::new(registry, None, NonZeroUsize::new(8).unwrap());
                    let _ = handle_tx.send(handle);
                    owner
                };
                if direct_file_read {
                    start_owner(Rc::new(registry)).run().await;
                    return;
                }
                registry.register(core_read_definition().clone(), Rc::new(|_, input, ctx| {
                    let args = input.value();
                    Box::pin(async move {
                        if args.get("nodeId").is_some()
                            || !ctx.capabilities.execution().project_root.is_absolute()
                            || args["path"].as_str().is_none_or(|p| p.trim().is_empty())
                        {
                            return Ok(rendered_result(json!({"ok":false,"message":"Expected a local project path."})));
                        }
                        let reader = crate::tools::core_io::CoreIo::new(host_port());
                        Ok(rendered_result(reader.read(&args, ctx).await))
                    })
                }));
                registry.register(
                    write_definition.clone(),
                    execute_port(Rc::new(create_file_write_tool(host_port()))),
                );
                registry.register(
                    list_definition.clone(),
                    execute_port(Rc::new(create_file_list_tool(host_port()))),
                );
                registry.register(
                    patch_definition.clone(),
                    execute_port(Rc::new(create_file_patch_tool(host_port()))),
                );
                registry.register(
                    stat_definition.clone(),
                    execute_port(Rc::new(create_file_stat_tool(host_port()))),
                );
                // Each registry belongs to one run. The durable tool result
                // supplies the next turn's list after owner-checked history load.
                let todos=crate::tools::session_todos::SessionTodos::default();
                registry.register(
                    crate::tools::session_todos::metadata().clone(),
                    Rc::new(move |_,input,ctx|{
                        let session=&ctx.capabilities.execution().session_id;
                        let out=json!(todos.execute(&input.value(),session));
                        Box::pin(async move {Ok(rendered_result(out))})
                    }),
                );
                registry.register(
                    links::metadata().clone(),
                    Rc::new(|_definition, input, _ctx| {
                        let out = rendered_result(links::render_link(&input.value()));
                        Box::pin(async move { Ok(out) })
                    }),
                );
                if let Some(terminals) = terminals.clone() {
                    registry.register(
                        crate::tools::terminal_execution::metadata().clone(),
                        Rc::new(move |_definition, input, ctx| {
                            let out = terminals.execution(&input.value(), ctx.capabilities.execution());
                            Box::pin(async move { Ok(rendered_result(out)) })
                        }),
                    );
                }
                #[cfg(unix)]
                registry.register(crate::tools::core_search::metadata().clone(),Rc::new(|_,input,ctx|{
                    let args=input.value();
                    Box::pin(async move{
                        let exec=ctx.capabilities.execution();
                        let result=super::project_search_tool::execute(exec.project_root.clone(),&args,&exec.cancellation).await;
                        Ok(rendered_result(result))
                    })
                }));
                let terminal = Rc::new(TerminalTools::new(terminal_port(terminals)));
                registry.register(
                    terminal_definition.clone(),
                    Rc::new(move |_definition, input, ctx| {
                        let terminal = terminal.clone();
                        let input = input.value();
                        Box::pin(async move {
                            let context = json!({});
                            let out = terminal.run(&input, &context, ctx).await;
                            Ok(RegistryResult {
                                ok: json!(out["ok"].as_bool().unwrap_or(true)),
                                message: Utf16Text::from(
                                    out["message"].as_str().unwrap_or_default().to_owned(),
                                ),
                                data: out.get("data").cloned(),
                                change_fields: out.get("changeFields").cloned(),
                            })
                        })
                    }),
                );
                if let Some(bridge) = messenger {
                    let tools = Rc::new(MessengerTools::from_bridge(bridge));
                    for definition in messenger_registry_definitions {
                        registry.register(definition.clone(), Rc::new({
                            let tools = Rc::clone(&tools);
                            move |definition, input, ctx| {
                                let tools = Rc::clone(&tools);
                                let name = definition["name"].as_str().unwrap_or_default().to_owned();
                                let execution = ctx.capabilities.execution().clone();
                                let cancellation = execution.cancellation.clone();
                                let input = input.value();
                                Box::pin(async move {
                                    let signal = MessengerAbortSignal::default();
                                    let request_signal = Some(signal.clone());
                                    let result = tokio::select! {
                                        biased;
                                        _ = cancellation.wait_cancelled() => {
                                            signal.abort();
                                            json!({"ok":false,"message":"Cancelled."})
                                        }
                                        result = async {
                                            if name == "messenger.attachment" {
                                                return save_messenger_attachment(&tools, &input, &execution, &request_signal).await;
                                            }
                                            let identity = json!({"userId": execution.user_id});
                                            tools.execute(&name, &input, &identity, &request_signal).await
                                        } => {
                                            result.unwrap_or_else(|_| json!({"ok":false,"message":"Messenger request failed."}))
                                        }
                                    };
                                    Ok(RegistryResult {
                                        ok: json!(result["ok"].as_bool().unwrap_or(false)),
                                        message: Utf16Text::from(result["message"].as_str().unwrap_or_default().to_owned()),
                                        data: result.get("data").cloned(),
                                        change_fields: result.get("changeFields").cloned(),
                                    })
                                })
                            }
                        }));
                    }
                }
                if let Some(tools)=query_tools{tools.register(&mut registry);}
                if let Some(database) = decision_db {
                    registry.register(
                        decision::metadata().clone(),
                        Rc::new(move |_definition, input, ctx| {
                            let database = database.clone();
                            let execution = ctx.capabilities.execution();
                            let owner = execution.user_id.clone();
                            let cancellation = execution.cancellation.clone();
                            let input = input.value();
                            Box::pin(async move {
                                let result = tokio::select! {
                                    biased;
                                    _ = cancellation.wait_cancelled() => decision::failure("cancelled", None),
                                    result = run_decision(database, owner, input,None) => result,
                                };
                                Ok(RegistryResult {
                                    ok: result["ok"].clone(),
                                    message: Utf16Text::from(result["message"].as_str().unwrap_or_default().to_owned()),
                                    data: result.get("data").cloned(),
                                    change_fields: result.get("changeFields").cloned(),
                                })
                            })
                        }),
                    );
                }
                if let (Some(db), Some(definition)) = (proposal_db, proposal_definition) {
                    registry.register(
                        definition,
                        Rc::new(move |_definition, input, ctx| {
                            let db = db.clone();
                            let execution = ctx.capabilities.execution();
                            let owner = execution.user_id.clone();
                            let session = execution.session_id.clone();
                            let input = input.value();
                            Box::pin(async move {
                                let result =
                                    project_skill_proposals::execute(db, owner, session, input)
                                        .await;
                                Ok(RegistryResult {
                                    ok: json!(result["ok"].as_bool().unwrap_or(false)),
                                    message: Utf16Text::from(
                                        result["message"].as_str().unwrap_or_default().to_owned(),
                                    ),
                                    data: result.get("data").cloned(),
                                    change_fields: result.get("changeFields").cloned(),
                                })
                            })
                        }),
                    );
                }
                if let Some(db)=attachment_db {
                    for entry in super::chat_attachments::definitions(){
                        let db=db.clone();
                        registry.register(entry,Rc::new(move |definition,input,ctx| {
                            let db=db.clone();
                            let name=definition["name"].as_str().unwrap_or_default().to_owned();
                            let value=input.value();
                            Box::pin(async move {
                                let result=super::chat_attachments::execute(&db,&name,value,ctx.capabilities.execution()).await;
                                Ok(rendered_result(result))
                            })
                        }));
                    }
                }
                if let (Some(personal),Some([read,update]),Some(plan_defs))=(personal_tools,account_defs,plan_defs){
                    for definition in mail_defs.into_iter().flatten(){
                        let mail=personal.mail.clone();
                        let name=definition["name"].as_str().unwrap_or_default().to_owned();
                        registry.register(definition,Rc::new(move|_,input,ctx|{
                            let name=name.clone();
                            let mail=mail.clone();
                            let args=input.value();
                            Box::pin(async move{
                                if !crate::tools::email_tools::is_read(&name){
                                    return Ok(rendered_result(json!({"ok":false,"message":"Mail changes require individual approval."})));
                                }
                                Ok(rendered_result(json!(mail.read(&name,&args,ctx.capabilities.execution()).await)))
                            })
                        }));
                    }
                    for definition in plan_defs{
                        let plans=personal.plans.clone();
                        let name=definition["name"].as_str().unwrap_or_default().to_owned();
                        registry.register(definition,Rc::new(move|_,input,ctx|{
                            let name=name.clone();
                            let plans=plans.clone();
                            let args=input.value();
                            Box::pin(async move{
                                if !crate::tools::plan::READS.contains(&name.as_str()){
                                    return Ok(rendered_result(json!({"ok":false,"message":"Changing a plan requires individual approval."})));
                                }
                                Ok(rendered_result(json!(plans.read(name,args,ctx.capabilities.execution()).await)))
                            })
                        }));
                    }
                    let service=personal.account;
                    registry.register(read,Rc::new(move |_,input,ctx|{
                        let service=service.clone();
                        let args=input.value();
                        Box::pin(async move{Ok(rendered_result(json!(service.read(&args,ctx.capabilities.execution()).await)))})
                    }));
                    registry.register(update,Rc::new(|_,_,_|Box::pin(async{
                        Ok(rendered_result(json!({"ok":false,"message":"Saving settings requires individual approval."})))
                    })));
                }
                // Discovery uses the registry. Only the consent executor can
                // bind a management action to the exact reviewed configuration.
                for definition in management.into_iter().flatten().chain(chat_actions.into_iter().flatten()){
                    registry.register(definition,Rc::new(|_,_,_|Box::pin(async{
                        Ok(rendered_result(json!({"ok":false,"message":"This tool needs an individually reviewed action."})))
                    })));
                }
                #[cfg(target_os="linux")]
                if let (Some(service),Some(definition))=(secret_files,private){
                    registry.register(definition,Rc::new(move |_,input,ctx|{
                        let service=service.clone();
                        let args=input.value();
                        Box::pin(async move{Ok(rendered_result(service.execute(args,ctx.capabilities.execution()).await))})
                    }));
                }
                for tool in external {
                    registry.register(tool.definition.clone(),Rc::new(move |_,input,ctx|{
                        let tool=tool.clone();
                        let args=input.value();
                        Box::pin(async move {Ok(rendered_result(tool.execute(args,ctx.capabilities.execution()).await))})
                    }));
                }
                if let Some(team_tools) = team_tools {
                    let notifications=team_tools.clone();
                    registry.register(super::team_chat_mount::notify_definition(),Rc::new(move |_,input,ctx|{
                        let notifications=notifications.clone();
                        let input=input.value();
                        Box::pin(async move {Ok(rendered_result(notifications.notify(input,ctx.capabilities.execution()).await))})
                    }));
                    registry.register(
                        crate::tools::team_chat::metadata().clone(),
                        Rc::new(move |_, input, ctx| {
                            let tools = team_tools.clone();
                            let scope = team_scope.clone();
                            let input = input.value();
                            Box::pin(async move {
                                let result = tools.execute(input, ctx.capabilities.execution(), scope).await;
                                Ok(rendered_result(result))
                            })
                        }),
                    );
                }
                if let Some(floorplan) = floorplan {
                    for definition in super::floorplan_tools::definitions() {
                        let floorplan = floorplan.clone();
                        registry.register(definition, Rc::new(move |definition, input, ctx| {
                            let floorplan = floorplan.clone();
                            let name = definition["name"].as_str().unwrap_or_default();
                            let input = input.value();
                            Box::pin(async move {
                                let result = super::floorplan_tools::execute(&floorplan, name, &input, ctx.capabilities.execution()).await;
                                Ok(rendered_result(result))
                            })
                        }));
                    }
                }
                if let Some(browser_tools) = browser_tools {
                    for (definition, compatibility_only) in browser_tools.registered_definitions() {
                        let tools = browser_tools.clone();
                        let execute: ExecutePort<RegistryAuthority> = Rc::new(move |definition, input, ctx| {
                            let tools = tools.clone();
                            let name = definition["name"].as_str().unwrap_or_default();
                            let value = input.value();
                            Box::pin(async move {
                                Ok(rendered_result(tools.execute(name, value, ctx.capabilities.execution()).await))
                            })
                        });
                        if compatibility_only {
                            registry.register_compatibility(definition.clone(), execute);
                        } else {
                            registry.register(definition.clone(), execute);
                        }
                    }
                }
                if let Some(homeassistant) = homeassistant {
                    for definition in crate::tools::homeassistant_tools::definitions() {
                        let tools = homeassistant.clone();
                        registry.register(
                            definition.clone(),
                            Rc::new(move |definition, input, ctx| {
                                let tools = tools.clone();
                                let name = definition["name"].as_str().unwrap_or_default().to_owned();
                                let input = input.value();
                                let execution = ctx.capabilities.execution().clone();
                                Box::pin(async move {
                                    Ok(rendered_result(tools.execute(&name, &input, &execution).await))
                                })
                            }),
                        );
                    }
                }
                if let Some(calendar) = calendar {
                    for definition in calendar_definitions() {
                        let calendar = calendar.clone();
                        registry.register(
                            definition.clone(),
                            Rc::new(move |definition, input, ctx| {
                                let calendar = calendar.clone();
                                let name =
                                    definition["name"].as_str().unwrap_or_default().to_owned();
                                let input = input.value();
                                let owner = ctx.capabilities.execution().user_id.clone();
                                Box::pin(async move {
                                    let result =
                                        calendar.execute(&name, &input, Some(&owner)).await;
                                    Ok(rendered_result(result))
                                })
                            }),
                        );
                    }
                }
                if let Some(meeting_notes_db) = meeting_notes_db {
                    for definition in crate::tools::meeting_notes_tools::definitions() {
                        let meeting_notes_db = meeting_notes_db.clone();
                        registry.register(
                            definition.clone(),
                            Rc::new(move |definition, input, ctx| {
                                let meeting_notes_db = meeting_notes_db.clone();
                                let name =
                                    definition["name"].as_str().unwrap_or_default().to_owned();
                                let input = input.value();
                                let owner = ctx.capabilities.execution().user_id.clone();
                                Box::pin(async move {
                                    let result = crate::tools::meeting_notes_tools::execute(
                                        &meeting_notes_db,
                                        &name,
                                        &input,
                                        Some(&owner),
                                    )
                                    .await;
                                    Ok(rendered_result(result))
                                })
                            }),
                        );
                    }
                }
                if let Some(questions) = questions {
                    registry.register(
                        crate::tools::user_ask::metadata().clone(),
                        Rc::new(move |_definition, input, ctx| {
                            let questions = questions.clone();
                            let mut context = question_context.clone();
                            if ctx.capabilities.execution().origin
                                == crate::security::consent_executor::ExecutionOrigin::Mcp
                            {
                                context.requested_by = Some("mcp-client".into());
                            }
                            let input = input.value();
                            let cancellation = ctx.capabilities.execution().cancellation.clone();
                            Box::pin(async move {
                                let out = match serde_json::from_value(input) {
                                    // The registry keeps admitted effects alive for cleanup. Drop
                                    // the wait on cancellation so a resumable request can wake
                                    // its chat; a direct question removes itself on drop.
                                    Ok(input) => tokio::select! {
                                        biased;
                                        _ = cancellation.wait_cancelled() => {
                                            json!({"ok": false, "message": "The question wait was interrupted."})
                                        }
                                        result = crate::tools::user_ask::execute(&questions, input, &context) => result,
                                    },
                                    Err(_) => {
                                        json!({"ok": false, "message": "Invalid user.ask input"})
                                    }
                                };
                                Ok(RegistryResult {
                                    ok: json!(out["ok"].as_bool().unwrap_or(false)),
                                    message: Utf16Text::from(
                                        out["message"].as_str().unwrap_or_default().to_owned(),
                                    ),
                                    data: out.get("data").cloned(),
                                    change_fields: out.get("changeFields").cloned(),
                                })
                            })
                        }),
                    );
                }
                let registry = Rc::new_cyclic(
                    |registry_ref: &std::rc::Weak<ToolRegistry<RegistryAuthority>>| {
                        let list_registry = registry_ref.clone();
                        registry.register(
                            meta_tools::list_metadata().clone(),
                            Rc::new(move |_definition, input, ctx| {
                                let registry =
                                    list_registry.upgrade().expect("registry owns tools.list");
                                let mcp =
                                    ctx.capabilities.execution().origin == crate::security::consent_executor::ExecutionOrigin::Mcp;
                                let result = meta_tools::list_registered(
                                    &registry,
                                    &list_disabled,
                                    &input.value(),
                                    mcp,
                                );
                                Box::pin(async move { Ok(result) })
                            }),
                        );
                        let search_registry = registry_ref.clone();
                        registry.register(
                            meta_tools::search_metadata().clone(),
                            Rc::new(move |_definition, input, ctx| {
                                let registry = search_registry
                                    .upgrade()
                                    .expect("registry owns tools.search");
                                let mcp =
                                    ctx.capabilities.execution().origin == crate::security::consent_executor::ExecutionOrigin::Mcp;
                                let result = meta_tools::search_registered(
                                    &registry,
                                    &search_disabled,
                                    &input.value(),
                                    mcp,
                                );
                                Box::pin(async move { Ok(result) })
                            }),
                        );
                        let registry_ref = registry_ref.clone();
                        registry.register(
                            catalog::metadata().clone(),
                            Rc::new(move |_definition, input, ctx| {
                                let catalog =
                                    registry_ref.upgrade().expect("registry owns the catalog");
                                let tool = CatalogTool::new(NativeCatalog {
                                    registry: &catalog,
                                    disabled: &catalog_disabled,
                                });
                                let context = match ctx.capabilities.execution().origin {
                                    crate::security::consent_executor::ExecutionOrigin::Mcp => json!({"requestedBy":"mcp-client"}),
                                    _ => Value::Null,
                                };
                                let out = tool.execute(&input.value(), &context);
                                Box::pin(async move { Ok(rendered_result(out)) })
                            }),
                        );
                        registry
                    },
                );
                start_owner(registry).run().await;
            });
        })
    };
    // Most turns never execute a tool. Build their registry only on the first
    // call and share it across the remaining calls in the same turn.
    let registry = std::sync::LazyLock::new(move || {
        start_registry().map_err(|error| error.to_string())?;
        let handle = handle_rx
            .recv()
            .map_err(|_| "tool registry failed to start")?;
        Ok::<_, String>(consent_delegate(handle))
    });
    let registry = Arc::new(registry);
    let delegate: ToolDelegate = Arc::new(move |name, input, context, permit| {
        let registry = Arc::clone(&registry);
        Box::pin(async move {
            let execute = std::sync::LazyLock::force(&registry)
                .as_ref()
                .map_err(Clone::clone)?;
            execute(name, input, context, permit).await
        })
    });
    let executor = ConsentAwareExecutor::new(
        ConsentExecutorOptions {
            user_id: user_id.into(),
            session_id: session_id.into(),
            permissions,
            session_approvals: Default::default(),
            profile_name: None,
            max_concurrent: NonZeroU16::new(4).unwrap(),
        },
        consent,
        Arc::new(NoTrust),
        delegate,
    )
    .with_mcp_reviewer(mcp_reviewer)
    .with_chat_reviewer(chat_reviewer)
    .with_personal_reviewer(personal_reviewer)
    .with_web_reviewer(web_reviewer)
    .with_device_reviewer(device_reviewer)
    .with_external_tools(external_names)
    .with_disabled_tools(disabled_tools)
    .with_allowed_tools(allowed_tools.cloned())
    .with_consent_session(consent_session_id.clone())
    .with_supervised_team_handoff(supervised_team_handoff);
    #[cfg(unix)]
    let executor = executor
        .with_click_reviewer(click_reviewer)
        .with_browser_operation(browser_operation);
    Ok((turn_tools, Arc::new(executor)))
}

#[cfg(test)]
mod question_integration_tests {
    use super::*;
    use crate::security::consent_executor::{
        ExecuteOptions, ExecutionOrigin, RuntimeMode, ToolExecutionContext,
    };

    #[test]
    fn combined_reader_respects_each_component_policy_and_explicit_rules() {
        for name in ["file.read", "file.list"] {
            let mut permissions = build_permissions(vec![]);
            let mut disabled = HashSet::from([name.to_string()]);
            configure_core_read(true, &mut disabled, &mut permissions);
            assert!(disabled.contains("read"));
            disabled.clear();
            permissions.get_mut(name).unwrap().denied_paths = Some(vec!["secret".into()]);
            configure_core_read(true, &mut disabled, &mut permissions);
            assert!(disabled.contains("read"));
        }
        let mut permissions = build_permissions(vec![]);
        let mut disabled = HashSet::new();
        configure_core_read(false, &mut disabled, &mut permissions);
        assert!(!permissions.contains_key("read"));
        permissions.insert("read".into(), permissions["file.write"].clone());
        configure_core_read(true, &mut disabled, &mut permissions);
        assert_ne!(permissions["read"].consent_level, ConsentLevel::None);
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn persona_read_stays_in_project_without_prompts() {
        let base = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/disposable")
            .join(format!("persona-read-{}", uuid::Uuid::new_v4()));
        let root = base.join("project");
        let notes = root.join(".jait/notes.txt");
        std::fs::create_dir_all(notes.parent().unwrap()).unwrap();
        std::fs::write(&notes, "first\nsecond\nthird").unwrap();
        let outside = base.join("outside.txt");
        std::fs::write(&outside, "private").unwrap();
        std::os::unix::fs::symlink(&outside, root.join("link")).unwrap();
        let consent = ConsentManager::default();
        let allowed = HashSet::from(["read".to_owned()]);
        let (tools, executor) = project_tools_with_terminals(
            "owner",
            "session",
            consent.clone(),
            ProjectToolOptions {
                persona_read: true,
                allowed_tools: Some(&allowed),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].name, "read");
        let context = ToolExecutionContext {
            user_id: "owner".into(),
            session_id: "session".into(),
            action_id: "action".into(),
            project_root: root,
            origin: ExecutionOrigin::Agent,
            runtime_mode: RuntimeMode::Guarded,
            cancellation: Default::default(),
            on_output: None,
            on_nested_event: None,
        };
        let read = |input: Value| {
            let context = &context;
            let executor = &executor;
            async move {
                tokio::time::timeout(
                    std::time::Duration::from_secs(3),
                    executor.execute("read", &input, context, ExecuteOptions::default()),
                )
                .await
                .unwrap()
                .unwrap()
            }
        };
        let listing = read(json!({"path":"."})).await;
        assert!(listing.ok, "{}", listing.message);
        assert_eq!(listing.data.unwrap()["entries"], json!([".jait/", "link"]));
        let file = read(json!({"path":notes,"startLine":2,"endLine":2})).await;
        assert!(file.ok, "{}", file.message);
        assert_eq!(file.data.unwrap()["content"], "2\tsecond");
        for input in [
            json!({"path":outside}),
            json!({"path":"../outside.txt"}),
            json!({"path":"link"}),
            json!({"path":""}),
            json!({"path":".", "nodeId":"device"}),
            json!({"path":".", "nodeId":"gateway"}),
        ] {
            assert!(!read(input.clone()).await.ok, "{input}");
        }
        assert_eq!(consent.pending_count(), 0);
        std::fs::remove_dir_all(base).unwrap();
    }

    #[tokio::test]
    async fn disabled_tool_is_rejected_before_consent_or_dispatch() {
        let consent = ConsentManager::default();
        let (tools, executor) = project_tools_with_policy(
            "owner",
            "session",
            consent.clone(),
            None,
            HashSet::from(["terminal.run".to_string()]),
        )
        .unwrap();
        assert!(!tools.iter().any(|tool| tool.name == "terminal.run"));
        let context = ToolExecutionContext {
            user_id: "owner".into(),
            session_id: "session".into(),
            action_id: "action".into(),
            project_root: PathBuf::from("/"),
            origin: ExecutionOrigin::Agent,
            runtime_mode: RuntimeMode::Guarded,
            cancellation: Default::default(),
            on_output: None,
            on_nested_event: None,
        };
        let result = executor
            .execute(
                "terminal.run",
                &json!({"command":"true"}),
                &context,
                ExecuteOptions::default(),
            )
            .await
            .unwrap();
        assert!(!result.ok);
        assert!(result.message.contains("disabled"));
    }

    #[tokio::test]
    async fn settings_dispatcher_shares_owner_scoped_question_service() {
        let questions = crate::services::input_requests::UserQuestionService::default();
        let (tools, executor) = project_tools_with_questions(
            "owner",
            "session",
            ConsentManager::default(),
            Some(questions.clone()),
        )
        .unwrap();
        assert!(tools.iter().any(|tool| tool.name == "user.ask"));
        let context = ToolExecutionContext {
            user_id: "owner".into(),
            session_id: "session".into(),
            action_id: "action".into(),
            project_root: PathBuf::from("/"),
            origin: ExecutionOrigin::Agent,
            runtime_mode: RuntimeMode::Guarded,
            cancellation: Default::default(),
            on_output: None,
            on_nested_event: None,
        };
        let task = tokio::spawn(async move {
            executor
                .execute(
                    "user.ask",
                    &json!({"questions":[{"id":"q","header":"Question","question":"Proceed?"}]}),
                    &context,
                    ExecuteOptions::default(),
                )
                .await
                .unwrap()
        });
        let request = tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                if let Some(request) = questions
                    .list_pending(Some("session"), Some("owner"))
                    .into_iter()
                    .next()
                {
                    break request;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("dispatcher should create a question");
        assert!(
            questions
                .list_pending(Some("session"), Some("other"))
                .is_empty()
        );
        assert!(!questions.submit(&request.id, json!({"answers":{}}), Some("other")));
        assert!(questions.submit(
            &request.id,
            json!({"answers":{"q":{"selected":["yes"]}}}),
            Some("owner")
        ));
        let result = tokio::time::timeout(std::time::Duration::from_secs(5), task)
            .await
            .unwrap()
            .unwrap();
        assert!(result.ok, "{}", result.message);
        assert_eq!(result.data.unwrap()["answers"]["q"]["selected"][0], "yes");
    }
}

#[cfg(test)]
mod terminal_cancellation_tests {
    use super::*;
    use crate::{
        execution::process_runner::ProcessCancellation,
        security::consent_executor::{
            ExecuteOptions, ExecutionOrigin, RuntimeMode, ToolExecutionContext,
        },
    };
    use std::time::{Duration, Instant};

    #[tokio::test]
    async fn cancelled_chat_terminal_command_is_stopped_with_its_process_group() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/chat-terminal-cancellation-tests")
            .join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir_all(&root).unwrap();
        let consent = ConsentManager::default();
        consent.enable_approve_all_for_session("session").unwrap();
        let (_tools, executor) = project_tools("owner", "session", consent).unwrap();
        let cancellation = ProcessCancellation::default();
        let context = ToolExecutionContext {
            user_id: "owner".into(),
            session_id: "session".into(),
            action_id: "action".into(),
            project_root: root.clone(),
            origin: ExecutionOrigin::Agent,
            runtime_mode: RuntimeMode::Guarded,
            cancellation: cancellation.clone(),
            on_output: None,
            on_nested_event: None,
        };
        let input = json!({"command": "touch started && sleep 3 && touch finished"});
        let task = tokio::spawn(async move {
            executor
                .execute("terminal.run", &input, &context, ExecuteOptions::default())
                .await
        });
        let started = Instant::now();
        tokio::time::timeout(Duration::from_secs(10), async {
            while !root.join("started").exists() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("command must start");
        cancellation.cancel();
        let outcome = tokio::time::timeout(Duration::from_secs(2), task)
            .await
            .expect("cancelled execution must return promptly")
            .unwrap();
        assert!(
            !matches!(outcome, Ok(ref result) if result.ok),
            "{outcome:?}"
        );
        // Wait past the command's own sleep: a surviving shell or child would create `finished`.
        tokio::time::sleep(Duration::from_secs(5).saturating_sub(started.elapsed())).await;
        assert!(!root.join("finished").exists());
        let _ = std::fs::remove_dir_all(&root);
    }
}

#[cfg(test)]
mod path_policy_tests {
    use super::*;
    use crate::security::consent_executor::{
        ExecuteOptions, ExecutionOrigin, RuntimeMode, ToolExecutionContext,
    };

    fn execution_context(root: PathBuf) -> ToolExecutionContext {
        ToolExecutionContext {
            user_id: "owner".into(),
            session_id: "session".into(),
            action_id: "action".into(),
            project_root: root,
            origin: ExecutionOrigin::Agent,
            runtime_mode: RuntimeMode::Guarded,
            cancellation: Default::default(),
            on_output: None,
            on_nested_event: None,
        }
    }

    #[test]
    fn chat_paths_pass_the_reference_policy_before_scoped_access() {
        let root = PathBuf::from("/srv/project");
        assert_eq!(
            relative(&root, "notes/a.md").unwrap(),
            PathBuf::from("notes/a.md")
        );
        // A name that merely starts with `..` is an ordinary file, not a parent reference.
        assert_eq!(
            relative(&root, "..notes.md").unwrap(),
            PathBuf::from("..notes.md")
        );
        assert_eq!(
            relative(&root, "/srv/project/src/lib.rs").unwrap(),
            PathBuf::from("src/lib.rs")
        );
        assert_eq!(relative(&root, ".").unwrap(), PathBuf::new());
        for refused in [
            ".ssh/id_rsa",
            "docs/../.aws/credentials",
            "/etc/passwd",
            "../secret",
            "/srv/other/x",
        ] {
            assert!(relative(&root, refused).is_err(), "{refused}");
        }
    }

    #[tokio::test]
    async fn file_batch_stops_after_denial_or_cancellation() {
        use std::time::Duration;

        for cancel in [false, true] {
            let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../.jait/artifacts/chat-file-policy-tests")
                .join(uuid::Uuid::new_v4().to_string());
            std::fs::create_dir_all(&root).unwrap();
            let consent = ConsentManager::default();
            let (_, executor) = project_tools("owner", "session", consent.clone()).unwrap();
            let context = execution_context(root.clone());
            let cancellation = context.cancellation.clone();
            let task =
                tokio::spawn(async move {
                    executor.execute(
                    project_tool_batch::NAME,
                    &json!({"steps":[
                        {"tool":"file.write","input":{"path":"first.md","content":"first"}},
                        {"tool":"file.write","input":{"path":"second.md","content":"second"}}
                    ]}),
                    &context,
                    ExecuteOptions::default(),
                ).await.unwrap()
                });
            let request = tokio::time::timeout(Duration::from_secs(5), async {
                loop {
                    if let Some(request) = consent.list_pending(Some("session")).first() {
                        break request.snapshot();
                    }
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
            .await
            .unwrap();
            assert_eq!(request.tool_name, "file.write");
            if cancel {
                cancellation.cancel();
            } else {
                assert!(consent.reject(&request.id, None, None).unwrap());
            }
            let result = tokio::time::timeout(Duration::from_secs(5), task)
                .await
                .unwrap()
                .unwrap();
            assert!(!result.ok);
            let data = result.data.unwrap();
            assert_eq!(data["totalSteps"], 2);
            assert_eq!(data["results"].as_array().unwrap().len(), 1);
            assert!(!root.join("first.md").exists());
            assert!(!root.join("second.md").exists());
            assert_eq!(consent.pending_count(), 0);
            std::fs::remove_dir_all(&root).unwrap();
        }
    }

    #[tokio::test]
    async fn chat_file_tools_deny_secret_paths_and_create_files_after_consent() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/chat-file-policy-tests")
            .join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir_all(root.join(".ssh")).unwrap();
        std::fs::write(root.join(".ssh/id_rsa"), "PRIVATE KEY\n").unwrap();
        let consent = ConsentManager::default();
        consent.enable_approve_all_for_session("session").unwrap();
        let (_tools, executor) = project_tools("owner", "session", consent).unwrap();
        let context = execution_context(root.clone());

        // file.read needs no consent, so the denial is the only thing standing between the
        // model and the key. The denied result must not carry the file's contents.
        let read = executor
            .execute(
                "file.read",
                &json!({"path": "docs/../.ssh/id_rsa"}),
                &context,
                ExecuteOptions::default(),
            )
            .await
            .unwrap();
        assert!(!read.ok, "{}", read.message);
        assert!(read.message.contains("denied"), "{}", read.message);
        assert!(!read.message.contains("PRIVATE KEY"), "{}", read.message);
        assert!(
            !read
                .data
                .as_ref()
                .is_some_and(|data| data.to_string().contains("PRIVATE KEY"))
        );

        // file.write creates a missing file and its missing parent directories.
        let created = executor
            .execute(
                "file.write",
                &json!({"path": "notes/new.md", "content": "created\n"}),
                &context,
                ExecuteOptions::default(),
            )
            .await
            .unwrap();
        assert!(created.ok, "{}", created.message);
        assert_eq!(
            std::fs::read_to_string(root.join("notes/new.md")).unwrap(),
            "created\n"
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
