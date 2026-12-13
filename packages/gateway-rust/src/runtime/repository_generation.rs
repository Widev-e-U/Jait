//! Repository strategy generation with owner-scoped settings and gateway project reads.
use crate::{
    routes::{
        auth::AuthState,
        repositories::{GenerationError, GenerationPurpose, Generator},
    },
    runtime::{blocking::BlockingLane, node_ws::GATEWAY_NODE_ID},
    services::{
        jait_llm::{JaitLlmConfig, bounded_completion_json, completion_client, completion_url},
        project_search::{Cancellation, Operation, ProjectRoot},
        projects::ProjectService,
        users::UserService,
    },
};
use serde_json::{Value, json};
use std::{io::Read, num::NonZeroU16, path::Path, sync::Arc, time::Duration};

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

pub(super) fn strategy_generator(auth: &AuthState) -> Generator {
    let auth = auth.clone();
    let lane = BlockingLane::new(NonZeroU16::new(4).unwrap());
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
        Box::pin(async move {
            let purpose = request.purpose;
            let purpose_label = match purpose {
                GenerationPurpose::Strategy => "Strategy generation",
                GenerationPurpose::PlanTasks => "Plan generation",
                GenerationPurpose::Todos => "Todo generation",
            };
            if !matches!(purpose, GenerationPurpose::Strategy)
                && !request.provider.is_empty()
                && request.provider != "jait"
            {
                return Err(GenerationError::Configuration(format!(
                    "Unsupported generation provider: {}",
                    request.provider
                )));
            }
            let repository = request.repository;
            let owner = request.owner;
            let path = repository.local_path;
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
            if openai_selected && key.is_empty() {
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
