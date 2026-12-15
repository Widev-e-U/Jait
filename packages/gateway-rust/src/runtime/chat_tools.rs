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
        email_tools::{self, EmailAttachmentProject, EmailToolContext, EmailTools},
        file_tools::{
            FileTool, create_file_list_tool, create_file_patch_tool, create_file_read_tool,
            create_file_stat_tool, create_file_write_tool, metadata,
        },
        filesystem_resolver::FileSystemResolver,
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
    collections::HashSet,
    num::{NonZeroU16, NonZeroUsize},
    path::{Path, PathBuf},
    rc::Rc,
    sync::{Arc, Mutex, Weak},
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
fn relative(root: &Path, requested: &str) -> Result<PathBuf, HostError> {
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
            let command = spec["command"].as_str().unwrap_or_default().to_owned();
            if spec["sudo"].as_bool() == Some(true) {
                return Err(HostError::Error(
                    "sudo commands are not available in chat".into(),
                ));
            }
            let execution = ctx.capabilities.execution();
            let maximum = if execution.origin
                == crate::security::consent_executor::ExecutionOrigin::Workflow
            {
                crate::tools::terminal_tools::MAX_COMMAND_TIMEOUT_MS as u64
            } else {
                120_000
            };
            let timeout = std::time::Duration::from_millis(
                spec["timeoutMs"].as_u64().unwrap_or(60_000).min(maximum),
            );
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
            if let Some(terminals) = terminals {
                let preferred = spec["terminalId"].as_str().filter(|id| !id.is_empty());
                let initial_wait = can_yield.then(|| {
                    std::time::Duration::from_millis(spec["yieldMs"].as_u64().unwrap_or(10_000))
                });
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
            let root = ctx.capabilities.execution().project_root.clone();
            let cancellation = ctx.capabilities.execution().cancellation.clone();
            let mut process = tokio::process::Command::new("sh");
            process
                .arg("-c")
                .arg(&command)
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
        })
    })
}

pub(super) fn turn_tool(definition: &Value, fallback: &str) -> TurnTool {
    TurnTool {
        name: definition["name"].as_str().unwrap_or(fallback).into(),
        description: definition["description"]
            .as_str()
            .unwrap_or_default()
            .into(),
        parameters: definition["parameters"].clone(),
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
            })
        })
    })
}

fn email_definitions() -> &'static [Value] {
    static DEFINITIONS: std::sync::LazyLock<Vec<Value>> =
        std::sync::LazyLock::new(|| match email_tools::metadata(true) {
            Value::Array(definitions) => definitions,
            _ => unreachable!("email metadata must be an array"),
        });
    &DEFINITIONS
}

#[derive(Clone)]
pub(crate) struct MailAndCalendarTools {
    pub calendar: Arc<CalendarTools>,
    pub email: EmailToolMount,
}

#[derive(Clone)]
pub(crate) struct EmailToolMount {
    tools: Arc<EmailTools>,
    paired_attachment: Option<(String, String, Arc<crate::ws::WsHub>)>,
    resolver: FileSystemResolver,
    surfaces: Arc<crate::surfaces::registry::SurfaceRegistry>,
}

