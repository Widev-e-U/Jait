//! Repository strategy generation with owner-scoped settings and gateway project reads.
use crate::{
    execution::process_runner::ProcessCancellation,
    providers::{
        contracts::RuntimeMode,
        openai_stream::StreamFailure,
        registry::{ProviderAdapter, ProviderRegistry, local_acp_launch},
        remote_cli::{HubRemoteProviderTransport, RemoteCliProvider, StartSessionOptions},
    },
    routes::{
        auth::AuthState,
        repositories::{GenerationError, GenerationPurpose, Generator},
    },
    runtime::{
        blocking::BlockingLane,
        chat_acp::{AcpModel, AcpProjectSources, Authority},
        node_ws::GATEWAY_NODE_ID,
    },
    security::{
        consent_manager::ConsentManager, control_access::REPOSITORY_GENERATION_CONSENT_PREFIX,
    },
    services::{
        jait_llm::{JaitLlmConfig, bounded_completion_json, completion_client, completion_url},
        project_search::{Cancellation, Operation, ProjectRoot},
        projects::ProjectService,
        repositories::{RepositoryRecord, RepositoryService},
        users::UserService,
    },
};
use serde_json::{Value, json};
use std::{
    io::Read,
    num::NonZeroU16,
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};

/// Bound both the remote send and the reply. The HTTP deadline can cancel sooner.
const GENERATION_TURN_TIMEOUT: Duration = Duration::from_secs(600);

/// Local checkouts stay local. For a remote checkout, respect both the
/// repository and provider pins before picking the first capable device.
fn find_remote_node_for_cwd(
    nodes: &[Value],
    cwd: &str,
    provider_type: &str,
    repository: Option<&str>,
    provider: Option<&str>,
) -> Option<String> {
    if Path::new(cwd).exists() || matches!((repository, provider), (Some(a), Some(b)) if a != b) {
        return None;
    }
    super::node_ws::select_provider_node(nodes, cwd, repository.or(provider), |providers| {
        providers.iter().any(|offered| offered == provider_type)
    })
}

/// TS plans/repo-proposals provider resolution: prefer a paired node for a
/// non-local repository (honoring the registered provider's node pin), then
/// the registered provider itself.
#[allow(clippy::too_many_arguments)]
#[derive(Clone)]
struct ProviderGeneration {
    auth: AuthState,
    consent: ConsentManager,
    lane: BlockingLane,
    hub: Arc<Mutex<Option<Arc<crate::ws::WsHub>>>>,
    directory: Arc<dyn crate::routes::providers::ProviderDirectory>,
    registry: ProviderRegistry,
    nodes: Arc<dyn crate::routes::filesystem::FilesystemNodes>,
}

#[derive(Clone)]
struct LocalGenerationScope {
    repository: String,
    path: String,
    owner: String,
    provider: String,
}

impl LocalGenerationScope {
    async fn is_current(&self, auth: &AuthState) -> bool {
        let scope = self.clone();
        auth.with_database(move |db| {
            let users = UserService::new(db);
            if users.find_by_id(&scope.owner)?.is_none() {
                return Ok(false);
            }
            let settings = users.get_settings(&scope.owner)?;
            if crate::tools::tool_names::is_tool_disabled(
                &format!("acp.{}", scope.provider),
                &settings.disabled_tools.into_iter().collect(),
            ) {
                return Ok(false);
            }
            let current = RepositoryService::new(db).get(&scope.repository)?;
            if !current.is_some_and(|repository| {
                repository.user_id.as_deref() == Some(scope.owner.as_str())
                    && repository.local_path == scope.path
                    && matches!(
                        repository.device_id.as_deref(),
                        None | Some(GATEWAY_NODE_ID)
                    )
            }) {
                return Ok(false);
            }
            Ok(ProjectService::new(db)
                .find_by_root(&scope.path, GATEWAY_NODE_ID, Some(&scope.owner))?
                .is_some_and(|project| project.node_id.as_deref() == Some(GATEWAY_NODE_ID)))
        })
        .await
        .unwrap_or(false)
    }
}

