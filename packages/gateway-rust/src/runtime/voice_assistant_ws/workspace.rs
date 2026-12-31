use crate::{
    routes::auth::AuthState,
    services::{
        json_state::SessionStateService, projects::ProjectService, sessions::SessionService,
        thread_defaults::resolve_thread_selection_defaults,
    },
    tools::catalog::source_data,
    voice::VoiceFuture,
    voice_assistant::{
        builtins::{self, ConnectionTools as BuiltinTools},
        relay::{RelayTools, ToolCall, ToolOutput},
        tools::ToolSchema,
    },
};
use serde_json::{Value, json};
use std::sync::Mutex;

use super::delegation_host::LiveVoiceHost;

// These built-ins need a scoped backing store which the live voice
// connection does not provide. Do not promise a search or report zero hits.
fn unavailable_lookup(name: &str) -> bool {
    matches!(
        name,
        "list_sessions" | "list_projects" | "list_threads" | "search_memory"
    )
}

pub(super) fn tool_schemas(host: &LiveVoiceHost) -> Vec<ToolSchema> {
    let mut schemas: Vec<ToolSchema> = [
        (
            "stop_voice",
            "Stop/end the voice assistant session. Use when the user says goodbye, asks you to stop, or says they're done talking.",
            json!({"type":"object","properties":{},"required":[]}),
        ),
        (
            "get_workspace_context",
            "See the user's current Jait page, project and active chat.",
            json!({"type":"object","properties":{}}),
        ),
        (
            "navigate_workspace",
            "Open a Jait page in the calling browser when the user asks to go there.",
            json!({"type":"object","properties":{"page":{"type":"string","enum":source_data()["ids"]}},"required":["page"]}),
        ),
    ]
    .into_iter()
    .map(|(name, description, parameters)| ToolSchema {
        kind: "function".into(),
        name: name.into(),
        description: description.into(),
        parameters,
    })
    .collect();
    let local_names: Vec<String> = schemas.iter().map(|schema| schema.name.clone()).collect();
    schemas.extend(
        builtins::builtin_schemas()
            .into_iter()
            .chain(host.tool_schemas())
            .filter(|schema| {
                !local_names.contains(&schema.name) && !unavailable_lookup(&schema.name)
            }),
    );
    schemas
}

fn page_title(page: &str) -> Option<&'static str> {
    source_data()
        .get("pages")?
        .get(page)?
        .get("title")?
        .as_str()
}

fn bounded_id(context: &Value, field: &str) -> Option<String> {
    context[field]
        .as_str()
        .filter(|id| id.encode_utf16().count() <= 128)
        .map(str::to_owned)
}

#[derive(Clone)]
struct WorkspaceContext {
    page: String,
    project_id: Option<String>,
    session_id: Option<String>,
}

pub(super) struct ConnectionTools<'a> {
    auth: &'a AuthState,
    owner: &'a str,
    host: LiveVoiceHost,
    workspace: Mutex<Option<WorkspaceContext>>,
    builtins: Mutex<Option<BuiltinTools>>,
}

impl<'a> ConnectionTools<'a> {
    pub(super) fn new(auth: &'a AuthState, owner: &'a str, host: LiveVoiceHost) -> Self {
        Self {
            auth,
            owner,
            host,
            workspace: Mutex::new(None),
            builtins: Mutex::new(Some(BuiltinTools::new(8))),
        }
    }