impl EmailToolMount {
    pub(crate) fn new(
        auth: crate::routes::auth::AuthState,
        email: Arc<crate::services::email::EmailService>,
        root: std::path::PathBuf,
        surfaces: crate::surfaces::registry::SurfaceRegistry,
        hub: Weak<Mutex<Option<Arc<crate::ws::WsHub>>>>,
    ) -> Result<Self, String> {
        use crate::surfaces::filesystem::FileSystemSurfaceFactory;
        let lane = super::blocking::BlockingLane::new(std::num::NonZeroU16::new(4).unwrap());
        surfaces.register_if_absent(Arc::new(FileSystemSurfaceFactory::new(
            Default::default(),
            lane.clone(),
        )));
        let tools = Arc::new(EmailTools {
            email,
            // The common executor checks consent and revalidates the project.
            // Require a mailbox owner and an active owned session at dispatch too.
            authorize: Arc::new(move |_, owner, session| {
                let auth = auth.clone();
                Box::pin(async move {
                    let owner = owner
                        .filter(|id| !id.is_empty())
                        .ok_or("Authentication required")?;
                    let active = auth
                        .with_database(move |db| {
                            Ok(crate::services::sessions::SessionService::new(db)
                                .get(&session, Some(&owner))?
                                .is_some_and(|session| session.status.as_deref() == Some("active")))
                        })
                        .await
                        .map_err(|_| "Could not verify the email tool session")?;
                    active
                        .then_some(())
                        .ok_or_else(|| "Email tool session is unavailable".into())
                })
            }),
            ui: Some(Arc::new(move |session, owner, data| {
                let hub = hub.clone();
                Box::pin(async move {
                    let owner = owner.ok_or("Authentication required")?;
                    let hub = hub.upgrade().ok_or("Email page control is unavailable")?;
                    let slot = hub
                        .lock()
                        .map_err(|_| "Email page control is unavailable")?;
                    let hub = slot.as_ref().ok_or("Email page control is unavailable")?;
                    hub.send_ui_command(
                        &owner,
                        Some(&session),
                        json!({"command":"email.control","data":data}),
                    );
                    Ok(())
                })
            })),
        });
        Ok(Self {
            tools,
            paired_attachment: None,
            resolver: FileSystemResolver::new(root, lane)?,
            surfaces: Arc::new(surfaces),
        })
    }

    pub(crate) fn with_paired_attachment(
        mut self,
        root: String,
        node: String,
        hub: Arc<crate::ws::WsHub>,
    ) -> Self {
        self.paired_attachment = Some((root, node, hub));
        self
    }

    async fn execute(&self, name: &str, input: &Value, execution: &ToolExecutionContext) -> Value {
        let context = EmailToolContext {
            user_id: Some(execution.user_id.clone()),
            session_id: execution.session_id.clone(),
            cancellation: execution.cancellation.clone(),
            attachment_project: matches!(
                name,
                "email_draft_attachment_add" | "email_attachment_save"
            )
            .then(|| match &self.paired_attachment {
                Some((root, node, hub)) => EmailAttachmentProject::Paired {
                    root: root.clone(),
                    node: node.clone(),
                    hub: hub.clone(),
                },
                None => EmailAttachmentProject::Local {
                    root: execution.project_root.to_string_lossy().into_owned(),
                    registry: self.surfaces.clone(),
                    resolver: self.resolver.clone(),
                },
            }),
        };
        self.tools.execute(name, input, &context).await
    }
}

fn calendar_definitions() -> &'static [Value] {
    crate::tools::calendar::metadata()
        .as_array()
        .expect("calendar tool definitions must be an array")
}

fn rendered_result(out: Value) -> RegistryResult {
    RegistryResult {
        ok: out["ok"].clone(),
        message: Utf16Text::from(out["message"].as_str().unwrap_or_default().to_owned()),
        data: out.get("data").cloned(),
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
        write,
        terminal,
        list,
        patch,
        stat,
        links::metadata().clone(),
        catalog::metadata().clone(),
        meta_tools::list_metadata().clone(),
        meta_tools::search_metadata().clone(),
        project_tool_batch::definition(),
        project_skill_proposals::definition(),
        decision::metadata().clone(),
    ]
    .into_iter()
    .chain(cfg!(unix).then(|| crate::tools::terminal_execution::metadata().clone()))
    .chain(messenger_definitions().cloned())
    .chain(calendar_definitions().iter().cloned())
    .chain(email_definitions().iter().cloned())
    .chain(
        crate::tools::homeassistant_tools::metadata()
            .as_array()
            .into_iter()
            .flatten()
            .cloned(),
    )
    .collect())
}

/// Recheck session and project authority after consent, immediately before dispatch.
/// This does not serialize project changes with the effect itself.
pub(crate) fn enforce_session_authority(
    executor: &mut Arc<ConsentAwareExecutor>,
    auth: crate::routes::auth::AuthState,
    default_root: std::path::PathBuf,
) {
    Arc::get_mut(executor)
        .expect("new executor must be uniquely owned")
        .set_effect_authority(session_effect_authority(auth, default_root));
}