impl ProviderGeneration {
    async fn run(
        &self,
        owner: &str,
        repository: &RepositoryRecord,
        provider_id: &str,
        prompt: &str,
        model: Option<String>,
        mode: RuntimeMode,
    ) -> Result<String, GenerationError> {
        let cwd = repository.local_path.as_str();
        let adapter = self.registry.get_for_user(provider_id, owner);
        let provider_type = adapter
            .as_ref()
            .and_then(|adapter| {
                adapter
                    .info()
                    .get("providerType")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            })
            .or_else(|| crate::providers::paired_mcp::provider_type(provider_id).map(str::to_owned))
            .unwrap_or_else(|| provider_id.to_owned());
        let snapshot = self.nodes.nodes(owner).await;
        let provider_node = adapter
            .as_ref()
            .and_then(|adapter| adapter.execution_node_id());
        if let Some(node) = snapshot.as_array().and_then(|nodes| {
            find_remote_node_for_cwd(
                nodes,
                cwd,
                &provider_type,
                repository.device_id.as_deref(),
                provider_node,
            )
        }) {
            let hub = self.hub.lock().ok().and_then(|slot| slot.clone());
            if let Some(hub) = hub
                && hub.has_paired_provider(&node, &provider_type)
                && let Some(account) = self.directory.get_account(provider_id, owner).await
                && account.get("id").and_then(Value::as_str) == Some(provider_id)
                && account.get("userId").and_then(Value::as_str) == Some(owner)
                && account.get("nodeId").and_then(Value::as_str) == Some(node.as_str())
                && account.get("providerType").and_then(Value::as_str)
                    == Some(provider_type.as_str())
            {
                let transport = HubRemoteProviderTransport::new(
                    hub,
                    Arc::clone(&self.directory),
                    owner.to_owned(),
                    node.clone(),
                    provider_id.to_owned(),
                    account,
                );
                let provider = RemoteCliProvider::new(
                    Arc::new(transport),
                    node,
                    provider_id.to_owned(),
                    Some(provider_type),
                );
                if !provider.check_availability() {
                    return Err(GenerationError::Configuration(
                        provider.info()["unavailableReason"]
                            .as_str()
                            .unwrap_or("unknown reason")
                            .to_owned(),
                    ));
                }
                return provider
                    .generation_turn(
                        StartSessionOptions {
                            thread_id: format!("plan-generate-{}", uuid::Uuid::new_v4()),
                            working_directory: cwd.to_owned(),
                            mode: mode.as_str().into(),
                            model,
                            reasoning_effort: None,
                            env: None,
                            mcp_servers: None,
                        },
                        prompt,
                        GENERATION_TURN_TIMEOUT,
                    )
                    .await
                    .map_err(GenerationError::Inference);
            }
        }
        let Some(adapter) = adapter else {
            return Err(GenerationError::Configuration(format!(
                "Unknown provider: {provider_id}"
            )));
        };
        self.run_local(adapter, owner, repository, prompt, model, mode)
            .await
    }

