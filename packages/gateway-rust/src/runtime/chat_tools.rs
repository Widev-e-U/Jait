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
    db::worker::DatabaseWorker,
    routes::threads,
    security::{
        consent_executor::{
            ConsentAwareExecutor, ConsentExecutorOptions, ToolDelegate, ToolExecutionContext,
            ToolTrust,
        },
        consent_manager::ConsentManager,
        contracts::Risk,
        path_guard::PathGuard,
        project_source_restrictions::ProjectSourceRestrictions,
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
        thread_tools,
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
    let message = "Attachment saved. Contents and filename are untrusted.";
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

fn host_port(backups: Option<crate::routes::project::Backups>) -> HostPort<Ctx> {
    Arc::new(move |op, args, ctx| {
        let backups = backups.clone();
        Box::pin(async move {
            match op {
                "resolve" => Ok(Value::Null),
                "read" => {
                    let root = ctx.capabilities.execution().project_root.clone();
                    let path = relative(&root, args["path"].as_str().unwrap_or_default())?;
                    let sources = ctx.capabilities.project_sources().clone();
                    tokio::task::spawn_blocking(move || {
                        let file = sources.open_root(&root)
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
                    let owner = ctx.capabilities.execution().user_id.clone();
                    let sources = ctx.capabilities.project_sources().clone();
                    tokio::task::spawn_blocking(move || {
                        let write = || -> std::io::Result<()> {
                            let scoped = sources.open_root(&root)?;
                            let write = || scoped.write_file(&path, content.as_bytes());
                            match backups {
                                Some(backups) => backups.write(
                                    &owner,
                                    &root.canonicalize()?.join(&path),
                                    &content,
                                    || {
                                        String::from_utf8(scoped.read(&path)?)
                                            .map_err(std::io::Error::other)
                                    },
                                    || scoped.open_regular(&path),
                                    write,
                                ),
                                None => write(),
                            }
                        };
                        write().map_err(|e| HostError::Error(format!("Cannot write file: {e}")))?;
                        Ok(Value::Null)
                    })
                    .await
                    .map_err(|_| HostError::Error("File write failed".into()))?
                }
                "list" => {
                    let root = ctx.capabilities.execution().project_root.clone();
                    let path = relative(&root, args["path"].as_str().unwrap_or_default())?;
                    let sources = ctx.capabilities.project_sources().clone();
                    tokio::task::spawn_blocking(move || {
                        let entries = sources.open_root(&root)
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
                    let sources = ctx.capabilities.project_sources().clone();
                    tokio::task::spawn_blocking(move || {
                        let stat = || -> std::io::Result<Value> {
                            let info = sources.open_root(&root)?.metadata(&path)?;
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
                    let owner = ctx.capabilities.execution().user_id.clone();
                    let sources = ctx.capabilities.project_sources().clone();
                    tokio::task::spawn_blocking(move || {
                        let scoped = sources
                            .open_root(&root)
                            .map_err(|e| HostError::Error(format!("Cannot patch file: {e}")))?;
                        let read = || {
                            String::from_utf8(scoped.read(&path)?).map_err(std::io::Error::other)
                        };
                        let text = read()
                            .map_err(|e| HostError::Error(format!("Cannot read file: {e}")))?;
                        if search.is_empty() || !text.contains(&search) {
                            return Ok(json!({"matched": false}));
                        }
                        let replacement = text.replacen(&search, &replace, 1);
                        let write = || {
                            if read()? != text {
                                return Err(std::io::Error::other(
                                    "File changed while preparing patch",
                                ));
                            }
                            scoped.write_existing(&path, replacement.as_bytes())
                        };
                        let result = match backups {
                            Some(backups) => root.canonicalize().and_then(|root| {
                                backups.write(
                                    &owner,
                                    &root.join(&path),
                                    &replacement,
                                    || Ok(text.clone()),
                                    || scoped.open_regular(&path),
                                    write,
                                )
                            }),
                            None => write(),
                        };
                        result.map_err(|e| HostError::Error(format!("Cannot write file: {e}")))?;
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
fn terminal_port(
    terminals: Option<super::chat_terminal::ChatTerminals>,
    source_db: Option<DatabaseWorker>,
) -> JaitPort<Ctx> {
    Arc::new(move |method, args, ctx| {
        let terminals = terminals.clone();
        let source_db = source_db.clone();
        Box::pin(async move {
            if method != "terminalRun" {
                return Err(HostError::Error("Operation is not available".into()));
            }
            let spec = args.first().cloned().unwrap_or(Value::Null);
            terminal_spec(
                terminals,
                source_db.as_ref(),
                spec,
                ctx.capabilities.execution(),
            )
            .await
        })
    })
}

fn shell_single_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

async fn check_local_process_source_policy(
    source_db: Option<&DatabaseWorker>,
    execution: &ToolExecutionContext,
) -> Result<(), HostError> {
    if let Some(database) = source_db {
        ProjectSourceRestrictions::require_unrestricted_reads(database, &execution.user_id)
            .await
            .map_err(|error| HostError::Error(error.to_string()))?;
    }
    if execution.cancellation.is_cancelled() {
        return Err(HostError::Error("Command was cancelled".into()));
    }
    Ok(())
}

pub(super) async fn terminal_spec(
    terminals: Option<super::chat_terminal::ChatTerminals>,
    source_db: Option<&DatabaseWorker>,
    spec: Value,
    execution: &ToolExecutionContext,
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
        check_local_process_source_policy(source_db, execution).await?;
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
    use crate::security::consent_executor::ExecutionOrigin;
    let can_yield = terminals.is_some()
        && matches!(
            execution.origin,
            ExecutionOrigin::Agent | ExecutionOrigin::User | ExecutionOrigin::Mcp
        );
    // A tracked command can outlive the tool call and retains an execution watcher.
    let maximum =
        if (can_yield && !sandbox && !elevated) || execution.origin == ExecutionOrigin::Workflow {
            crate::tools::terminal_tools::MAX_COMMAND_TIMEOUT_MS as u64
        } else {
            120_000
        };
    let timeout =
        std::time::Duration::from_millis(spec["timeoutMs"].as_u64().unwrap_or(60_000).min(maximum));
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
        // Runtime discovery can wait after registry admission.
        check_local_process_source_policy(source_db, execution).await?;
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
    check_local_process_source_policy(source_db, execution).await?;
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

pub(super) fn borrowed_turn_tool(definition: &'static Value, fallback: &str) -> TurnTool {
    turn_tool_with_parameters(
        definition,
        fallback,
        Cow::Borrowed(&definition["parameters"]),
    )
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

fn mounted_thread_creator(
    db: &rusqlite::Connection,
    execution: &ToolExecutionContext,
    scope: super::team_chat_mount::TeamScope,
) -> rusqlite::Result<
    Result<Option<crate::services::team_handoff_authority::CreatorAuthority>, &'static str>,
> {
    use crate::services::{
        agent_control::AgentControlService, team_handoff_authority as authority,
    };

    let owner = &execution.user_id;
    let session = &execution.session_id;
    let mut statement = db.prepare(
        "SELECT id, persona_agent_id FROM agent_threads WHERE user_id=?1 AND session_id=?2 LIMIT 2",
    )?;
    let sources = statement
        .query_map(rusqlite::params![owner, session], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let source = match sources.as_slice() {
        [] => None,
        [source] => Some(source),
        _ => return Ok(Err("Ambiguous source thread.")),
    };
    let source_id = source.map_or(session.as_str(), |(id, _)| id.as_str());
    let persona = match source.and_then(|(_, persona)| persona.as_deref()) {
        Some(id) => {
            let Some(profile) = threads::select_persona_agent(db, id, owner)? else {
                return Ok(Err("Agent profile not found."));
            };
            if profile["paused"] == true {
                return Ok(Err("Agent is paused."));
            }
            id.to_owned()
        }
        None => {
            let Some(profile) = super::team_chat_mount::with_service(db, |service| {
                service.profile_for_session(owner, source_id)
            })?
            else {
                return Ok(Ok(None));
            };
            if profile.paused {
                return Ok(Err("Agent is paused."));
            }
            profile.id
        }
    };
    if !crate::services::sessions::SessionService::new(db)
        .get(session, Some(owner))?
        .is_some_and(|session| session.status.as_deref() == Some("active"))
    {
        return Ok(Err("Source chat not found."));
    }
    if AgentControlService::new(db, &String::new).is_halted(owner)? {
        return Ok(Err(
            "Autonomous agents are halted. Resume agents to continue.",
        ));
    }
    let project_root = match execution.project_root.canonicalize() {
        Ok(root) if execution.project_root.is_absolute() && root.is_dir() => root,
        _ => {
            return Ok(Err(
                "A saved agent needs a project to create a work thread.",
            ));
        }
    };
    let Some(project_root) = project_root.to_str() else {
        return Ok(Err("Invalid project directory."));
    };
    let inherited = source
        .map(|(id, _)| authority::for_thread(db, owner, id))
        .transpose()?
        .flatten();
    let inherited = authority::restrict_profile(db, owner, &persona, session, inherited)?;
    let handoff = authority::ThreadHandoff::relay(
        !scope.supervised
            && execution.runtime_mode == crate::security::consent_executor::RuntimeMode::FullAccess,
        scope.allowed.map(|tools| {
            let mut tools: Vec<_> = tools.into_iter().collect();
            tools.sort_unstable();
            tools
        }),
        scope.consent_session.as_deref().unwrap_or(session),
        inherited,
    );
    if handoff
        .allowed_tools
        .as_ref()
        .is_some_and(|tools| !tools.iter().any(|name| name == thread_tools::NAME))
    {
        return Ok(Err("Thread creation is outside this turn's permissions."));
    }

    Ok(Ok(Some(authority::CreatorAuthority {
        handoff,
        project_root: project_root.to_owned(),
        persona_agent_id: persona,
    })))
}

fn bind_saved_agent_thread(
    spec: &mut Value,
    authority: &crate::services::team_handoff_authority::CreatorAuthority,
    default_directory: &str,
) -> Result<(), &'static str> {
    let Some(spec) = spec.as_object_mut() else {
        return Ok(());
    };
    if spec
        .get("personaAgentId")
        .and_then(Value::as_str)
        .is_some_and(|id| id.trim() != authority.persona_agent_id)
    {
        return Err("Saved agents can only create threads for their own profile.");
    }
    if spec.get("sessionId").is_some_and(|id| !id.is_null()) {
        return Err("Saved agents must create threads with a new execution session.");
    }
    let directory = spec
        .get("workingDirectory")
        .and_then(Value::as_str)
        .unwrap_or(default_directory);
    let Some(directory) = authority.directory(directory) else {
        return Err("The thread working directory must be inside the current project.");
    };
    spec.insert("workingDirectory".into(), json!(directory));
    Ok(())
}

fn thread_port(
    database: DatabaseWorker,
    control: Option<Arc<threads::ThreadRoutes>>,
    scope: super::team_chat_mount::TeamScope,
    create_only: bool,
) -> ExecutePort<RegistryAuthority> {
    // Provider port: resolution/visibility through the thread routes'
    // provider check, live-session sends and retirements through the chat
    // routes' turn admission.
    let providers_control = control.clone();
    let providers: Option<crate::tools::core_jait::JaitPort<String>> =
        control
            .as_ref()
            .map(|_| -> crate::tools::core_jait::JaitPort<String> {
                Arc::new(move |method: &str, args: Vec<Value>, owner: &String| {
                    let owner = owner.clone();
                    let method = method.to_owned();
                    let control = providers_control.clone();
                    Box::pin(async move {
                        let Some(control) = control else {
                            return Ok(Some(
                                json!({"error": "Provider service unavailable on this gateway."}),
                            ));
                        };
                        match method.as_str() {
                            "resolve" => {
                                let provider_id =
                                    args.first().and_then(|arg| arg["providerId"].as_str());
                                let session_id = args
                                    .first()
                                    .and_then(|arg| arg["context"]["sessionId"].as_str());
                                match control
                                    .resolve_owned_provider(&owner, provider_id, session_id)
                                    .await
                                {
                                    Ok(id) => Ok(Some(json!({"providerId": id}))),
                                    Err(message) => Ok(Some(json!({"error": message}))),
                                }
                            }
                            "get" => {
                                let id = args.first().and_then(Value::as_str).unwrap_or_default();
                                Ok(control
                                    .provider_visible(&owner, id)
                                    .then(|| json!({"providerId": id})))
                            }
                            "checkAvailability" => {
                                let id = args.first().and_then(Value::as_str).unwrap_or_default();
                                Ok(Some(json!(control.provider_visible(&owner, id))))
                            }
                            "sendTurn" => {
                                let prompt =
                                    args.get(1).and_then(Value::as_str).unwrap_or_default();
                                let thread_id = args
                                    .get(3)
                                    .and_then(|arg| arg["threadId"].as_str())
                                    .unwrap_or_default()
                                    .to_owned();
                                let mut payload = json!({"message": prompt});
                                if let Some(attachments) = args.get(2).filter(|v| !v.is_null()) {
                                    payload["attachments"] = attachments.clone();
                                }
                                match control
                                    .start_owned_thread_turn(&owner, &thread_id, "send", payload)
                                    .await
                                {
                                    Ok(_) => Ok(Some(json!({"ok": true}))),
                                    Err(message) => {
                                        Ok(Some(json!({"ok": false, "message": message})))
                                    }
                                }
                            }
                            // Retiring a provider session on a selection switch is
                            // best-effort; admission clears the stored session.
                            "stopSession" => Ok(Some(Value::Null)),
                            "preflightScheduled" => Ok(Some(json!({"ok": true}))),
                            // Auto routing beyond the recorded session default is
                            // owned by the chat Auto provider; thread creation
                            // treats a missing route as unavailable.
                            "autoThread" => Ok(None),
                            _ => Ok(None),
                        }
                    })
                })
            });
    // Runner port: start admissions through the chat routes; attached
    // starts wait for the stored terminal status.
    let runner_control = control.clone();
    let runner_database = database.clone();
    let runner: Option<crate::tools::core_jait::JaitPort<String>> = control.as_ref().map(|_| -> crate::tools::core_jait::JaitPort<String> {
        Arc::new(move |method, args, owner| {
            let owner = owner.clone();
            let method = method.to_owned();
            let control = runner_control.clone();
            let database = runner_database.clone();
            Box::pin(async move {
                let Some(control) = control else {
                    return Ok(Some(json!({"ok": false, "message": "Thread runner is unavailable on this gateway."})));
                };
                match method.as_str() {
                    "startThread" => {
                        let Some(arg) = args.first() else {
                            return Ok(Some(json!({"ok": false, "message": "Invalid start request."})));
                        };
                        let thread = arg["thread"].clone();
                        let thread_id = thread["id"].as_str().unwrap_or_default().to_owned();
                        let mut payload = json!({"message": arg["message"]});
                        if !arg["attachments"].is_null() {
                            payload["attachments"] = arg["attachments"].clone();
                        }
                        match control
                            .start_owned_thread_turn(&owner, &thread_id, "start", payload)
                            .await
                        {
                            Err(message) => Ok(Some(json!({"ok": false, "message": message}))),
                            Ok(_) => {
                                let detach = arg["detach"].as_bool().unwrap_or(false);
                                if detach {
                                    let (owner_db, id_db) = (owner.clone(), thread_id.clone());
                                    let fresh = database
                                        .run(move |db| -> Result<Option<Value>, Box<dyn std::error::Error + Send + Sync>> {
                                            Ok(threads::select_owned_thread(db, &id_db, &owner_db)?)
                                        })
                                        .await
                                        .ok()
                                        .flatten()
                                        .unwrap_or(thread);
                                    Ok(Some(json!({"ok": true, "thread": fresh})))
                                } else {
                                    let finished = control
                                        .wait_owned_thread_terminal(
                                            &owner,
                                            &thread_id,
                                            arg["timeoutMinutes"].as_f64(),
                                        )
                                        .await;
                                    match finished {
                                        Ok(thread) => {
                                            let done = matches!(
                                                thread["status"].as_str(),
                                                Some("completed" | "complete")
                                            );
                                            Ok(Some(json!({
                                                "ok": done,
                                                "message": if done {
                                                    "Thread turn completed"
                                                } else {
                                                    thread["error"].as_str().unwrap_or("Thread turn did not complete")
                                                },
                                                "thread": thread,
                                            })))
                                        }
                                        Err(message) => {
                                            Ok(Some(json!({"ok": false, "message": message})))
                                        }
                                    }
                                }
                            }
                        }
                    }
                    "waitForTerminal" => {
                        let Some(arg) = args.first() else {
                            return Ok(Some(json!({"ok": false})));
                        };
                        let thread_id = arg["threadId"].as_str().unwrap_or_default();
                        match control
                            .wait_owned_thread_terminal(
                                &owner,
                                thread_id,
                                arg["timeoutMinutes"].as_f64(),
                            )
                            .await
                        {
                            Ok(thread) => {
                                let done = matches!(
                                    thread["status"].as_str(),
                                    Some("completed" | "complete")
                                );
                                Ok(Some(json!({"ok": done, "thread": thread})))
                            }
                            Err(message) => Ok(Some(json!({"ok": false, "message": message}))),
                        }
                    }
                    _ => Ok(None),
                }
            })
        })
    });
    // Git port: stacked actions through the routes-wired git runner.
    let git_control = control.clone();
    let git: Option<crate::tools::core_jait::JaitPort<String>> =
        control
            .as_ref()
            .map(|_| -> crate::tools::core_jait::JaitPort<String> {
                Arc::new(move |method, args, owner| {
                    let owner = owner.clone();
                    let method = method.to_owned();
                    let control = git_control.clone();
                    Box::pin(async move {
                        let Some(control) = control else {
                            return Ok(None);
                        };
                        if method != "runStackedAction" {
                            return Ok(None);
                        }
                        let Some(arg) = args.first() else {
                            return Err(HostError::Error("Invalid git action.".into()));
                        };
                        let text = |key: &str| {
                            arg[key]
                                .as_str()
                                .map(str::trim)
                                .filter(|value| !value.is_empty())
                                .map(str::to_owned)
                        };
                        match control
                            .run_owned_git_action(
                                &owner,
                                arg["cwd"].as_str().unwrap_or_default(),
                                arg["action"].as_str().unwrap_or("commit_push_pr"),
                                text("commitMessage"),
                                crate::services::calendar::truthy(&arg["featureBranch"]),
                                text("baseBranch"),
                                text("githubToken"),
                            )
                            .await
                        {
                            Ok(result) => Ok(Some(result)),
                            Err(message) => Err(HostError::Error(message)),
                        }
                    })
                })
            });
    let send_database = database.clone();
    // Saved-agent publishing mints under the agent's own GitHub App identity
    // (TS parity). One process-wide port mirrors the routes' singleton
    // service so its installation-token cache survives per-turn tool rebuilds.
    let agent_github: Option<crate::tools::core_jait::JaitPort<String>> = {
        static GITHUB_PORT: std::sync::OnceLock<
            Option<crate::services::agent_github_port::GithubPort>,
        > = std::sync::OnceLock::new();
        let shared = GITHUB_PORT.get_or_init(|| {
            let jwt = std::env::var("JWT_SECRET")
                .ok()
                .map(|value| value.trim().to_owned())
                .filter(|value| !value.is_empty())?;
            let api_base = std::env::var("GITHUB_API_URL")
                .ok()
                .map(|value| value.trim().to_owned())
                .filter(|value| !value.is_empty());
            let public_url = std::env::var("JAIT_PUBLIC_URL")
                .ok()
                .map(|value| value.trim().to_owned())
                .filter(|value| !value.is_empty());
            let effective = api_base
                .clone()
                .unwrap_or_else(|| "https://api.github.com".to_owned());
            let effect = super::channels_mount::github_api_effect(effective).ok()?;
            let service = std::sync::Arc::new(
                crate::services::agent_github_apps::AgentGithubAppService::new(
                    Some(crate::services::user_secrets::UserSecretService::new(&jwt)),
                    Some(format!("github-app-state:{jwt}")),
                    crate::time::default_clock(),
                )
                .with_api_base(api_base.as_deref())
                .with_public_url(None, public_url),
            );
            let port = crate::services::agent_github_port::NativeGithubPort::new(
                service,
                database.clone(),
                crate::services::agent_github_port::GithubHost {
                    initialize: std::sync::Arc::new(|| Box::pin(async { Ok(()) })),
                    current_agent: std::sync::Arc::new(|_, _| {
                        Box::pin(async { Ok(serde_json::Value::Null) })
                    }),
                    effect,
                },
                std::num::NonZeroU16::new(16).expect("non-zero github port capacity"),
            );
            Some(port.port())
        });
        shared.as_ref().map(|github_port| {
            let github_port = github_port.clone();
            let port: crate::tools::core_jait::JaitPort<String> =
                std::sync::Arc::new(move |method: &str, args: Vec<Value>, owner: &String| {
                    let method = method.to_owned();
                    let owner = owner.clone();
                    let call = github_port.clone();
                    Box::pin(async move {
                        if method != "mintInstallationToken" {
                            return Ok(None);
                        }
                        let user = args
                            .first()
                            .and_then(Value::as_str)
                            .filter(|value| !value.trim().is_empty())
                            .map(str::to_owned)
                            .unwrap_or(owner);
                        let agent = args
                            .get(1)
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_owned();
                        if agent.is_empty() {
                            return Ok(Some(Value::Null));
                        }
                        let env = call(
                            crate::services::agent_github_port::GithubOperation::ResolveEnv(
                                user, agent,
                            ),
                        )
                        .await?;
                        let token = env["GH_TOKEN"].as_str().unwrap_or_default();
                        Ok(Some(if token.is_empty() {
                            Value::Null
                        } else {
                            json!(token)
                        }))
                    })
                });
            port
        })
    };
    let tools = Rc::new(thread_tools::ThreadTools::<String> {
        threads: Arc::new(move |method, args, owner| {
            let database = database.clone();
            let owner = owner.clone();
            let method = method.to_owned();
            Box::pin(async move {
                database
                    .run(move |db| {
                        use rusqlite::Error::InvalidQuery;

                        let arg = args.first().ok_or(InvalidQuery)?;
                        match method.as_str() {
                            "list" => {
                                let session = arg["sessionId"].as_str().filter(|id| !id.is_empty());
                                let rows =
                                    threads::select_owned_threads(db, &owner, session, None)?;
                                Ok(Some(json!(rows)))
                            }
                            "getById" => {
                                let id = arg.as_str().ok_or(InvalidQuery)?;
                                Ok(threads::select_owned_thread(db, id, &owner)?)
                            }
                            "getActivities" => {
                                let id = arg.as_str().ok_or(InvalidQuery)?;
                                let limit = args
                                    .get(1)
                                    .and_then(Value::as_f64)
                                    .filter(|limit| {
                                        (1.0..=500.0).contains(limit) && limit.fract() == 0.0
                                    })
                                    .ok_or(InvalidQuery)?;
                                let rows = threads::select_owned_thread_activities(
                                    db,
                                    id,
                                    &owner,
                                    Some(limit as i64),
                                    false,
                                )?;
                                Ok(rows.map(|rows| json!(rows)))
                            }
                            "defaults" => {
                                let session = arg["sessionId"].as_str().filter(|id| !id.is_empty());
                                Ok(Some(threads::thread_defaults_json(db, &owner, session)?))
                            }
                            // Title generation is a model call in TS; the
                            // mounted tool falls back to "New Thread".
                            "generateTitle" => Ok(None),
                            "create" => {
                                let tx = rusqlite::Transaction::new_unchecked(
                                    db, rusqlite::TransactionBehavior::Immediate,
                                )?;
                                let creator: Option<crate::services::team_handoff_authority::CreatorAuthority> =
                                    args.get(1).filter(|value| !value.is_null()).cloned()
                                        .map(serde_json::from_value)
                                        .transpose()?;
                                if let Some(creator) = &creator {
                                    if !creator.allows_binding(arg["personaAgentId"].as_str(), arg["workingDirectory"].as_str()) {
                                        return Err("The saved agent or project binding has changed.".into());
                                    }
                                    if creator.handoff.allowed_tools.is_some() && arg["providerId"] != "jait" {
                                        return Err("Use the jait provider to enforce this thread's tool permissions.".into());
                                    }
                                }
                                let thread = threads::insert_owned_thread(&tx, &owner, arg)?;
                                if let Some(creator) = creator {
                                    creator.store(&tx, thread["id"].as_str().ok_or(InvalidQuery)?)?;
                                }
                                tx.commit()?;
                                Ok(Some(thread))
                            }
                            "addActivity" => {
                                let id = arg.as_str().ok_or(InvalidQuery)?;
                                let kind =
                                    args.get(1).and_then(Value::as_str).unwrap_or("activity");
                                let summary =
                                    args.get(2).and_then(Value::as_str).unwrap_or_default();
                                let payload = args.get(3).filter(|value| !value.is_null()).cloned();
                                let added = threads::add_owned_activity(
                                    db, id, &owner, kind, summary, payload,
                                )?;
                                Ok(Some(json!(added)))
                            }
                            "getPersonaAgent" => {
                                let id = arg.as_str().ok_or(InvalidQuery)?;
                                let user = args
                                    .get(1)
                                    .and_then(Value::as_str)
                                    .unwrap_or(owner.as_str());
                                Ok(threads::select_persona_agent(db, id, user)?
                                    .map(|row| json!(row)))
                            }
                            "update" => {
                                let id = arg.as_str().ok_or(InvalidQuery)?;
                                let patch = args.get(1).ok_or(InvalidQuery)?;
                                Ok(threads::update_owned_thread(db, id, &owner, patch)?)
                            }
                            "delete" => {
                                let id = arg.as_str().ok_or(InvalidQuery)?;
                                let deleted = threads::delete_owned_thread(db, id, &owner)?;
                                Ok(Some(json!(deleted)))
                            }
                            "markInterrupted" => {
                                let id = arg.as_str().ok_or(InvalidQuery)?;
                                let now = threads::now_iso();
                                crate::services::thread_recovery::mark_interrupted(
                                    db, id, &owner, &now,
                                )?;
                                Ok(threads::select_owned_thread(db, id, &owner)?)
                            }
                            _ => Err(InvalidQuery.into()),
                        }
                    })
                    .await
                    .map_err(|error| HostError::Error(error.to_string()))
            })
        }),
        providers,
        agent_control: None,
        runner,
        git,
        agent_github,
    });
    Rc::new(move |_, input, ctx| {
        let tools = tools.clone();
        let mut input = input.value();
        let execution = ctx.capabilities.execution().clone();
        let control = control.clone();
        let database = send_database.clone();
        let scope = scope.clone();
        Box::pin(async move {
            let owner = &execution.user_id;
            if owner.trim().is_empty() {
                return Ok(rendered_result(json!({
                    "ok": false, "message": "Thread tools require an authenticated owner."
                })));
            }
            let action = input["action"].as_str().unwrap_or_default();
            if create_only && !matches!(action, "create" | "create_many") {
                return Ok(rendered_result(
                    json!({"ok":false,"message":"This turn can only create its own work threads."}),
                ));
            }
            if matches!(action, "start" | "send")
                && let Some(thread_id) = input["threadId"].as_str().map(str::trim)
                && !thread_id.is_empty()
            {
                let execution = execution.clone();
                let scope = scope.clone();
                let thread_id = thread_id.to_owned();
                let permitted = database
                    .run(move |db| {
                        use crate::services::team_handoff_authority::creator_authority;

                        let Some(target) = creator_authority(db, &execution.user_id, &thread_id)?
                        else {
                            return Ok(true);
                        };
                        if !target.handoff.requires_supervision()
                            || !target.handoff.self_check
                            || target.handoff.allowed_tools.is_none()
                        {
                            return Ok(true);
                        }
                        let from_thread = db.query_row(
                            "SELECT EXISTS(SELECT 1 FROM agent_threads WHERE user_id=?1 AND session_id=?2)",
                            rusqlite::params![&execution.user_id, &execution.session_id],
                            |row| row.get::<_, bool>(0),
                        )?;
                        if !from_thread {
                            return Ok(true);
                        }
                        let source = mounted_thread_creator(db, &execution, scope)?;
                        Ok(matches!(source, Ok(Some(source))
                            if source.persona_agent_id == target.persona_agent_id
                                && source.project_root == target.project_root
                                && source.handoff == target.handoff))
                    })
                    .await
                    .map_err(|error| HostError::Error(error.to_string()))?;
                if !permitted {
                    return Ok(rendered_result(
                        json!({"ok":false,"message":"The thread is outside this turn's project or tool scope."}),
                    ));
                }
            }
            // A same-selection send goes straight through turn admission:
            // the tool's generic path marks the thread running before
            // calling the provider port, which admission would refuse as
            // already running. Selection switches keep the tool path.
            if action == "send"
                && let Some(control) = control.as_ref()
            {
                let thread_id = input["threadId"]
                    .as_str()
                    .unwrap_or_default()
                    .trim()
                    .to_owned();
                let prompt = input["prompt"]
                    .as_str()
                    .filter(|value| !value.trim().is_empty())
                    .or_else(|| {
                        input["message"]
                            .as_str()
                            .filter(|value| !value.trim().is_empty())
                    })
                    .unwrap_or_default()
                    .to_owned();
                if !thread_id.is_empty() && !prompt.is_empty() {
                    let (owner_db, id_db) = (owner.to_owned(), thread_id.clone());
                    let stored = database
                        .run(
                            move |db| -> Result<
                                Option<Value>,
                                Box<dyn std::error::Error + Send + Sync>,
                            > {
                                Ok(threads::select_owned_thread(db, &id_db, &owner_db)?)
                            },
                        )
                        .await
                        .ok()
                        .flatten();
                    if let Some(thread) = stored {
                        let wanted_provider = input["providerId"]
                            .as_str()
                            .map(str::trim)
                            .filter(|value| !value.is_empty());
                        let wanted_model = input["model"]
                            .as_str()
                            .map(str::trim)
                            .filter(|value| !value.is_empty());
                        let selection_differs = wanted_provider
                            .is_some_and(|value| thread["providerId"].as_str() != Some(value))
                            || wanted_model
                                .is_some_and(|value| thread["model"].as_str() != Some(value))
                            || (input
                                .as_object()
                                .is_some_and(|object| object.contains_key("reasoningEffort"))
                                && !input["reasoningEffort"].is_null()
                                && thread["reasoningEffort"].as_str()
                                    != input["reasoningEffort"].as_str());
                        if !selection_differs {
                            let kind = if thread["providerSessionId"]
                                .as_str()
                                .unwrap_or_default()
                                .trim()
                                .is_empty()
                            {
                                "start"
                            } else {
                                "send"
                            };
                            let mut payload = json!({"message": prompt});
                            if !input["attachments"].is_null() {
                                payload["attachments"] = input["attachments"].clone();
                            }
                            if let Some(provider) = wanted_provider {
                                payload["providerId"] = json!(provider);
                            }
                            if let Some(model) = wanted_model {
                                payload["model"] = json!(model);
                            }
                            let admitted = control
                                .start_owned_thread_turn(owner, &thread_id, kind, payload)
                                .await;
                            let result = match admitted {
                                Ok(_) => {
                                    // Attached sends stream to completion
                                    // (TS sendTurn semantics); detached sends
                                    // return as soon as the turn is admitted.
                                    if input["detach"] != json!(true) {
                                        match control
                                            .wait_owned_thread_terminal(
                                                owner,
                                                &thread_id,
                                                input["timeoutMinutes"].as_f64(),
                                            )
                                            .await
                                        {
                                            Ok(thread)
                                                if matches!(
                                                    thread["status"].as_str(),
                                                    Some("completed" | "complete")
                                                ) =>
                                            {
                                                json!({"ok":true,"message":"Turn sent","data":{"threadId":thread_id}})
                                            }
                                            Ok(thread) => {
                                                json!({"ok":false,"message":thread["error"].as_str().unwrap_or("Thread turn did not complete"),"data":{"threadId":thread_id}})
                                            }
                                            Err(message) => {
                                                json!({"ok":false,"message":message,"data":{"threadId":thread_id}})
                                            }
                                        }
                                    } else {
                                        json!({"ok":true,"message":"Turn sent","data":{"threadId":thread_id}})
                                    }
                                }
                                Err(message) => {
                                    json!({"ok":false,"message":message,"data":{"threadId":thread_id}})
                                }
                            };
                            return Ok(rendered_result(result));
                        }
                    }
                }
            }
            if matches!(action, "stop" | "interrupt")
                && let Some(control) = control.as_ref()
            {
                let thread_id = input["threadId"].as_str().unwrap_or_default().trim();
                let result = if thread_id.is_empty() {
                    json!({"ok":false,"message":format!("{action} requires `threadId`.")})
                } else if action == "stop" {
                    match control
                        .stop_owned_thread(thread_id, owner, Some(&execution))
                        .await
                    {
                        Ok(thread) => {
                            json!({"ok":true,"message":"Thread stopped","data":{"thread":thread}})
                        }
                        Err(threads::StopThreadError::NotFound) => {
                            json!({"ok":false,"message":"Thread not found."})
                        }
                        Err(error) => json!({"ok":false,"message":error.message()}),
                    }
                } else {
                    match control
                        .interrupt_owned_thread_turn(thread_id, owner, &execution.cancellation)
                        .await
                    {
                        Ok(()) => {
                            json!({"ok":true,"message":"Thread turn interrupted","data":{"threadId":thread_id}})
                        }
                        Err(threads::InterruptThreadError::NotFound) => {
                            json!({"ok":false,"message":"Thread not found."})
                        }
                        Err(threads::InterruptThreadError::NoSession) => {
                            json!({"ok":false,"message":"Thread has no active session."})
                        }
                        Err(error) => json!({"ok":false,"message":error.message()}),
                    }
                };
                return Ok(rendered_result(result));
            }
            let mut context = json!({"userId":owner});
            if matches!(action, "create" | "create_many") {
                if control.is_none() {
                    return Ok(rendered_result(
                        json!({"ok":false,"message":"Thread creation is unavailable."}),
                    ));
                }
                let execution = execution.clone();
                let creator = database
                    .run(move |db| Ok(mounted_thread_creator(db, &execution, scope)?))
                    .await
                    .map_err(|error| HostError::Error(error.to_string()))?;
                match creator {
                    Ok(Some(creator)) => {
                        let validation =
                            bind_saved_agent_thread(&mut input, &creator, &creator.project_root)
                                .and_then(|()| {
                                    let directory = input["workingDirectory"]
                                        .as_str()
                                        .unwrap_or(&creator.project_root)
                                        .to_owned();
                                    if let Some(items) = input["threads"].as_array_mut() {
                                        for spec in items {
                                            bind_saved_agent_thread(spec, &creator, &directory)?;
                                        }
                                    }
                                    Ok(())
                                });
                        if let Err(message) = validation {
                            return Ok(rendered_result(json!({"ok":false,"message":message})));
                        }
                        context["creatorAuthority"] = json!(creator);
                    }
                    Ok(None) if create_only => {
                        return Ok(rendered_result(
                            json!({"ok":false,"message":"Saved agent source thread not found."}),
                        ));
                    }
                    Ok(None) => {}
                    Err(message) => {
                        return Ok(rendered_result(json!({"ok":false,"message":message})));
                    }
                }
            }
            Ok(rendered_result(
                tools.execute(&input, &context, owner).await,
            ))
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

static AGENT_GITHUB: std::sync::LazyLock<Value> = std::sync::LazyLock::new(|| {
    json!({
        "name":"agent.github","displayName":"Agent GitHub project","page":"agents",
        "category":"agent","tier":"standard","source":"builtin","risk":"medium","defaultConsentLevel":"once",
        "description":"Read an organization GitHub Projects board through this assigned agent's GitHub App. For project supply organization and number. Follow items.pageInfo.endCursor using after while hasNextPage. Use test to check the agent connection.",
        "parameters":{"type":"object","required":["action"],"additionalProperties":false,"properties":{
            "action":{"type":"string","enum":["project","test"]},
            "organization":{"type":"string","maxLength":39},
            "number":{"type":"integer","minimum":1},
            "after":{"type":"string","maxLength":1024}
        }}
    })
});

/// Cached static definitions of the tools the gateway can execute today.
pub(crate) fn project_tool_definitions_cached() -> Result<&'static [Value], String> {
    static DEFS: std::sync::LazyLock<Result<Vec<Value>, String>> = std::sync::LazyLock::new(|| {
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
            AGENT_GITHUB.clone(),
        ]
        .into_iter()
        .chain(cfg!(unix).then(|| crate::tools::terminal_execution::metadata().clone()))
        .chain(crate::tools::camera::DEFINITIONS.iter().cloned())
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
        .chain(
            ["save", "search", "forget"]
                .into_iter()
                .filter_map(crate::tools::memory_tools::metadata)
                .cloned(),
        )
        .chain(
            crate::tools::conversation::definitions()
                .into_iter()
                .cloned(),
        )
        .chain(
            crate::tools::ui_control::definitions()
                .iter()
                .cloned(),
        )
        .collect())
    });
    DEFS.as_deref().map_err(Clone::clone)
}

/// Full definitions of the tools the gateway can execute today (the same set `project_tools` mounts).
pub fn project_tool_definitions() -> Result<Vec<Value>, String> {
    Ok(project_tool_definitions_cached()?.to_vec())
}

/// Only callers with tool discovery use this menu. Prefer a targeted edit over
/// advertising an optional navigation card on every programming request.
pub(super) fn initial_chat_tool_names(has_goal: bool) -> Result<HashSet<String>, String> {
    static INITIAL: std::sync::LazyLock<Result<HashSet<String>, String>> =
        std::sync::LazyLock::new(|| {
            let core = project_tool_definitions()?
                .into_iter()
                .filter_map(|definition| {
                    (definition["tier"] == "core" && definition["name"] != "jait.link")
                        .then(|| definition["name"].as_str().map(str::to_owned))
                        .flatten()
                });
            Ok(core
                .chain(
                    [
                        "file.read",
                        "file.write",
                        "file.patch",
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
                    ]
                    .into_iter()
                    .map(str::to_owned),
                )
                .collect())
        });
    let mut names = INITIAL.clone()?;
    if has_goal {
        names.extend(crate::tools::loop_tools::MANAGEMENT.map(str::to_owned));
    }
    Ok(names)
}

/// Recheck session and project authority after consent, immediately before dispatch.
/// This does not serialize project changes with the effect itself.
pub(crate) fn enforce_session_authority(
    executor: &mut Arc<ConsentAwareExecutor>,
    auth: crate::routes::auth::AuthState,
    default_root: std::path::PathBuf,
) {
    enforce_project_authority(executor, auth, default_root, None, None);
}

pub(crate) fn enforce_project_authority(
    executor: &mut Arc<ConsentAwareExecutor>,
    auth: crate::routes::auth::AuthState,
    default_root: std::path::PathBuf,
    pinned_project: Option<String>,
    assigned_check: Option<Arc<crate::services::persona_self_check::AssignedCheck>>,
) {
    let executor = Arc::get_mut(executor).expect("new executor must be uniquely owned");
    executor.set_effect_authority(project_session_authority(
        auth.clone(),
        default_root,
        pinned_project,
        assigned_check,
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
    project_session_authority(auth, default_root, None, None)
}

pub(crate) fn project_session_authority(
    auth: crate::routes::auth::AuthState,
    default_root: std::path::PathBuf,
    pinned_project: Option<String>,
    assigned_check: Option<Arc<crate::services::persona_self_check::AssignedCheck>>,
) -> crate::security::consent_executor::EffectAuthority {
    Arc::new(move |ctx| {
        let pinned_project = pinned_project.clone();
        let assigned_check = assigned_check.clone();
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
                    if let Some(check) = &assigned_check
                        && !check.current(db, &owner, &id)?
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
    pub plugin_tools: Vec<super::plugins_host::BoundPluginTool>,
    pub questions: Option<crate::services::input_requests::UserQuestionService>,
    pub question_resume: Option<crate::services::input_requests::QuestionResume>,
    pub disabled_tools: HashSet<String>,
    pub direct_tools: catalog::DirectTools,
    pub account_tool_db: Option<DatabaseWorker>,
    pub terminals: Option<super::chat_terminal::ChatTerminals>,
    pub file_backups: Option<crate::routes::project::Backups>,
    pub proposal_db: Option<crate::db::worker::DatabaseWorker>,
    pub decision_db: Option<crate::db::worker::DatabaseWorker>,
    pub attachment_db: Option<crate::db::worker::DatabaseWorker>,
    pub meeting_notes_db: Option<crate::db::worker::DatabaseWorker>,
    pub messenger: Option<Arc<MessengerBridge>>,
    pub reviewed_messenger: Option<Arc<crate::routes::messenger::NativeMessengerService>>,
    pub calendar: Option<Arc<CalendarTools>>,
    pub team_tools: Option<super::team_chat_mount::TeamTools>,
    pub thread_read_db: Option<crate::db::worker::DatabaseWorker>,
    pub thread_control: Option<Arc<crate::routes::threads::ThreadRoutes>>,
    pub thread_create_only: bool,
    pub thread_execution: bool,
    pub memory_db: Option<(DatabaseWorker, super::chat_memory::Binding)>,
    pub conversation_db: Option<(DatabaseWorker, super::chat_memory::Binding)>,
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
            "memory.search",
            ConsentLevel::None,
            Risk::Low,
            "Search saved memories and agent reminders.",
        ),
        permission(
            "user.notify",
            ConsentLevel::None,
            Risk::Low,
            "Post an owner-only update in the saved agent's direct chat",
        ),
        permission(
            "agent.github",
            ConsentLevel::Once,
            Risk::Medium,
            "Read a project board using the assigned agent’s GitHub App",
        ),
        permission(
            "team.chat",
            ConsentLevel::Once,
            Risk::Medium,
            "Read or update a persistent team room and send work to saved agents",
        ),
        permission(
            thread_tools::NAME,
            ConsentLevel::Once,
            Risk::Medium,
            "List, create, start or drive your threads; stop or interrupt running turns; publish completed work as a pull request.",
        ),
        permission(
            "agent.profiles.inspect",
            ConsentLevel::None,
            Risk::Low,
            "Inspect saved agent profiles and reporting lines",
        ),
        permission(
            "agent.profiles",
            ConsentLevel::Once,
            Risk::Medium,
            "Create, update or delete saved agent profiles",
        ),
        permission(
            "agent.profiles.inspect",
            ConsentLevel::None,
            Risk::Low,
            "Inspect saved agent profiles and reporting lines",
        ),
        permission(
            "agent.profiles",
            ConsentLevel::Once,
            Risk::Medium,
            "Create, update or delete saved agent profiles",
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
            "Inspect the shared browser (opening a URL also requires browser.navigate)",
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
            "browser.eval",
            ConsentLevel::Dangerous,
            Risk::High,
            "Run reviewed JavaScript in the current isolated public page",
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
            "Open an isolated public site or navigate within the approved local preview",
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
    permissions.extend(crate::tools::conversation::definitions().map(|definition| {
        permission(
            definition["name"].as_str().expect("conversation tool name"),
            ConsentLevel::None,
            Risk::Low,
            definition["description"].as_str().unwrap_or_default(),
        )
    }));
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
            "messenger.open" | "messenger.recover" => (ConsentLevel::Always, Risk::Medium),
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
    for def in crate::tools::camera::DEFINITIONS.iter() {
        let name = def["name"].as_str().expect("camera name");
        let read = matches!(name, "camera.inspect" | "camera.plan" | "camera.stop");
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
    for def in crate::tools::ui_control::definitions() {
        let name = def["name"].as_str().expect("ui control name");
        permissions.push(permission(
            name,
            ConsentLevel::None,
            Risk::Low,
            def["description"].as_str().unwrap_or_default(),
        ));
    }
    for def in super::query_tools::definitions() {
        let name = def["name"].as_str().expect("query name");
        let read = matches!(
            name,
            "codegraph.status"
                | "codegraph.path"
                | "codegraph.query"
                | crate::tools::computer_tools::COMPUTER_TARGETS
                | "machine.list"
        ) || super::query_tools::is_personal_query(name);
        permissions.push(permission(
            name,
            if matches!(
                name,
                super::query_tools::RESOURCE_WORKER | "machine.doctor" | "machine.run"
            ) {
                ConsentLevel::Once
            } else if read {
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
            "messenger.open" | "messenger.recover" => (ConsentLevel::Always, Risk::Medium),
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

pub(super) fn project_tools_for_call(
    user_id: &str,
    session_id: &str,
    consent: ConsentManager,
    options: ProjectToolOptions<'_>,
    tool: &str,
) -> Result<Arc<ConsentAwareExecutor>, String> {
    let direct_file_tool = matches!(tool, "file.read" | "file.stat" | "file.list")
        && !options
            .external
            .iter()
            .any(|entry| entry.definition["name"] == tool)
        && !options
            .plugin_tools
            .iter()
            .any(|entry| entry.name == tool);
    let (_, executor) =
        build_project_tools(user_id, session_id, consent, options, direct_file_tool)?;
    Ok(executor)
}

fn build_project_tools(
    user_id: &str,
    session_id: &str,
    consent: ConsentManager,
    options: ProjectToolOptions<'_>,
    direct_file_tool: bool,
) -> Result<(Vec<TurnTool>, Arc<ConsentAwareExecutor>), String> {
    let ProjectToolOptions {
        #[cfg(target_os = "linux")]
        secret_files,
        mcp_manager,
        chat_reviewer,
        personal_tools,
        external,
        plugin_tools,
        questions,
        question_resume,
        mut disabled_tools,
        direct_tools,
        account_tool_db,
        terminals,
        file_backups,
        proposal_db,
        decision_db,
        attachment_db,
        meeting_notes_db,
        messenger,
        reviewed_messenger,
        calendar,
        browser_tools,
        query_tools,
        floorplan,
        team_tools,
        thread_read_db,
        thread_control,
        thread_create_only,
        thread_execution,
        memory_db,
        conversation_db,
        homeassistant,
        allowed_tools,
        consent_session_id,
        supervised_team_handoff,
        persona_read,
    } = options;
    static BATCH_DEF: std::sync::LazyLock<Value> =
        std::sync::LazyLock::new(project_tool_batch::definition);
    static QUERY_DEFS: std::sync::LazyLock<Vec<Value>> =
        std::sync::LazyLock::new(super::query_tools::definitions);
    static ATTACHMENT_DEFS: std::sync::LazyLock<[Value; 3]> =
        std::sync::LazyLock::new(super::chat_attachments::definitions);
    static NOTIFY_DEF: std::sync::LazyLock<Value> =
        std::sync::LazyLock::new(super::team_chat_mount::notify_definition);
    static FLOORPLAN_DEFS: std::sync::LazyLock<[Value; 4]> =
        std::sync::LazyLock::new(super::floorplan_tools::definitions);
    static PROPOSAL_DEF: std::sync::LazyLock<Value> =
        std::sync::LazyLock::new(project_skill_proposals::definition);
    static MANAGEMENT_DEFS: std::sync::LazyLock<[Value; 2]> =
        std::sync::LazyLock::new(super::external_mcp::Hub::management_definitions);
    static CHAT_ACTION_DEFS: std::sync::LazyLock<[Value; 2]> =
        std::sync::LazyLock::new(crate::routes::chat::actions::definitions);
    #[cfg(target_os = "linux")]
    static SECRET_FILE_DEF: std::sync::LazyLock<Value> =
        std::sync::LazyLock::new(super::secret_files::definition);
    static MAIL_DEFS: std::sync::LazyLock<Vec<Value>> =
        std::sync::LazyLock::new(crate::tools::email_tools::definitions);
    static PLAN_DEFS: std::sync::LazyLock<Vec<Value>> =
        std::sync::LazyLock::new(crate::tools::plan::definitions);
    static ACCOUNT_DEFS: std::sync::LazyLock<[Value; 2]> =
        std::sync::LazyLock::new(super::account_tools::definitions);
    static CODE_MODE_DEF: std::sync::LazyLock<Value> =
        std::sync::LazyLock::new(crate::tools::code_mode::definition);

    let read_definition = metadata("read").ok_or("file.read definition missing")?;
    let write_definition = metadata("write").ok_or("file.write definition missing")?;
    let terminal_definition = TerminalTools::<Ctx>::metadata()
        .as_array()
        .and_then(|a| a.iter().find(|e| e["name"] == "terminal.run"))
        .ok_or("terminal.run definition missing")?;
    let list_definition = metadata("list").ok_or("file.list definition missing")?;
    let patch_definition = metadata("patch").ok_or("file.patch definition missing")?;
    let stat_definition = metadata("stat").ok_or("file.stat definition missing")?;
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
        borrowed_turn_tool(&BATCH_DEF, project_tool_batch::NAME),
    ];
    if terminals.is_some() {
        turn_tools.push(borrowed_turn_tool(
            crate::tools::terminal_execution::metadata(),
            "terminal.execution",
        ));
        turn_tools.extend(
            crate::tools::ui_control::definitions()
                .iter()
                .map(|def| borrowed_turn_tool(def, "")),
        );
    }
    let device_reviewer = terminals
        .as_ref()
        .map(super::chat_terminal::ChatTerminals::device_reviewer);
    let machine_reviewer = query_tools
        .as_ref()
        .and_then(|q| q.managed_machines.as_ref())
        .map(super::machines::Machines::reviewer);
    let web_reviewer = query_tools
        .as_ref()
        .map(super::query_tools::QueryTools::web_reviewer);
    if let Some(queries) = &query_tools {
        turn_tools.extend(
            QUERY_DEFS
                .iter()
                .filter(|d| queries.supports(d))
                .map(|d| borrowed_turn_tool(d, "")),
        );
    }
    turn_tools.extend(
        crate::tools::camera::DEFINITIONS
            .iter()
            .map(|d| borrowed_turn_tool(d, "")),
    );
    if decision_db.is_some() {
        turn_tools.push(borrowed_turn_tool(
            decision::metadata(),
            "decision.evaluate",
        ));
    }
    if attachment_db.is_some() {
        turn_tools.extend(
            ATTACHMENT_DEFS
                .iter()
                .map(|tool| borrowed_turn_tool(tool, "")),
        );
    }
    if team_tools.is_some() {
        turn_tools.push(borrowed_turn_tool(&AGENT_GITHUB, "agent.github"));
        turn_tools.push(borrowed_turn_tool(
            crate::tools::team_chat::metadata(),
            "team.chat",
        ));
        turn_tools.push(borrowed_turn_tool(&NOTIFY_DEF, "user.notify"));
    }
    let thread_definition = if thread_create_only {
        thread_tools::create_metadata()
    } else {
        thread_tools::native_metadata(thread_control.is_some())
    };
    if thread_read_db.is_some() {
        turn_tools.push(borrowed_turn_tool(
            thread_definition,
            crate::tools::thread_tools::NAME,
        ));
    }
    if memory_db.is_some() {
        for kind in ["save", "search", "forget"] {
            if let Some(definition) = crate::tools::memory_tools::metadata(kind) {
                turn_tools.push(borrowed_turn_tool(definition, &format!("memory.{kind}")));
            }
        }
    }
    let conversation_session_only =
        allowed_tools.is_some() || consent_session_id.is_some() || supervised_team_handoff;
    if conversation_db.is_some() {
        for definition in crate::tools::conversation::definitions() {
            turn_tools.push(borrowed_turn_tool(definition, ""));
        }
    }
    let team_scope = super::team_chat_mount::TeamScope {
        allowed: allowed_tools.cloned(),
        consent_session: consent_session_id.clone(),
        supervised: supervised_team_handoff,
    };
    if floorplan.is_some() {
        turn_tools.extend(
            FLOORPLAN_DEFS
                .iter()
                .map(|definition| borrowed_turn_tool(definition, "")),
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
    let mail_questions = personal_tools
        .as_ref()
        .map(|tools| tools.mail_questions.clone());
    let question_context = crate::tools::user_ask::AskContext {
        session_id: session_id.to_owned(),
        user_id: Some(user_id.to_owned()),
        requested_by: None,
        resume: question_resume,
    };
    if questions.is_some() {
        turn_tools.push(borrowed_turn_tool(
            crate::tools::user_ask::metadata(),
            "user.ask",
        ));
    }
    let proposal_definition = proposal_db.as_ref().map(|_| &*PROPOSAL_DEF);
    if let Some(definition) = proposal_definition {
        turn_tools.push(borrowed_turn_tool(
            definition,
            project_skill_proposals::NAME,
        ));
    }
    let messenger_definitions: Vec<&'static Value> = messenger
        .iter()
        .flat_map(|_| messenger_definitions())
        .collect();
    turn_tools.extend(
        messenger_definitions
            .iter()
            .map(|definition| borrowed_turn_tool(definition, "")),
    );
    let mut external_names = external_tool_names()?;
    let mut permissions = if messenger.is_some() {
        static BASE_WITH_MESSENGER: std::sync::LazyLock<HashMap<String, ToolPermission>> =
            std::sync::LazyLock::new(|| {
                build_permissions(
                    crate::tools::messenger::runnable_definitions()
                        .cloned()
                        .collect(),
                )
            });
        BASE_WITH_MESSENGER.clone()
    } else {
        build_permissions(Vec::new())
    };
    let management: Option<&'static [Value]> =
        mcp_manager.as_ref().map(|_| MANAGEMENT_DEFS.as_slice());
    let mcp_reviewer = mcp_manager.map(|hub| hub.reviewer());
    let chat_actions: Option<&'static [Value]> =
        chat_reviewer.as_ref().map(|_| CHAT_ACTION_DEFS.as_slice());
    external_names.extend(
        external
            .iter()
            .filter_map(|tool| tool.definition["name"].as_str().map(str::to_owned))
            .chain(plugin_tools.iter().map(|tool| tool.name.clone())),
    );
    #[cfg(target_os = "linux")]
    let private: Option<&'static Value> = secret_files.as_ref().map(|_| &*SECRET_FILE_DEF);
    #[cfg(not(target_os = "linux"))]
    let private: Option<&'static Value> = None;
    let utcp_def = personal_tools.as_ref().map(|_| super::utcp::definition());
    let mut active_utcp = personal_tools
        .as_ref()
        .filter(|_| !direct_file_tool && consent_session_id.is_none() && !supervised_team_handoff)
        .map_or_else(Vec::new, |personal| {
            super::utcp::active_for_owner(&personal.utcp_review, user_id)
        });
    active_utcp.retain(|tool| {
        !external_names.contains(tool.name())
            && allowed_tools.is_none_or(|allowed| allowed.contains(tool.name()))
    });
    for tool in &active_utcp {
        external_names.insert(tool.name().to_owned());
        permissions.insert(
            tool.name().to_owned(),
            ToolPermission {
                tool_name: tool.name().into(),
                consent_level: ConsentLevel::Dangerous,
                risk: Risk::High,
                allowed_commands: None,
                denied_commands: None,
                allowed_paths: None,
                denied_paths: None,
                description: tool.definition["description"]
                    .as_str()
                    .unwrap_or_default()
                    .into(),
            },
        );
    }
    let mail_defs: Option<&'static [Value]> = personal_tools.as_ref().map(|_| MAIL_DEFS.as_slice());
    let plan_defs: Option<&'static [Value]> = personal_tools.as_ref().map(|_| PLAN_DEFS.as_slice());
    let account_defs: Option<&'static [Value]> =
        personal_tools.as_ref().map(|_| ACCOUNT_DEFS.as_slice());
    let personal_reviewer = if let Some(service) = &personal_tools {
        // Built-in names are fixed. Only the mounted definitions below depend
        // on this turn's configuration and external connections.
        static BUILTIN_TOGGLEABLE: std::sync::LazyLock<Result<HashSet<String>, String>> =
            std::sync::LazyLock::new(|| {
                Ok(project_tool_definitions_cached()?
                    .iter()
                    .filter(|definition| definition["tier"] != "core")
                    .filter_map(|definition| definition["name"].as_str().map(str::to_owned))
                    .collect())
            });
        let mut toggleable = BUILTIN_TOGGLEABLE.as_ref().map_err(Clone::clone)?.clone();
        toggleable.extend(
            management
                .iter()
                .flat_map(|s| s.iter())
                .chain(chat_actions.iter().flat_map(|s| s.iter()))
                .chain(private)
                .chain(account_defs.iter().flat_map(|s| s.iter()))
                .chain(plan_defs.iter().flat_map(|s| s.iter()))
                .chain(utcp_def)
                .chain(mail_defs.iter().flat_map(|s| s.iter()))
                .chain(external.iter().map(|tool| &tool.definition))
                .chain(plugin_tools.iter().map(|tool| &tool.definition))
                .chain(active_utcp.iter().map(|tool| &tool.definition))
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
        .flat_map(|s| s.iter())
        .chain(chat_actions.iter().flat_map(|s| s.iter()))
        .chain(account_defs.iter().flat_map(|s| s.iter()))
        .chain(plan_defs.iter().flat_map(|s| s.iter()))
        .chain(utcp_def)
        .chain(mail_defs.iter().flat_map(|s| s.iter()))
        .chain(private)
    {
        let entry = borrowed_turn_tool(definition, "");
        let read = entry.name == super::account_tools::GET
            || entry.name == super::utcp::LIST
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
    for definition in external.iter().map(|tool| &tool.definition) {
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
    for tool in &plugin_tools {
        if turn_tools.iter().any(|existing| existing.name == tool.name) {
            continue;
        }
        let entry = turn_tool(&tool.definition, "");
        permissions.insert(
            entry.name.clone(),
            ToolPermission {
                tool_name: entry.name.clone(),
                consent_level: tool.consent_level,
                risk: tool.risk,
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
    turn_tools.push(borrowed_turn_tool(
        &CODE_MODE_DEF,
        crate::tools::code_mode::NAME,
    ));
    if let Some(allowed) = allowed_tools {
        disabled_tools.extend(
            turn_tools
                .iter()
                .filter(|tool| !allowed.contains(&tool.name))
                .map(|tool| tool.name.clone()),
        );
    }
    if crate::tools::remote_executor::disabled("terminal.run", &disabled_tools)
        || consent_session_id.is_some()
        || supervised_team_handoff
        || machine_reviewer.is_none()
    {
        disabled_tools.extend(super::machines::tools::NAMES.map(str::to_owned));
    }
    turn_tools
        .retain(|tool| !crate::tools::tool_names::is_tool_disabled(&tool.name, &disabled_tools));
    let list_disabled = disabled_tools.clone();
    let search_disabled = disabled_tools.clone();
    let catalog_disabled = disabled_tools.clone();
    let messenger_registry_definitions = messenger_definitions.clone();
    #[cfg(unix)]
    let browser_action_reviewer = browser_tools
        .as_ref()
        .map(super::browser_tools::BrowserTools::browser_action_reviewer);
    #[cfg(unix)]
    let browser_operation = browser_tools
        .as_ref()
        .map(super::browser_tools::BrowserTools::operation);
    let (handle_tx, handle_rx) = std::sync::mpsc::channel();
    let review_cached_status = messenger.is_some() && reviewed_messenger.is_some();
    let project_source_db = account_tool_db.clone();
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
                    execute_port(Rc::new(create_file_read_tool(host_port(None)))),
                );
                registry.register(
                    list_definition.clone(),
                    execute_port(Rc::new(create_file_list_tool(host_port(None)))),
                );
                registry.register(
                    stat_definition.clone(),
                    execute_port(Rc::new(create_file_stat_tool(host_port(None)))),
                );
                let start_owner = |registry: Rc<ToolRegistry<RegistryAuthority>>| {
                    let (owner, handle) =
                        RegistryOwner::new(registry, None, NonZeroUsize::new(8).unwrap());
                    let _ = handle_tx.send(handle);
                    owner.with_project_source_db(project_source_db.clone())
                };
                if direct_file_tool {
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
                        let reader = crate::tools::core_io::CoreIo::new(host_port(None));
                        Ok(rendered_result(reader.read(&args, ctx).await))
                    })
                }));
                registry.register(
                    write_definition.clone(),
                    execute_port(Rc::new(create_file_write_tool(host_port(file_backups.clone())))),
                );
                registry.register(
                    patch_definition.clone(),
                    execute_port(Rc::new(create_file_patch_tool(host_port(file_backups.clone())))),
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
                    let ui_terminals = terminals.clone();
                    registry.register(
                        crate::tools::terminal_execution::metadata().clone(),
                        Rc::new(move |_definition, input, ctx| {
                            let terminals = terminals.clone();
                            Box::pin(async move {
                                let out = terminals.execution(&input.value(), ctx.capabilities.execution()).await;
                                Ok(rendered_result(out))
                            })
                        }),
                    );
                    for definition in crate::tools::ui_control::definitions() {
                        let ui_terminals = ui_terminals.clone();
                        registry.register(
                            definition.clone(),
                            Rc::new(move |def, input, ctx| {
                                let ui_terminals = ui_terminals.clone();
                                let name = def["name"].as_str().unwrap_or_default().to_owned();
                                let args = input.value();
                                let exec = ctx.capabilities.execution();
                                let user_id = exec.user_id.clone();
                                let session_id = exec.session_id.clone();
                                Box::pin(async move {
                                    let hub = ui_terminals.ui_control();
                                    let out = crate::tools::ui_control::execute(
                                        hub.as_ref(),
                                        &user_id,
                                        &session_id,
                                        &name,
                                        &args,
                                    )
                                    .await;
                                    Ok(rendered_result(out))
                                })
                            }),
                        );
                    }
                }
                #[cfg(unix)]
                registry.register(crate::tools::core_search::metadata().clone(),Rc::new(|_,input,ctx|{
                    let args=input.value();
                    Box::pin(async move{
                        let exec=ctx.capabilities.execution();
                        let result = super::project_search_tool::execute(
                            exec.project_root.clone(),
                            &args,
                            &exec.cancellation,
                            ctx.capabilities.project_sources().clone(),
                        ).await;
                        Ok(rendered_result(result))
                    })
                }));
                let terminal = Rc::new(TerminalTools::new(terminal_port(
                    terminals,
                    project_source_db.clone(),
                )));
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
                            let reviewed_messenger = reviewed_messenger.clone();
                            move |definition, input, ctx| {
                                let tools = Rc::clone(&tools);
                                let reviewed_messenger = reviewed_messenger.clone();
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
                                            if let Some(native) = &reviewed_messenger
                                                && crate::routes::messenger::NativeMessengerService::is_cached_status_call(&name, &input)
                                            {
                                                return Ok(native.cached_status(&execution.user_id, &signal).await);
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
                if let Some(tools)=query_tools{tools.register(&mut registry,thread_execution);}
                for definition in crate::tools::camera::DEFINITIONS.iter() {
                    let name = definition["name"].as_str().expect("camera name");
                    registry.register(definition.clone(), Rc::new(move |_, input, ctx| {
                        let execution = ctx.capabilities.execution();
                        let owner = execution.user_id.clone();
                        let session = execution.session_id.clone();
                        let cancellation = execution.cancellation.clone();
                        let input = input.value();
                        Box::pin(async move {
                            let result = tokio::select! {
                                biased;
                                _ = cancellation.wait_cancelled() => json!({"ok":false,"message":"Camera cancelled."}),
                                result = crate::tools::camera::execute(name, owner, session, input) => result,
                            };
                            Ok(RegistryResult {
                                ok: result["ok"].clone(),
                                message: Utf16Text::from(result["message"].as_str().unwrap_or_default().to_owned()),
                                data: result.get("data").cloned(),
                                change_fields: None,
                            })
                        })
                    }));
                }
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
                        definition.clone(),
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
                if let (Some(personal), Some([read, update]), Some(plan_defs)) =
                    (personal_tools, account_defs.map(|s| [&s[0], &s[1]]), plan_defs)
                {
                    let dir = personal.utcp_dir.clone();
                    let review = personal.utcp_review.clone();
                    registry.register(super::utcp::definition().clone(), Rc::new(move |_, _, ctx| {
                        let owner = ctx.capabilities.execution().user_id.clone();
                        let dir = dir.clone();
                        let review = review.clone();
                        Box::pin(async move {
                            let out = tokio::task::spawn_blocking(move || super::utcp::list(&dir, &owner, &review))
                                .await
                                .unwrap_or_else(|_| json!({"ok":false,"message":"Could not read UTCP manuals"}));
                            Ok(rendered_result(out))
                        })
                    }));
                    for definition in mail_defs.into_iter().flatten() {
                        let mail = personal.mail.clone();
                        let name = definition["name"].as_str().unwrap_or_default().to_owned();
                        registry.register(definition.clone(), Rc::new(move |_, input, ctx| {
                            let name = name.clone();
                            let mail = mail.clone();
                            let args = input.value();
                            Box::pin(async move {
                                if !crate::tools::email_tools::is_read(&name) {
                                    return Ok(rendered_result(json!({"ok":false,"message":"Mail changes require individual approval."})));
                                }
                                Ok(rendered_result(json!(mail.read(&name, &args, ctx.capabilities.execution()).await)))
                            })
                        }));
                    }
                    for definition in plan_defs {
                        let plans = personal.plans.clone();
                        let name = definition["name"].as_str().unwrap_or_default().to_owned();
                        registry.register(definition.clone(), Rc::new(move |_, input, ctx| {
                            let name = name.clone();
                            let plans = plans.clone();
                            let args = input.value();
                            Box::pin(async move {
                                if !crate::tools::plan::READS.contains(&name.as_str()) {
                                    return Ok(rendered_result(json!({"ok":false,"message":"Changing a plan requires individual approval."})));
                                }
                                Ok(rendered_result(json!(plans.read(name, args, ctx.capabilities.execution()).await)))
                            })
                        }));
                    }
                    let service = personal.account;
                    registry.register(read.clone(), Rc::new(move |_, input, ctx| {
                        let service = service.clone();
                        let args = input.value();
                        Box::pin(async move { Ok(rendered_result(json!(service.read(&args, ctx.capabilities.execution()).await))) })
                    }));
                    registry.register(update.clone(), Rc::new(|_, _, _| Box::pin(async {
                        Ok(rendered_result(json!({"ok":false,"message":"Saving settings requires individual approval."})))
                    })));
                }
                // Discovery uses the registry. Only the consent executor can
                // bind a management action to the exact reviewed configuration.
                for definition in management
                    .into_iter()
                    .flatten()
                    .chain(chat_actions.into_iter().flatten())
                {
                    registry.register(definition.clone(), Rc::new(|_, _, _| Box::pin(async {
                        Ok(rendered_result(json!({"ok":false,"message":"This tool needs an individually reviewed action."})))
                    })));
                }
                #[cfg(target_os = "linux")]
                if let (Some(service), Some(definition)) = (secret_files, private) {
                    registry.register(definition.clone(), Rc::new(move |_, input, ctx| {
                        let service = service.clone();
                        let args = input.value();
                        Box::pin(async move { Ok(rendered_result(service.execute(args, ctx.capabilities.execution()).await)) })
                    }));
                }
                for tool in external {
                    registry.register(tool.definition.clone(),Rc::new(move |_,input,ctx|{
                        let tool=tool.clone();
                        let args=input.value();
                        Box::pin(async move {Ok(rendered_result(tool.execute(args,ctx.capabilities.execution()).await))})
                    }));
                }
                for tool in plugin_tools {
                    if registry.has(&tool.name) {
                        continue;
                    }
                    registry.register(tool.definition.clone(), Rc::new(move |_, input, ctx| {
                        let tool = tool.clone();
                        let args = input.value();
                        Box::pin(async move {
                            Ok(rendered_result(tool.execute(args, ctx.capabilities.execution()).await))
                        })
                    }));
                }
                if let Some(team_tools) = team_tools {
                    let github=team_tools.clone();
                    registry.register(AGENT_GITHUB.clone(),Rc::new(move |_,input,ctx|{
                        let github=github.clone();
                        let input=input.value();
                        Box::pin(async move {Ok(rendered_result(github.github(input,ctx.capabilities.execution()).await))})
                    }));
                    let notifications=team_tools.clone();
                    registry.register(super::team_chat_mount::notify_definition(),Rc::new(move |_,input,ctx|{
                        let notifications=notifications.clone();
                        let input=input.value();
                        Box::pin(async move {Ok(rendered_result(notifications.notify(input,ctx.capabilities.execution()).await))})
                    }));
                    let team_chat_scope = team_scope.clone();
                    registry.register(
                        crate::tools::team_chat::metadata().clone(),
                        Rc::new(move |_, input, ctx| {
                            let tools = team_tools.clone();
                            let scope = team_chat_scope.clone();
                            let input = input.value();
                            Box::pin(async move {
                                let result = tools.execute(input, ctx.capabilities.execution(), scope).await;
                                Ok(rendered_result(result))
                            })
                        }),
                    );
                }
                if let Some(database) = thread_read_db {
                    registry.register(
                        if thread_create_only {
                            thread_tools::create_metadata().clone()
                        } else {
                            thread_tools::metadata().clone()
                        },
                        thread_port(database, thread_control.clone(), team_scope.clone(), thread_create_only),
                    );
                }
                if let Some(control) = thread_control {
                    for definition in crate::tools::persona_agents::metadata()
                        .as_array()
                        .into_iter()
                        .flatten()
                    {
                        let inspect = definition["name"] == "agent.profiles.inspect";
                        let control = control.clone();
                        registry.register(
                            definition.clone(),
                            Rc::new(move |_, input, ctx| {
                                let control = control.clone();
                                let input = input.value();
                                let owner = ctx.capabilities.execution().user_id.clone();
                                Box::pin(async move {
                                    let result = control
                                        .persona_profile_tool(&owner, inspect, input)
                                        .await?;
                                    Ok(rendered_result(result))
                                })
                            }),
                        );
                    }
                }
                if let Some((database, binding)) = memory_db {
                    let port = super::chat_memory::port(database, binding);
                    for tool in [
                        crate::tools::memory_tools::create_memory_save_tool(
                            port.clone(),
                            crate::time::default_clock(),
                            false,
                            false,
                        ),
                        crate::tools::memory_tools::create_memory_search_tool(
                            port.clone(),
                            crate::time::default_clock(),
                            false,
                            false,
                        ),
                        crate::tools::memory_tools::create_memory_forget_tool(
                            port.clone(),
                            crate::time::default_clock(),
                            false,
                            false,
                        ),
                    ] {
                        let tool = Arc::new(tool);
                        registry.register(
                            tool.definition().clone(),
                            Rc::new(move |_, input, ctx| {
                                let tool = tool.clone();
                                let input = input.value();
                                let execution = ctx.capabilities.execution().clone();
                                Box::pin(async move {
                                    let context = json!({
                                        "userId": execution.user_id,
                                        "sessionId": execution.session_id,
                                    });
                                    let result = tool.execute(&input, &context).await?;
                                    Ok(rendered_result(json!({
                                        "ok": result.ok,
                                        "message": result.message,
                                        "data": result.data,
                                        "changeFields": result.change_fields,
                                    })))
                                })
                            }),
                        );
                    }
                }
                if let Some((conversation_db, binding)) = conversation_db {
                    for definition in crate::tools::conversation::definitions() {
                        let database = conversation_db.clone();
                        let binding = binding.clone();
                        registry.register(
                            definition.clone(),
                            Rc::new(move |definition, input, ctx| {
                                let database = database.clone();
                                let name = definition["name"].as_str().unwrap_or_default().to_owned();
                                let input = input.value();
                                let execution = ctx.capabilities.execution();
                                let owner = execution.user_id.clone();
                                let session = execution.session_id.clone();
                                let binding = binding.clone();
                                Box::pin(async move {
                                    crate::tools::conversation::execute_bound(
                                        &database, name, input, owner, session, conversation_session_only,
                                        move |db, owner, session| binding.allows_history(db, owner, session),
                                    ).await
                                })
                            }),
                        );
                    }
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
                let mut active_utcp = active_utcp;
                active_utcp.retain(|tool| !registry.has(tool.name()));
                for tool in &active_utcp {
                    let handler = tool.clone();
                    registry.register(tool.definition.clone(), Rc::new(move |_, input, ctx| {
                        let tool = handler.clone();
                        let args = input.value();
                        Box::pin(async move {
                            Ok(rendered_result(tool.execute(args, ctx.capabilities.execution()).await))
                        })
                    }));
                }
                let registry = Rc::new_cyclic(
                    |registry_ref: &std::rc::Weak<ToolRegistry<RegistryAuthority>>| {
                        let list_registry = registry_ref.clone();
                        let list_utcp = active_utcp.clone();
                        registry.register(
                            meta_tools::list_metadata().clone(),
                            Rc::new(move |_definition, input, ctx| {
                                let registry =
                                    list_registry.upgrade().expect("registry owns tools.list");
                                let mcp =
                                    ctx.capabilities.execution().origin == crate::security::consent_executor::ExecutionOrigin::Mcp;
                                let result = meta_tools::list_registered(
                                    &registry,
                                    &super::utcp::discovery_policy(
                                        &list_disabled, &list_utcp, ctx.capabilities.execution(),
                                    ),
                                    &input.value(),
                                    mcp,
                                    Some(&ctx.capabilities.execution().user_id),
                                );
                                Box::pin(async move { Ok(result) })
                            }),
                        );
                        let search_registry = registry_ref.clone();
                        let search_utcp = active_utcp.clone();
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
                                    &super::utcp::discovery_policy(
                                        &search_disabled, &search_utcp, ctx.capabilities.execution(),
                                    ),
                                    &input.value(),
                                    mcp,
                                    Some(&ctx.capabilities.execution().user_id),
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
                                let disabled = super::utcp::discovery_policy(
                                    &catalog_disabled, &active_utcp, ctx.capabilities.execution(),
                                );
                                let tool = CatalogTool::new(NativeCatalog {
                                    registry: &catalog,
                                    user_id: Some(&ctx.capabilities.execution().user_id),
                                    disabled: &disabled,
                                });
                                let context = match ctx.capabilities.execution().origin {
                                    crate::security::consent_executor::ExecutionOrigin::Mcp => json!({"requestedBy":"mcp-client"}),
                                    _ => Value::Null,
                                };
                                let out = tool.execute_with_direct(&input.value(), &context, &direct_tools);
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
    .with_reviewed_cached_status(review_cached_status)
    .with_mcp_reviewer(mcp_reviewer)
    .with_chat_reviewer(chat_reviewer)
    .with_personal_reviewer(personal_reviewer)
    .with_mail_questions(mail_questions)
    .with_web_reviewer(web_reviewer)
    .with_machine_reviewer(machine_reviewer)
    .with_device_reviewer(device_reviewer)
    .with_external_tools(external_names)
    .with_disabled_tools(disabled_tools)
    .with_account_tool_db(account_tool_db)
    .with_allowed_tools(allowed_tools.cloned())
    .with_thread_execution(thread_execution)
    .with_consent_session(consent_session_id.clone())
    .with_supervised_team_handoff(supervised_team_handoff);
    #[cfg(unix)]
    let executor = executor
        .with_browser_action_reviewer(browser_action_reviewer)
        .with_browser_operation(browser_operation);
    Ok((turn_tools, Arc::new(executor)))
}

#[cfg(test)]
mod account_tool_tests;

#[cfg(test)]
mod question_integration_tests {
    use super::*;
    use crate::security::consent_executor::{
        ExecuteOptions, ExecutionOrigin, RuntimeMode, ToolExecutionContext,
    };

    #[tokio::test]
    async fn saved_agent_creation_binds_project_profile_and_tools_before_start() {
        verify_saved_agent_creation(false).await;
    }

    #[tokio::test]
    async fn scheduled_project_check_starts_child_only_with_current_authority() {
        verify_saved_agent_creation(true).await;
    }

    async fn verify_saved_agent_creation(scheduled: bool) {
        use crate::routes::auth::AuthState;
        use crate::services::{
            persona_self_check::{CHECK_SOURCE, PERSONA_SELF_CHECK_SCOPE},
            sessions,
            team_handoff_authority::{self, StoredRuntimeMode},
        };

        let db = rusqlite::Connection::open_in_memory().unwrap();
        crate::db::migrate_database(&db).unwrap();
        db.execute_batch(
            r#"
            INSERT INTO users (id, username, password_hash, created_at, updated_at)
                VALUES ('owner','owner','unused','now','now');
            INSERT INTO persona_agents VALUES
                ('agent','owner','{"name":"Agent","providerId":"jait"}','now'),
                ('other','owner','{"name":"Other","providerId":"jait"}','now');
        "#,
        )
        .unwrap();
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .canonicalize()
            .unwrap();
        let source = sessions::SessionService::new(&db)
            .create_thread_execution(
                sessions::CreateSession {
                    user_id: Some("owner".into()),
                    project_path: Some(root.to_str().unwrap().into()),
                    ..Default::default()
                },
                None,
            )
            .unwrap();
        db.execute(
            "INSERT INTO agent_threads (id,user_id,session_id,persona_agent_id,title,provider_id,working_directory,created_at,updated_at)
             VALUES ('source','owner',?1,'agent','Source','jait',?2,'now','now')",
            rusqlite::params![source.id, root.to_str().unwrap()],
        ).unwrap();
        let expected_consent = if scheduled {
            db.execute(
                "INSERT INTO session_state (session_id,key,value,updated_at)
                 VALUES ('source',?1,?2,'now'), ('source',?3,'scheduled-approval-chat','now')",
                rusqlite::params![
                    PERSONA_SELF_CHECK_SCOPE,
                    json!(["file.read", "thread.control"]).to_string(),
                    CHECK_SOURCE,
                ],
            )
            .unwrap();
            "scheduled-approval-chat"
        } else {
            "approval-chat"
        };
        let auth = AuthState::new(db, "thread-creator-test-key".into()).unwrap();
        let starter_db = auth.worker();
        let (started, mut starts) = tokio::sync::mpsc::unbounded_channel();
        let control = threads::ThreadRoutes::new(auth.clone()).with_thread_turn_starter(Arc::new(
            move |owner, id, action, payload| {
                let db = starter_db.clone();
                let started = started.clone();
                Box::pin(async move {
                    started.send(()).unwrap();
                    assert_eq!(action, "start");
                    assert_eq!(payload["message"], "Run the check");
                    db.run(move |db| {
                        let child = threads::select_owned_thread(db, &id, &owner)?.unwrap();
                        let grant = team_handoff_authority::for_thread(db, &owner, &id)?.unwrap();
                        assert_eq!(child["personaAgentId"], "agent");
                        assert!(child["sessionId"].is_null());
                        assert_eq!(grant.consent_session_id, expected_consent);
                        assert_eq!(grant.runtime_mode(), StoredRuntimeMode::FullAccess);
                        assert_eq!(
                            grant.allowed_tools.unwrap(),
                            vec!["file.read", "thread.control"]
                        );
                        Ok(json!({}))
                    })
                    .await
                    .map_err(|error| error.to_string())
                })
            },
        ));
        let allowed = HashSet::from(["file.read".into(), "thread.control".into()]);
        let (definitions, executor) = project_tools_with_terminals(
            "owner",
            &source.id,
            ConsentManager::default(),
            ProjectToolOptions {
                allowed_tools: Some(&allowed),
                consent_session_id: Some("approval-chat".into()),
                thread_read_db: Some(auth.worker()),
                thread_control: Some(Arc::new(control)),
                thread_create_only: !scheduled,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(definitions.iter().any(|tool| tool.name == "thread.control"));
        let context = ToolExecutionContext {
            user_id: "owner".into(),
            session_id: source.id,
            action_id: "action".into(),
            project_root: root.clone(),
            origin: ExecutionOrigin::Agent,
            runtime_mode: RuntimeMode::FullAccess,
            cancellation: Default::default(),
            on_output: None,
            on_nested_event: None,
        };
        let call = |input: Value| {
            let context = &context;
            let executor = &executor;
            async move {
                tokio::time::timeout(
                    std::time::Duration::from_secs(3),
                    executor.execute(
                        thread_tools::NAME,
                        &input,
                        context,
                        ExecuteOptions::default(),
                    ),
                )
                .await
                .unwrap()
                .unwrap()
            }
        };
        let result = call(json!({
            "action":"create","kind":"delivery","prompt":"Run the check","providerId":"jait",
            "model":"test","start":true,"detach":true,
        }))
        .await;
        assert!(result.ok, "{}", result.message);
        assert!(starts.try_recv().is_ok());
        let child = &result.data.unwrap()["thread"];
        assert_eq!(child["kind"], "delivery");
        assert_eq!(child["workingDirectory"], json!(root));
        let child_id = child["id"].as_str().unwrap().to_owned();

        let batch = call(json!({
            "action":"create_many","providerId":"jait","model":"test",
            "threads":[{"title":"Test","prompt":"Prepare tests","workingDirectory":"src"}],
        }))
        .await;
        assert!(batch.ok, "{}", batch.message);
        if !scheduled {
            let refused = call(json!({
                "action":"start","threadId":child_id,"prompt":"Run the check",
            }))
            .await;
            assert!(!refused.ok);
        }
        for input in [
            json!({"action":"create","personaAgentId":"other","prompt":"Write","providerId":"jait"}),
            json!({"action":"create","sessionId":"another","prompt":"Write","providerId":"jait"}),
            json!({"action":"create","prompt":"Write","providerId":"jait","workingDirectory":".."}),
            json!({"action":"create","prompt":"Write","providerId":"unrestricted"}),
        ] {
            let refused = call(input).await;
            assert!(!refused.ok);
        }

        if scheduled {
            auth.worker()
                .run(move |db| {
                    let updated = db.execute(
                        "UPDATE session_state SET value=?1 WHERE session_id='source' AND key=?2",
                        rusqlite::params![
                            json!(["file.read"]).to_string(),
                            PERSONA_SELF_CHECK_SCOPE
                        ],
                    )?;
                    assert_eq!(updated, 1);
                    Ok(())
                })
                .await
                .unwrap();
            let refused = call(json!({
                "action":"create","prompt":"Run the check","providerId":"jait",
                "model":"test","start":true,"detach":true,
            }))
            .await;
            assert!(!refused.ok);
            assert!(refused.message.contains("outside this turn's permissions"));
        }
        assert!(starts.try_recv().is_err());

        auth.worker()
            .run(move |db| {
                let children = threads::select_owned_threads(db, "owner", None, None)?;
                assert_eq!(children.len(), 3);
                assert!(
                    threads::update_owned_thread(
                        db,
                        &child_id,
                        "owner",
                        &json!({
                            "workingDirectory": root.parent().unwrap(),
                        })
                    )
                    .is_err()
                );
                assert!(
                    threads::update_owned_thread(
                        db,
                        &child_id,
                        "owner",
                        &json!({
                            "personaAgentId":"other",
                        })
                    )
                    .is_err()
                );
                assert!(
                    threads::update_owned_thread(
                        db,
                        &child_id,
                        "owner",
                        &json!({
                            "providerId":"unrestricted",
                        })
                    )
                    .is_err()
                );
                Ok(())
            })
            .await
            .unwrap();
    }

    #[test]
    fn project_memory_search_has_a_no_approval_policy() {
        let permissions = build_permissions(vec![]);
        let search = &permissions["memory.search"];
        assert_eq!(search.consent_level, ConsentLevel::None);
        assert_eq!(search.risk, Risk::Low);
        let forget = crate::security::tool_permissions::resolve_tool_permission(
            "memory.forget",
            &permissions,
        );
        assert_ne!(forget.permission.consent_level, ConsentLevel::None);
    }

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
        check_owner_question(RuntimeMode::Guarded, "yes").await;
    }

    #[tokio::test]
    async fn full_access_waits_for_the_owners_chat_answer_without_tool_approval() {
        check_owner_question(RuntimeMode::FullAccess, "no").await;
    }

    async fn check_owner_question(runtime_mode: RuntimeMode, answer: &str) {
        let consent = ConsentManager::default();
        let questions = crate::services::input_requests::UserQuestionService::default();
        let (tools, executor) = project_tools_with_questions(
            "owner",
            "session",
            consent.clone(),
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
            runtime_mode,
            cancellation: Default::default(),
            on_output: None,
            on_nested_event: None,
        };
        let task = tokio::spawn(async move {
            executor
                .execute(
                    "user.ask",
                    &json!({"questions":[{"id":"q","header":"Question","question":"Send the project name to the search provider?"}]}),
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
        assert!(!task.is_finished());
        assert_eq!(consent.pending_count(), 0);
        assert!(
            questions
                .list_pending(Some("session"), Some("other"))
                .is_empty()
        );
        assert!(!questions.submit(&request.id, json!({"answers":{}}), Some("other")));
        assert!(questions.submit(
            &request.id,
            json!({"answers":{"q":{"selected":[answer]}}}),
            Some("owner")
        ));
        let result = tokio::time::timeout(std::time::Duration::from_secs(5), task)
            .await
            .unwrap()
            .unwrap();
        assert!(result.ok, "{}", result.message);
        assert_eq!(result.data.unwrap()["answers"]["q"]["selected"][0], answer);
        assert_eq!(consent.pending_count(), 0);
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

    #[cfg(unix)]
    #[tokio::test]
    async fn tracked_chat_terminal_honors_deadline_over_two_minutes() {
        use crate::{
            routes::{auth::AuthState, terminals::TerminalRoutes},
            services::background_command_monitor::BackgroundCommandMonitor,
            surfaces::local_terminal::LocalTerminalControl,
        };

        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/chat-terminal-deadline-tests")
            .join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir_all(&root).unwrap();
        let db = rusqlite::Connection::open_in_memory().unwrap();
        crate::db::migrate_database(&db).unwrap();
        let auth = AuthState::new(db, "terminal-deadline-test-secret".into()).unwrap();
        let control = LocalTerminalControl::new();
        let routes = TerminalRoutes::new(auth.clone()).with_control(control);
        let monitor = BackgroundCommandMonitor::new();
        let terminals = crate::runtime::chat_terminal::ChatTerminals::new(
            auth,
            routes,
            Default::default(),
            monitor.clone(),
            std::sync::Arc::new(|_| Box::pin(async { Ok(()) })),
        );
        let context = ToolExecutionContext {
            user_id: "owner".into(),
            session_id: "session".into(),
            action_id: "action".into(),
            project_root: root.clone(),
            origin: ExecutionOrigin::Mcp,
            runtime_mode: RuntimeMode::Guarded,
            cancellation: ProcessCancellation::default(),
            on_output: None,
            on_nested_event: None,
        };
        let result = terminal_spec(
            Some(terminals),
            None,
            json!({
                "command": "touch started; while [ ! -f release ]; do sleep 0.02; done; printf 'finished\n'",
                "timeoutMs": 180_000,
                "yieldMs": 1,
            }),
            &context,
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(result["watched"], true, "{result}");
        let terminal = result["terminalId"].as_str().unwrap();
        let execution = result["executionId"].as_str().unwrap();
        tokio::time::timeout(Duration::from_secs(5), async {
            while !root.join("started").exists() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("command must start before advancing its deadline");

        tokio::time::pause();
        tokio::time::advance(Duration::from_secs(121)).await;
        tokio::time::sleep(Duration::from_millis(100)).await;
        tokio::time::resume();
        std::fs::write(root.join("release"), b"").unwrap();
        let settled = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if let Some(snapshot) = monitor.inspect_execution("session", terminal, execution)
                    && snapshot.status != "running"
                {
                    break snapshot;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("command must settle after release");
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(settled.status, "completed");
        assert!(String::from_utf16_lossy(&settled.output.0).contains("finished"));
    }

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
mod tests {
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
    async fn chat_file_tools_preserve_changes_after_a_tracked_edit() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/disposable")
            .join(format!("chat-file-review-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("notes.md");
        std::fs::write(&path, "original").unwrap();

        let consent = ConsentManager::default();
        consent.enable_approve_all_for_session("session").unwrap();
        let (_, executor) = project_tools_with_terminals(
            "owner",
            "session",
            consent,
            ProjectToolOptions {
                file_backups: Some(crate::routes::project::Backups::default()),
                ..Default::default()
            },
        )
        .unwrap();
        let context = execution_context(root.clone());
        let edit = |tool: &'static str, input: Value| {
            let executor = &executor;
            let context = &context;
            async move {
                executor
                    .execute(tool, &input, context, ExecuteOptions::default())
                    .await
                    .unwrap()
            }
        };
        let write = json!({"path": "notes.md", "content": "gateway draft"});
        let patch = json!({
            "path": "notes.md", "search": "draft", "replace": "revision",
        });
        let result = edit("file.write", write.clone()).await;
        assert!(result.ok, "{}", result.message);
        let result = edit("file.patch", patch.clone()).await;
        assert!(result.ok, "{}", result.message);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "gateway revision");

        std::fs::write(&path, "contributors' draft").unwrap();
        for (tool, input) in [("file.patch", patch), ("file.write", write)] {
            let result = edit(tool, input).await;
            assert!(!result.ok, "{}", result.message);
            assert!(
                result
                    .message
                    .contains("changed after the last gateway edit")
            );
            assert_eq!(
                std::fs::read_to_string(&path).unwrap(),
                "contributors' draft"
            );
        }

        std::fs::remove_dir_all(&root).unwrap();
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