pub(crate) fn enforce_turn_authority(
    executor: &mut Arc<ConsentAwareExecutor>,
    auth: crate::routes::auth::AuthState,
    default_root: std::path::PathBuf,
    selection: &crate::routes::chat::TurnSelection,
) {
    let project = session_effect_authority(auth.clone(), default_root);
    Arc::get_mut(executor)
        .expect("new executor must be uniquely owned")
        .set_effect_authority(turn_effect_authority(auth, project, Some(selection)));
}

/// Keep the caller's project checks, including any pinned project ID, when
/// rechecking the saved agent after consent on a provider tool request.
pub(crate) fn turn_effect_authority(
    auth: crate::routes::auth::AuthState,
    project: crate::security::consent_executor::EffectAuthority,
    selection: Option<&crate::routes::chat::TurnSelection>,
) -> crate::security::consent_executor::EffectAuthority {
    let Some(binding) = selection.and_then(|s| s.persona_binding.clone()) else {
        return project;
    };
    let admitted = selection.and_then(|s| s.handoff.clone());
    Arc::new(move |ctx| {
        let check = project(ctx);
        let auth = auth.clone();
        let owner = ctx.user_id.clone();
        let session = ctx.session_id.clone();
        let binding = binding.clone();
        let grant = admitted.clone();
        Box::pin(async move {
            check.await?;
            if auth
                .with_database(move |db| {
                    Ok(binding.current(db, &owner, &session, grant.as_ref())?)
                })
                .await
                .unwrap_or(false)
            {
                Ok(())
            } else {
                Err("Agent permissions changed during this turn".to_owned())
            }
        })
    })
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
                    Ok(crate::services::projects::local_execution_allowed(
                        db,
                        &owner,
                        session.project_id.as_deref(),
                    )?)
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
    pub questions: Option<crate::services::input_requests::UserQuestionService>,
    pub question_resume: Option<crate::services::input_requests::QuestionResume>,
    pub disabled_tools: HashSet<String>,
    pub terminals: Option<super::chat_terminal::ChatTerminals>,
    pub proposal_db: Option<crate::db::worker::DatabaseWorker>,
    pub notify: Option<super::team_chat_mount::notify::Bound>,
    pub decision_db: Option<crate::db::worker::DatabaseWorker>,
    pub messenger: Option<Arc<MessengerBridge>>,
    pub floorplan: Option<Arc<crate::tools::floorplan_tools::FloorplanTools>>,
    pub homeassistant: Option<Arc<super::homeassistant::HomeAssistant>>,
    pub plan_db: Option<crate::db::worker::DatabaseWorker>,
    pub calendar: Option<Arc<CalendarTools>>,
    pub email: Option<EmailToolMount>,
    pub allowed_tools: Option<&'a HashSet<String>>,
    /// Origin session of a stored team handoff: consent prompts and approve-all
    /// lookups are keyed to it, and supervised handoffs suppress approve-all.
    pub consent_session_id: Option<String>,
    pub supervised_team_handoff: bool,
}

async fn run_decision(
    database: crate::db::worker::DatabaseWorker,
    owner: String,
    input: Value,
) -> Value {
    static ENGINE: std::sync::OnceLock<Option<SystemOne>> = std::sync::OnceLock::new();
    let Some(engine) = ENGINE.get_or_init(|| {
        HttpDecisionTransport::new(1 << 20)
            .ok()
            .map(|http| SystemOne::new(Arc::new(http)))
    }) else {
        return decision::failure("unavailable", None);
    };
    let Ok(keys) = database
        .run(move |db| Ok(UserService::new(db).get_settings(&owner)?.api_keys))
        .await
    else {
        return decision::failure("unavailable", None);
    };
    let keys = keys.into_iter().collect();
    decision::evaluate(&input, Some(&keys), None, engine).await
}