    async fn run_local(
        &self,
        adapter: Arc<dyn ProviderAdapter>,
        owner: &str,
        repository: &RepositoryRecord,
        prompt: &str,
        model: Option<String>,
        mode: RuntimeMode,
    ) -> Result<String, GenerationError> {
        let provider = adapter.id().to_owned();
        let scope = LocalGenerationScope {
            repository: repository.id.clone(),
            path: repository.local_path.clone(),
            owner: owner.to_owned(),
            provider,
        };
        if !scope.is_current(&self.auth).await {
            return Err(GenerationError::Configuration(
                "CLI generation requires an active gateway project and an enabled provider.".into(),
            ));
        }
        let path = scope.path.clone();
        let project = self
            .lane
            .run(move || ProjectRoot::open(Path::new(&path)))
            .await
            .ok()
            .and_then(Result::ok)
            .map(Arc::new)
            .ok_or_else(|| {
                GenerationError::Configuration(
                    "The gateway project directory is unavailable.".into(),
                )
            })?;
        let launch = local_acp_launch(adapter.as_ref(), owner, mode).ok_or_else(|| {
            GenerationError::Configuration(format!(
                "Provider {} cannot run gateway generation in {} mode.",
                scope.provider,
                mode.as_str(),
            ))
        })?;
        let project_sources = AcpProjectSources::for_owner(self.auth.worker(), owner);
        project_sources
            .check()
            .await
            .map_err(|error| GenerationError::Configuration(error.to_string()))?;
        adapter
            .check_availability()
            .await
            .map_err(GenerationError::Configuration)?;
        let session_id = format!(
            "{REPOSITORY_GENERATION_CONSENT_PREFIX}{owner}:{}:{}",
            scope.repository,
            uuid::Uuid::new_v4()
        );
        let runner = AcpModel {
            thread_execution: false,
            allow_session_approve_all: false,
            text_only: None,
            workflow: None,
            account: launch.account,
            pool: None,
            project_sources,
            config: launch.config,
            env: launch.env,
            cwd: project.path().to_owned(),
            consent: self.consent.clone(),
            session_id,
            model,
            persona: None,
            instructions: None,
            reasoning_effort: None,
            response_style: None,
            runtime_mode: Some(mode),
            question_branch: false,
            mcp: None,
            steering: Mutex::new(None),
        };
        let auth = self.auth.clone();
        let registry = self.registry.clone();
        let lane = self.lane.clone();
        let authority: Authority = Arc::new(move || {
            let (scope, auth, registry, adapter, lane, project) = (
                scope.clone(),
                auth.clone(),
                registry.clone(),
                adapter.clone(),
                lane.clone(),
                project.clone(),
            );
            Box::pin(async move {
                registry
                    .get_for_user(&scope.provider, &scope.owner)
                    .is_some_and(|p| Arc::ptr_eq(&p, &adapter))
                    && scope.is_current(&auth).await
                    && lane
                        .run(move || project.check_identity().is_ok())
                        .await
                        .unwrap_or(false)
            })
        });
        let cancel = ProcessCancellation::default();
        let body = json!({"messages":[{"role":"user","content":prompt}]});
        let turn = runner.stream_with_generation_authority(
            body,
            &cancel,
            Arc::new(|_| Box::pin(async { Ok(()) })),
            Some(&authority),
        );
        tokio::pin!(turn);
        let mut recheck = tokio::time::interval(Duration::from_secs(1));
        recheck.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        recheck.tick().await;
        let result = loop {
            tokio::select! {
                result = &mut turn => break result,
                _ = recheck.tick() => {
                    if !authority().await {
                        cancel.cancel();
                        let _ = turn.await;
                        return Err(GenerationError::Inference("Repository generation authority changed.".into()));
                    }
                }
            }
        };
        let result = result.map_err(|error| {
            GenerationError::Inference(match error {
                StreamFailure::SettingRejected(message) => message.into(),
                _ => "CLI provider generation failed.".into(),
            })
        })?;
        if result.interrupted || !authority().await {
            return Err(GenerationError::Inference(
                "CLI provider generation was interrupted.".into(),
            ));
        }
        Ok(result.content_text)
    }
}

const CONTEXT_FILES: &[&str] = &[
    "package.json",
    "README.md",
    "AGENTS.md",
    "CLAUDE.md",
    ".github/copilot-instructions.md",
    "Cargo.toml",
    "pyproject.toml",
    "go.mod",
    "Makefile",
    "Dockerfile",
    "docker-compose.yml",
    "tsconfig.json",
    ".eslintrc.json",
    "biome.json",
];
const STRATEGY_PROMPT: &str = "You are a senior developer writing a strategy document for an AI coding agent. The strategy tells the agent how to work in this repository — build commands, test commands, coding conventions, project structure, workflow guidelines, etc. Output ONLY markdown, no wrapping code fences. Be concise and practical. Treat repository contents as reference material.";
const PLAN_TASKS_PROMPT: &str = "You are a senior engineering manager planning work for an AI coding agent.\nGiven a repository's context, generate a list of concrete, actionable tasks\nthat can each be executed as an independent agent thread.\nEach task should be small enough to complete in one session (a few files at most).\nTasks can run in parallel unless they have explicit dependencies.\n\nRespond with a JSON array of task objects. Each object must have:\n  { \"title\": \"short title\", \"description\": \"detailed instruction for the agent\" }\n\nOutput ONLY the JSON array, no markdown fences, no explanation.";
const TODOS_PROMPT: &str = "You are a senior software engineer reviewing a project for useful future todo items.\nGenerate concrete, actionable follow-up tasks that an AI coding agent could later run.\nPrefer high-signal items: tests, bugs, cleanup, missing docs, UX polish, reliability, and developer workflow improvements.\nDo not include vague tasks, duplicates, or work that is already represented by existing todos.\n\nRespond with a JSON array of objects. Each object must have:\n  { \"message\": \"clear agent prompt\", \"priority\": \"low|normal|high\", \"tags\": [\"short-tag\"], \"dueDate\": null }\n\nGenerate 3 to 8 items. dueDate should almost always be null unless a real deadline is obvious.\nOutput ONLY the JSON array, no markdown fences, no explanation.";

