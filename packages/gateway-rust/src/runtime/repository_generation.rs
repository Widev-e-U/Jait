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

pub(super) fn strategy_generator(auth: &AuthState) -> Generator {
    let auth = auth.clone();
    let lane = BlockingLane::new(NonZeroU16::new(4).unwrap());
    let defaults = JaitLlmConfig::default();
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
            if !matches!(request.purpose, GenerationPurpose::Strategy) {
                return Err(GenerationError::Inference(
                    "Strategy generation requires a strategy request".into(),
                ));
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
                    GenerationError::Inference(
                        "Strategy generation settings are unavailable".into(),
                    )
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
            let prompt = if context.is_empty() {
                format!(
                    "Generate a strategy document for a repository named \"{name}\". Since the repo isn't accessible locally, generate a sensible default template."
                )
            } else {
                format!(
                    "Generate a strategy document for the repository \"{name}\".\n\nHere is context from the repo:\n{context}"
                )
            };
            let messages = json!([
                {"role":"system", "content":STRATEGY_PROMPT},
                {"role":"user", "content":prompt}
            ]);
            let openai = openai_selected || !key.is_empty();
            let inference = async {
                let client = completion_client()?;
                let request = if openai {
                    let base = completion_url(setting("OPENAI_BASE_URL", &config.openai_base_url))?;
                    client.post(format!("{}/chat/completions", base.as_str().trim_end_matches('/')))
                        .bearer_auth(key)
                        .json(&json!({"model":setting("OPENAI_MODEL", &config.openai_model), "temperature":0.3, "max_tokens":2000, "messages":messages}))
                } else {
                    let base = completion_url(&config.ollama_url)?;
                    client.post(format!("{}/api/chat", base.as_str().trim_end_matches('/')))
                        .json(&json!({"model":config.ollama_model, "stream":false, "messages":messages}))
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
                _ = cancel.wait_cancelled() => Err(GenerationError::Inference("Strategy generation cancelled".into())),
                result = inference => result.map_err(|error| GenerationError::Inference(format!("Strategy generation failed: {error}"))),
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