/// The project tools, with `terminal.run` in the session's terminal when `terminals` is set.
pub(crate) fn project_tools_with_terminals(
    user_id: &str,
    session_id: &str,
    consent: ConsentManager,
    options: ProjectToolOptions<'_>,
) -> Result<(Vec<TurnTool>, Arc<ConsentAwareExecutor>), String> {
    let ProjectToolOptions {
        questions,
        question_resume,
        mut disabled_tools,
        terminals,
        proposal_db,
        decision_db,
        notify,
        messenger,
        floorplan,
        homeassistant,
        plan_db,
        calendar,
        email,
        allowed_tools,
        consent_session_id,
        supervised_team_handoff,
    } = options;
    let read_definition = metadata("read")
        .ok_or("file.read definition missing")?
        .clone();
    let write_definition = metadata("write")
        .ok_or("file.write definition missing")?
        .clone();
    let terminal_definition = TerminalTools::<Ctx>::metadata()
        .as_array()
        .and_then(|a| a.iter().find(|e| e["name"] == "terminal.run"))
        .ok_or("terminal.run definition missing")?
        .clone();
    let list_definition = metadata("list")
        .ok_or("file.list definition missing")?
        .clone();
    let patch_definition = metadata("patch")
        .ok_or("file.patch definition missing")?
        .clone();
    let stat_definition = metadata("stat")
        .ok_or("file.stat definition missing")?
        .clone();
    let mut turn_tools = vec![
        turn_tool(&read_definition, "file.read"),
        turn_tool(&write_definition, "file.write"),
        turn_tool(&terminal_definition, "terminal.run"),
        turn_tool(&list_definition, "file.list"),
        turn_tool(&patch_definition, "file.patch"),
        turn_tool(&stat_definition, "file.stat"),
        turn_tool(links::metadata(), "jait.link"),
        turn_tool(catalog::metadata(), "jait.catalog"),
        turn_tool(meta_tools::list_metadata(), "tools.list"),
        turn_tool(meta_tools::search_metadata(), "tools.search"),
        turn_tool(&project_tool_batch::definition(), project_tool_batch::NAME),
    ];
    if terminals.is_some() {
        turn_tools.push(turn_tool(
            crate::tools::terminal_execution::metadata(),
            "terminal.execution",
        ));
    }
    if decision_db.is_some() {
        turn_tools.push(turn_tool(decision::metadata(), "decision.evaluate"));
    }
    if calendar.is_some() {
        turn_tools.extend(
            calendar_definitions()
                .iter()
                .map(|definition| turn_tool(definition, "")),
        );
    }
    let has_email = email.is_some();
    if has_email {
        turn_tools.extend(
            email_definitions()
                .iter()
                .map(|definition| turn_tool(definition, "")),
        );
    }
    if notify.is_some() {
        turn_tools.push(turn_tool(
            &super::team_chat_mount::notify::definition(),
            "user.notify",
        ));
    }
    let homeassistant_definitions = match &homeassistant {
        Some(_) => crate::tools::homeassistant_tools::metadata()
            .as_array()
            .cloned()
            .ok_or("Home Assistant tool definitions must be an array")?,
        None => Vec::new(),
    };
    turn_tools.extend(
        homeassistant_definitions
            .iter()
            .map(|definition| turn_tool(definition, "")),
    );
    if floorplan.is_some() {
        if let Value::Array(definitions) = crate::tools::floorplan_tools::metadata() {
            turn_tools.extend(
                definitions
                    .iter()
                    .map(|definition| turn_tool(definition, "")),
            );
        }
    }
    if plan_db.is_some() {
        turn_tools.push(turn_tool(
            &crate::tools::plan_tools::metadata()
                .as_array()
                .and_then(|a| a.iter().find(|e| e["name"] == "plan.create").cloned())
                .unwrap_or_else(|| json!({"name": "plan.create"})),
            "plan.create",
        ));
    }
    let question_context = crate::tools::user_ask::AskContext {
        session_id: session_id.to_owned(),
        user_id: Some(user_id.to_owned()),
        requested_by: None,
        resume: question_resume,
    };
    if questions.is_some() {
        turn_tools.push(turn_tool(crate::tools::user_ask::metadata(), "user.ask"));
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
    let terminal_definition_for_registry = terminal_definition.clone();
    let (handle_tx, handle_rx) = std::sync::mpsc::channel();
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
                    read_definition,
                    execute_port(Rc::new(create_file_read_tool(host_port()))),
                );
                registry.register(
                    write_definition,
                    execute_port(Rc::new(create_file_write_tool(host_port()))),
                );
                registry.register(
                    list_definition,
                    execute_port(Rc::new(create_file_list_tool(host_port()))),
                );
                registry.register(
                    patch_definition,
                    execute_port(Rc::new(create_file_patch_tool(host_port()))),
                );
                registry.register(
                    stat_definition,
                    execute_port(Rc::new(create_file_stat_tool(host_port()))),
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
                let terminal = Rc::new(TerminalTools::new(terminal_port(terminals)));
                registry.register(
                    terminal_definition_for_registry,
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
                                    })
                                })
                            }
                        }));
                    }
                }
                if let Some(notify)=notify {
                    registry.register(super::team_chat_mount::notify::definition(), Rc::new(move |_,input,ctx|{
                        let notify=notify.clone(); let execution=ctx.capabilities.execution().clone();let input=input.value();
                        Box::pin(async move {Ok(rendered_result(notify.execute(input,execution).await))})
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
                                    result = run_decision(database, owner, input) => result,
                                };
                                Ok(RegistryResult {
                                    ok: result["ok"].clone(),
                                    message: Utf16Text::from(result["message"].as_str().unwrap_or_default().to_owned()),
                                    data: result.get("data").cloned(),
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
                                })
                            })
                        }),
                    );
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
                if let Some(email) = email {
                    for definition in email_definitions() {
                        let email = email.clone();
                        registry.register(
                            definition.clone(),
                            Rc::new(move |definition, input, ctx| {
                                let email = email.clone();
                                let name = definition["name"].as_str().unwrap_or_default().to_owned();
                                let input = input.value();
                                let execution = ctx.capabilities.execution().clone();
                                Box::pin(async move {
                                    Ok(rendered_result(email.execute(&name, &input, &execution).await))
                                })
                            }),
                        );
                    }
                }
                if let Some(homeassistant) = homeassistant {
                    for definition in homeassistant_definitions {
                        let tools = homeassistant.clone();
                        let name = definition["name"].as_str().unwrap_or_default().to_owned();
                        registry.register(definition, Rc::new(move |_definition, input, ctx| {
                            let tools = tools.clone();
                            let name = name.clone();
                            let input = input.value();
                            let execution = ctx.capabilities.execution().clone();
                            Box::pin(async move {
                                Ok(rendered_result(tools.execute(&name, &input, &execution).await))
                            })
                        }));
                    }
                }
                if let Some(floorplan_tools) = floorplan {
                    if let Value::Array(definitions) =
                        crate::tools::floorplan_tools::metadata()
                    {
                        for definition in definitions {
                            let tools = floorplan_tools.clone();
                            let name =
                                definition["name"].as_str().unwrap_or_default().to_owned();
                            registry.register(
                                definition.clone(),
                                Rc::new(move |_definition, input, ctx| {
                                    let tools = tools.clone();
                                    let name = name.clone();
                                    let input = input.value();
                                    let execution = ctx.capabilities.execution().clone();
                                    Box::pin(async move {
                                        let context =
                                            crate::tools::floorplan_tools::FloorplanContext {
                                                user_id: Some(execution.user_id.clone()),
                                                session_id: Some(execution.session_id.clone()),
                                                project_root: Some(
                                                    execution
                                                        .project_root
                                                        .to_string_lossy()
                                                        .into_owned(),
                                                ),
                                            };
                                        Ok(rendered_result(
                                            tools.execute(&name, &input, &context).await,
                                        ))
                                    })
                                }),
                            );
                        }
                    }
                }
                if let Some(db) = plan_db {
                    let definition = crate::tools::plan_tools::metadata()
                        .as_array()
                        .and_then(|a| a.iter().find(|e| e["name"] == "plan.create").cloned())
                        .unwrap_or_else(|| json!({"name": "plan.create"}));
                    registry.register(
                        definition,
                        Rc::new(move |_definition, input, ctx| {
                            let db = db.clone();
                            let input = input.value();
                            let execution = ctx.capabilities.execution().clone();
                            Box::pin(async move {
                                let project_root =
                                    execution.project_root.to_string_lossy().into_owned();
                                let user_id = Some(execution.user_id.clone());
                                let out = db
                                    .run::<Value>(move |connection| {
                                        let context =
                                            crate::tools::plan_tools::PlanToolContext {
                                                user_id,
                                                project_root,
                                            };
                                        match crate::tools::plan_tools::execute_plan_create(
                                            connection,
                                            &input,
                                            &context,
                                            None,
                                        ) {
                                            Ok(value) => Ok::<Value, crate::db::worker::OperationError>(
                                                value,
                                            ),
                                            Err(message) => Ok(json!({
                                                "ok": false,
                                                "message": message,
                                            })),
                                        }
                                    })
                                    .await
                                    .unwrap_or_else(|error| {
                                        json!({
                                            "ok": false,
                                            "message": format!("Database operation failed: {error}"),
                                        })
                                    });
                                Ok(rendered_result(out))
                            })
                        }),
                    );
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
                let (owner, handle) =
                    RegistryOwner::new(registry, None, NonZeroUsize::new(8).unwrap());
                let _ = handle_tx.send(handle);
                owner.run().await;
            });
        })
        .map_err(|e| e.to_string())?;
    let handle = handle_rx
        .recv()
        .map_err(|_| "tool registry failed to start")?;
    let delegate: ToolDelegate = consent_delegate(handle);
    let permissions = project_permissions(has_email, messenger_definitions.into_iter())
        .into_iter()
        .map(|permission| (permission.tool_name.clone(), permission))
        .collect();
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
    .with_disabled_tools(disabled_tools)
    .with_allowed_tools(allowed_tools.cloned())
    .with_consent_session(consent_session_id.clone())
    .with_supervised_team_handoff(supervised_team_handoff);
    Ok((turn_tools, Arc::new(executor)))
}