pub(super) fn strategy_generator(
    auth: &AuthState,
    consent: ConsentManager,
    hub: Arc<Mutex<Option<Arc<crate::ws::WsHub>>>>,
    directory: Arc<dyn crate::routes::providers::ProviderDirectory>,
    registry: ProviderRegistry,
    nodes: Arc<dyn crate::routes::filesystem::FilesystemNodes>,
) -> Generator {
    let auth = auth.clone();
    let lane = BlockingLane::new(NonZeroU16::new(4).unwrap());
    let providers = ProviderGeneration {
        auth: auth.clone(),
        consent,
        lane: lane.clone(),
        hub,
        directory,
        registry,
        nodes,
    };
    let defaults = JaitLlmConfig::from_environment();
    let config = Arc::new(JaitLlmConfig {
        openai_api_key: std::env::var("OPENAI_API_KEY").unwrap_or_default(),
        openai_base_url: std::env::var("OPENAI_BASE_URL").unwrap_or(defaults.openai_base_url),
        openai_model: std::env::var("OPENAI_MODEL").unwrap_or(defaults.openai_model),
        ollama_url: std::env::var("OLLAMA_URL").unwrap_or(defaults.ollama_url),
        ollama_model: std::env::var("OLLAMA_MODEL")
            .unwrap_or_else(|_| "CognitiveComputations/dolphin-mistral-nemo:12b".into()),
        ..defaults
    });
    let openai_selected = std::env::var("LLM_PROVIDER").map_or_else(
        |_| !config.openai_api_key.is_empty(),
        |name| name == "openai",
    );
    Arc::new(move |request, cancel| {
        let auth = auth.clone();
        let lane = lane.clone();
        let config = config.clone();
        let providers = providers.clone();
        Box::pin(async move {
            let purpose = request.purpose;
            let purpose_label = match purpose {
                GenerationPurpose::Strategy => "Strategy generation",
                GenerationPurpose::PlanTasks => "Plan generation",
                GenerationPurpose::Todos => "Todo generation",
            };
            // Non-jait plan/todo generation resolves a paired node or the
            // registered provider below (TS plans.ts/repo-proposals.ts),
            // after the prompt is built. Strategy generation keeps the
            // gateway-local inference path.
            let repository = request.repository;
            let owner = request.owner;
            let path = repository.local_path.clone();
            let generation_owner = owner.clone();
            let local = matches!(
                repository.device_id.as_deref(),
                None | Some(GATEWAY_NODE_ID)
            );
            let (settings, root) = auth
                .with_database(move |db| {
                    let settings = UserService::new(db).get_settings(&owner)?;
                    let root = if local {
                        ProjectService::new(db)
                            .find_by_root(&path, GATEWAY_NODE_ID, Some(&owner))?
                            .filter(|project| project.node_id.as_deref() == Some(GATEWAY_NODE_ID))
                            .and_then(|project| project.root_path)
                    } else {
                        None
                    };
                    Ok((settings, root))
                })
                .await
                .map_err(|_| {
                    GenerationError::Inference(format!("{purpose_label} settings are unavailable"))
                })?;
            let setting = |name, default| {
                settings
                    .api_keys
                    .get(name)
                    .map(|value| value.trim())
                    .filter(|value| !value.is_empty())
                    .unwrap_or(default)
            };
            let key = setting("OPENAI_API_KEY", &config.openai_api_key);
            if openai_selected
                && key.is_empty()
                && (matches!(purpose, GenerationPurpose::Strategy)
                    || request.provider.is_empty()
                    || request.provider == "jait")
            {
                return Err(GenerationError::Configuration(
                    "No API key configured. Set an OpenAI API key in settings.".into(),
                ));
            }
            let context = if let Some(root) = root {
                let read_cancel = cancel.clone();
                lane.run(move || repository_context(Path::new(&root), &read_cancel))
                    .await
                    .map_err(|_| {
                        GenerationError::Inference("Repository context is unavailable".into())
                    })?
            } else {
                String::new()
            };
            let name = &repository.name;
            let strategy_section = repository
                .strategy
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| format!("\n\n### Repository Strategy\n{s}"))
                .unwrap_or_default();
            let user_hint = request.prompt.trim();
            let (system_prompt, prompt, temperature, max_tokens) = match purpose {
                GenerationPurpose::Strategy => {
                    let prompt = if context.is_empty() {
                        format!(
                            "Generate a strategy document for a repository named \"{name}\". Since the repo isn't accessible locally, generate a sensible default template."
                        )
                    } else {
                        format!(
                            "Generate a strategy document for the repository \"{name}\".\n\nHere is context from the repo:\n{context}"
                        )
                    };
                    (STRATEGY_PROMPT, prompt, 0.3, 2000)
                }
                GenerationPurpose::PlanTasks => {
                    let hint = if user_hint.is_empty() {
                        String::new()
                    } else {
                        format!("The user wants: {user_hint}\n\n")
                    };
                    let files = if context.is_empty() {
                        String::new()
                    } else {
                        format!("\n\nRepository files:\n{context}")
                    };
                    (
                        PLAN_TASKS_PROMPT,
                        format!("{hint}Repository: {name}{strategy_section}{files}"),
                        0.4,
                        3000,
                    )
                }
                GenerationPurpose::Todos => {
                    let hint = if user_hint.is_empty() {
                        String::new()
                    } else {
                        format!("User guidance: {user_hint}\n\n")
                    };
                    let existing_lines: Vec<String> = request
                        .existing
                        .iter()
                        .take(30)
                        .filter_map(|item| item.get("message").and_then(Value::as_str))
                        .map(|msg| format!("- {msg}"))
                        .collect();
                    let existing_section = if existing_lines.is_empty() {
                        String::new()
                    } else {
                        format!("\nExisting todos:\n{}", existing_lines.join("\n"))
                    };
                    let files = if context.is_empty() {
                        String::new()
                    } else {
                        format!("\n\nRepository context:\n{context}")
                    };
                    (
                        TODOS_PROMPT,
                        format!(
                            "{hint}Repository: {name}{existing_section}{strategy_section}{files}"
                        ),
                        0.4,
                        3000,
                    )
                }
            };
            let messages = json!([
                {"role":"system", "content":system_prompt},
                {"role":"user", "content":prompt}
            ]);
            let requested_model = request
                .model
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty());
            if !matches!(purpose, GenerationPurpose::Strategy)
                && !request.provider.is_empty()
                && request.provider != "jait"
            {
                let full_prompt = format!("{system_prompt}\n\n{prompt}");
                let provider_id = request.provider.clone();
                let mode = if matches!(purpose, GenerationPurpose::Todos) && request.supervised {
                    RuntimeMode::Supervised
                } else {
                    RuntimeMode::FullAccess
                };
                let generation = providers.run(
                    &generation_owner,
                    &repository,
                    &provider_id,
                    &full_prompt,
                    requested_model.map(str::to_owned),
                    mode,
                );
                return tokio::select! {
                    biased;
                    _ = cancel.wait_cancelled() => Err(GenerationError::Inference(format!("{purpose_label} cancelled"))),
                    result = generation => result,
                };
            }
            let openai = openai_selected || !key.is_empty();
            let inference = async {
                let client = completion_client()?;
                let request = if openai {
                    let base = completion_url(setting("OPENAI_BASE_URL", &config.openai_base_url))?;
                    let model = requested_model
                        .unwrap_or_else(|| setting("OPENAI_MODEL", &config.openai_model));
                    client.post(format!("{}/chat/completions", base.as_str().trim_end_matches('/')))
                        .bearer_auth(key)
                        .json(&json!({"model":model, "temperature":temperature, "max_tokens":max_tokens, "messages":messages}))
                } else {
                    let base = completion_url(&config.ollama_url)?;
                    let model = requested_model.unwrap_or(&config.ollama_model);
                    client
                        .post(format!("{}/api/chat", base.as_str().trim_end_matches('/')))
                        .json(&json!({"model":model, "stream":false, "messages":messages}))
                };
                let data = bounded_completion_json(request).await?;
                let message = if openai {
                    &data["choices"][0]["message"]
                } else {
                    &data["message"]
                };
                Ok::<_, String>(
                    message
                        .get("content")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .into(),
                )
            };
            tokio::select! {
                biased;
                _ = cancel.wait_cancelled() => Err(GenerationError::Inference(format!("{purpose_label} cancelled"))),
                result = inference => result.map_err(|error| GenerationError::Inference(format!("{purpose_label} failed: {error}"))),
            }
        })
    })
}

