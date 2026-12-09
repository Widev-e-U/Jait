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
//! `file.list` and `file.stat` need no consent; `file.patch` replaces the first match in an existing file and
//! waits for approval like `file.write`. Background and sudo commands are refused.
use super::chat_turn::TurnTool;
use crate::{
    contracts::bounded_json::Utf16Text,
    security::{
        consent_executor::{
            ConsentAwareExecutor, ConsentExecutorOptions, ExecutionOrigin, ToolDelegate, ToolTrust,
        },
        consent_manager::ConsentManager,
        contracts::Risk,
        path_guard::PathGuard,
        tool_permissions::{ConsentLevel, ToolPermission},
    },
    tools::{
        catalog::{self, CatalogTool, NativeCatalog},
        core_io::{HostError, HostPort},
        core_jait::JaitPort,
        file_tools::{
            FileTool, create_file_list_tool, create_file_patch_tool, create_file_read_tool,
            create_file_stat_tool, create_file_write_tool, metadata,
        },
        meta_tools,
        registry::{ExecutePort, RegistryContext, RegistryResult, ToolRegistry},
        registry_authority::RegistryAuthority,
        registry_owner::{RegistryOwner, consent_delegate},
        terminal_tools::TerminalTools,
    },
};
use futures_util::future::BoxFuture;
use serde_json::{Value, json};
use std::{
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
            if spec["sudo"].as_bool() == Some(true) || spec["background"].as_bool() == Some(true) {
                return Err(HostError::Error(
                    "sudo and background commands are not available in chat".into(),
                ));
            }
            let timeout = std::time::Duration::from_millis(
                spec["timeoutMs"].as_u64().unwrap_or(60_000).min(120_000),
            );
            if let Some(terminals) = terminals {
                let preferred = spec["terminalId"].as_str().filter(|id| !id.is_empty());
                return terminals
                    .run(ctx.capabilities.execution(), &command, preferred, timeout)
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

fn turn_tool(definition: &Value, fallback: &str) -> TurnTool {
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

fn calendar_definitions() -> &'static [Value] {
    crate::tools::calendar::metadata()
        .as_array()
        .expect("calendar tool definitions must be an array")
}

fn calendar_definition(name: &str) -> &'static Value {
    calendar_definitions()
        .iter()
        .find(|definition| definition["name"] == name)
        .expect("embedded calendar tool definition")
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
    Ok(vec![
        read,
        write,
        terminal,
        list,
        patch,
        stat,
        crate::tools::links::metadata().clone(),
        catalog::metadata().clone(),
        meta_tools::list_metadata().clone(),
        meta_tools::search_metadata().clone(),
    ]
    .into_iter()
    .chain(calendar_definitions().iter().cloned())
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
        .set_effect_authority(Arc::new(move |ctx| {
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
                        if current_root != root {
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
        }));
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
    project_tools_with_services(
        user_id,
        session_id,
        consent,
        questions,
        disabled_tools,
        None,
        None,
    )
}

/// The project tools and the services that back their registered effects.
pub(crate) fn project_tools_with_services(
    user_id: &str,
    session_id: &str,
    consent: ConsentManager,
    questions: Option<crate::services::input_requests::UserQuestionService>,
    disabled_tools: HashSet<String>,
    terminals: Option<super::chat_terminal::ChatTerminals>,
    calendar: Option<Arc<crate::tools::calendar::CalendarTools>>,
) -> Result<(Vec<TurnTool>, Arc<ConsentAwareExecutor>), String> {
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
        turn_tool(crate::tools::links::metadata(), "jait.link"),
        turn_tool(catalog::metadata(), "jait.catalog"),
        turn_tool(meta_tools::list_metadata(), "tools.list"),
        turn_tool(meta_tools::search_metadata(), "tools.search"),
    ];
    if calendar.is_some() {
        turn_tools.extend([
            turn_tool(calendar_definition("calendar_list"), "calendar_list"),
            turn_tool(calendar_definition("calendar_events"), "calendar_events"),
        ]);
    }
    let question_context = crate::tools::user_ask::AskContext {
        session_id: session_id.to_owned(),
        user_id: Some(user_id.to_owned()),
        requested_by: None,
    };
    if questions.is_some() {
        turn_tools.push(turn_tool(crate::tools::user_ask::metadata(), "user.ask"));
    }
    turn_tools
        .retain(|tool| !crate::tools::tool_names::is_tool_disabled(&tool.name, &disabled_tools));
    let catalog_disabled = disabled_tools.clone();
    let list_disabled = disabled_tools.clone();
    let search_disabled = disabled_tools.clone();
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
                registry.register(
                    crate::tools::links::metadata().clone(),
                    Rc::new(|_definition, input, _ctx| {
                        let out = crate::tools::links::render_link(&input.value());
                        Box::pin(async move { Ok(rendered_result(out)) })
                    }),
                );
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
                if let Some(questions) = questions {
                    registry.register(
                        crate::tools::user_ask::metadata().clone(),
                        Rc::new(move |_definition, input, ctx| {
                            let questions = questions.clone();
                            let mut context = question_context.clone();
                            if ctx.capabilities.execution().origin == ExecutionOrigin::Mcp {
                                context.requested_by = Some("mcp-client".into());
                            }
                            let input = input.value();
                            Box::pin(async move {
                                let out = match serde_json::from_value(input) {
                                    Ok(input) => {
                                        crate::tools::user_ask::execute(&questions, input, &context)
                                            .await
                                    }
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
                                    ctx.capabilities.execution().origin == ExecutionOrigin::Mcp;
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
                                    ctx.capabilities.execution().origin == ExecutionOrigin::Mcp;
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
                                    ExecutionOrigin::Mcp => json!({"requestedBy":"mcp-client"}),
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
    let permission = |name: &str, consent_level, risk, description: &str| {
        (
            name.to_owned(),
            ToolPermission {
                tool_name: name.into(),
                consent_level,
                risk,
                allowed_commands: None,
                denied_commands: None,
                allowed_paths: None,
                denied_paths: None,
                description: description.into(),
            },
        )
    };
    let executor = ConsentAwareExecutor::new(
        ConsentExecutorOptions {
            user_id: user_id.into(),
            session_id: session_id.into(),
            permissions: HashMap::from([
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
            ]),
            session_approvals: Default::default(),
            profile_name: None,
            max_concurrent: NonZeroU16::new(4).unwrap(),
        },
        consent,
        Arc::new(NoTrust),
        delegate,
    )
    .with_disabled_tools(disabled_tools);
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