    async fn get_workspace_context(&self) -> Result<String, String> {
        let workspace = self.workspace.lock().unwrap().clone();
        let Some(workspace) = workspace else {
            return Ok("This client did not share its current Jait page.".into());
        };
        let owner = self.owner.to_owned();
        self.auth
            .with_database(move |db| {
                // Recheck access because project membership can change while the socket is open.
                let project = match workspace.project_id {
                    Some(id) => ProjectService::new(db)
                        .get_accessible(&id, &owner)?
                        .map(|project| json!({"id":project.id,"title":project.title})),
                    None => None,
                };
                let mut chat = None;
                if let Some(id) = workspace.session_id
                    && let Some(session) = SessionService::new(db).get(&id, Some(&owner))?
                {
                    let selection = resolve_thread_selection_defaults(
                        Some(&owner),
                        Some(&id),
                        None,
                        Some(&SessionStateService::new(db)),
                    )?;
                    let mut summary = json!({"id":session.id,"title":session.name});
                    if let Some(provider_id) = selection.provider_id {
                        summary["providerId"] = json!(provider_id);
                    }
                    if let Some(model) = selection.model {
                        summary["model"] = json!(model);
                    }
                    chat = Some(summary);
                }
                Ok(json!({
                    "page": workspace.page,
                    "title": page_title(&workspace.page),
                    "project": project,
                    "chat": chat
                })
                .to_string())
            })
            .await
            .map_err(|_| "Could not read the voice workspace.".into())
    }
}

impl RelayTools for ConnectionTools<'_> {
    fn set_workspace_context(&self, context: Value) -> VoiceFuture<'_, ()> {
        Box::pin(async move {
            let Some(page) = context["page"]
                .as_str()
                .filter(|page| page_title(page).is_some())
            else {
                return Ok(());
            };
            let project_id = bounded_id(&context, "projectId");
            let session_id = if page == "chat" {
                bounded_id(&context, "sessionId")
            } else {
                None
            };
            let owner = self.owner.to_owned();
            let (project_id, session_id) = self
                .auth
                .with_database(move |db| {
                    let project = match project_id {
                        Some(id) => ProjectService::new(db).get_accessible(&id, &owner)?,
                        None => None,
                    };
                    let session = match session_id {
                        Some(id) => SessionService::new(db).get(&id, Some(&owner))?,
                        None => None,
                    };
                    Ok((
                        project.map(|project| project.id),
                        session
                            .filter(|session| session.status.as_deref() == Some("active"))
                            .map(|session| session.id),
                    ))
                })
                .await
                .unwrap_or_default();
            *self.workspace.lock().unwrap() = Some(WorkspaceContext {
                page: page.to_owned(),
                project_id,
                session_id,
            });
            Ok(())
        })
    }

    fn announcements(&self) -> Vec<String> {
        self.builtins
            .lock()
            .unwrap()
            .as_mut()
            .map(BuiltinTools::announcements)
            .unwrap_or_default()
    }

    fn cancel_all(&self) {}

    fn execute(&self, call: ToolCall) -> VoiceFuture<'_, ToolOutput> {
        Box::pin(async move {
            let mut output = ToolOutput::default();
            if unavailable_lookup(&call.name) {
                output.text =
                    "This lookup is unavailable in voice. No records were searched.".into();
                return Ok(output);
            }
            if !tool_schemas(&self.host)
                .iter()
                .any(|schema| schema.name == call.name)
            {
                output.text = format!("Unknown tool: {}", call.name);
                return Ok(output);
            }
            output.text = match call.name.as_str() {
                "stop_voice" => "__STOP_VOICE__".into(),
                "get_workspace_context" => self.get_workspace_context().await?,
                "navigate_workspace" => {
                    if let Some(page) = call.arguments["page"].as_str()
                        && let Some(title) = page_title(page)
                        && self.workspace.lock().unwrap().is_some()
                    {
                        output.browser_event =
                            Some(json!({"type":"workspace.navigate","page":page}));
                        format!("Requested navigation to {title}.")
                    } else {
                        "This page cannot be opened in the calling client.".into()
                    }
                }
                name => {
                    let mut builtins = self
                        .builtins
                        .lock()
                        .unwrap()
                        .take()
                        .unwrap_or_else(|| BuiltinTools::new(8));
                    let context = self.host.tool_context().clone();
                    let result = builtins
                        .execute(name, &call.arguments, &self.host, &self.host, context)
                        .await;
                    *self.builtins.lock().unwrap() = Some(builtins);
                    result
                }
            };
            Ok(output)
        })
    }
}