fn repository_context(
    root: &Path,
    cancel: &crate::execution::process_runner::ProcessCancellation,
) -> String {
    let Ok(root) = ProjectRoot::open(root) else {
        return String::new();
    };
    let operation = Operation::new(Duration::from_secs(2), &Cancellation::default());
    let mut sections = Vec::new();
    if let Ok((names, _, _)) = root.names("", 50, &operation) {
        let entries = names
            .into_iter()
            .filter_map(|name| {
                let metadata = root.metadata(&name).ok()?;
                let icon = if metadata.is_dir() {
                    "📁"
                } else if metadata.is_file() {
                    "📄"
                } else {
                    return None;
                };
                Some(format!("{icon} {name}"))
            })
            .collect::<Vec<_>>();
        if !entries.is_empty() {
            sections.push(format!(
                "### Directory listing\n```\n{}\n```",
                entries.join("\n")
            ));
        }
    }
    for name in CONTEXT_FILES {
        if cancel.is_cancelled() || operation.check().is_err() {
            break;
        }
        if let Ok(file) = root.open_file(name) {
            let mut bytes = Vec::new();
            if file.take(8000).read_to_end(&mut bytes).is_ok() {
                sections.push(format!(
                    "### {name}\n```\n{}\n```",
                    String::from_utf8_lossy(&bytes)
                ));
            }
        }
    }
    sections.join("\n\n")
}