#[cfg(test)]
mod question_integration_tests {
    use super::*;
    use crate::security::consent_executor::{
        ExecuteOptions, ExecutionOrigin, RuntimeMode, ToolExecutionContext,
    };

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

pub(crate) fn default_project_permissions() -> Vec<ToolPermission> {
    project_permissions(true, messenger_definitions())
}

fn project_permissions<'a>(
    has_email: bool,
    messenger_definitions: impl Iterator<Item = &'a Value>,
) -> Vec<ToolPermission> {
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
            "user.notify",
            ConsentLevel::None,
            Risk::Low,
            "Send a saved agent update to the owner",
        ),
        permission(
            "user.ask",
            ConsentLevel::None,
            Risk::Low,
            "Ask the user a question",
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
    permissions.extend(calendar_definitions().iter().filter_map(|definition| {
        let name = definition["name"].as_str()?;
        Some(permission(
            name,
            ConsentLevel::Once,
            Risk::Low,
            definition["description"].as_str().unwrap_or_default(),
        ))
    }));
    if has_email {
        permissions.extend(email_definitions().iter().filter_map(|definition| {
            let name = definition["name"].as_str()?;
            let risk = match definition["risk"].as_str() {
                Some("low") => Risk::Low,
                Some("medium") => Risk::Medium,
                _ => Risk::High,
            };
            Some(permission(
                name,
                if definition["defaultConsentLevel"] == "always" {
                    ConsentLevel::Always
                } else {
                    ConsentLevel::Once
                },
                risk,
                definition["description"].as_str().unwrap_or_default(),
            ))
        }));
    }
    permissions.extend(messenger_definitions.map(|definition| {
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
    permissions
}