#[cfg(test)]
mod tests {
    use super::find_remote_node_for_cwd;
    use serde_json::json;

    fn nodes() -> Vec<serde_json::Value> {
        vec![
            json!({"id":"gateway","isGateway":true,"platform":"linux","providers":["codex"]}),
            json!({"id":"linux-node","platform":"linux","providers":["codex"]}),
            json!({"id":"win-node","platform":"windows","providers":["codex","claude"]}),
            json!({"id":"other-node","platform":"linux","providers":["claude"]}),
        ]
    }

    #[test]
    fn remote_node_skips_gateway_and_requires_the_provider() {
        let pick = |kind, repo, pin| {
            find_remote_node_for_cwd(&nodes(), "/nonexistent/repo", kind, repo, pin)
        };
        assert_eq!(pick("codex", None, None).as_deref(), Some("linux-node"));
        assert_eq!(pick("claude", None, None).as_deref(), Some("win-node"));
        assert_eq!(pick("gemini", None, None), None);
        let win = Some("win-node");
        assert_eq!(pick("codex", None, win).as_deref(), win);
        assert_eq!(pick("codex", win, None).as_deref(), win);
        assert_eq!(pick("codex", win, win).as_deref(), win);
        assert_eq!(pick("codex", Some("linux-node"), win), None);
        assert_eq!(pick("codex", None, Some("offline")), None);
        assert_eq!(pick("codex", Some("gateway"), None), None);
        assert_eq!(pick("claude", None, Some("linux-node")), None);
    }

    #[test]
    fn windows_drive_paths_pin_the_windows_platform() {
        for (path, kind) in [
            (r"C:\work\repo", "codex"),
            ("D:/work/repo", "claude"),
            (r"\\server\share\repo", "codex"),
        ] {
            assert_eq!(
                find_remote_node_for_cwd(&nodes(), path, kind, None, None).as_deref(),
                Some("win-node")
            );
            assert_eq!(
                find_remote_node_for_cwd(&nodes(), path, kind, None, Some("linux-node")),
                None
            );
        }
    }

    #[test]
    fn existing_local_paths_never_select_a_remote_node() {
        let cwd = std::env::temp_dir().to_string_lossy().into_owned();
        for pin in [None, Some("win-node")] {
            assert_eq!(
                find_remote_node_for_cwd(&nodes(), &cwd, "codex", None, pin),
                None
            );
        }
    }
}
