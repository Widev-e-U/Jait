//! Chat-only HTTP surface for browser approvals and account-authenticated paired terminals.
use super::{
    auth::{self, AuthState, Error, response},
    chat::ChatRoutes,
    providers::{self, ProviderRoutes},
    sessions::{self, SessionRoutes},
    skills::SkillRoutes,
};
use crate::{
    providers::paired_mcp::path_within_root,
    security::http_auth::{AuthUser, extract_bearer_token, verify_auth_token},
    services::{
        node_credentials::{NodeCredentialsService, NodeIdentity},
        projects::{ProjectRecord, ProjectService},
        sessions::{SessionRecord, SessionService},
        users::UserService,
    },
};
use axum::{
    Extension, Json, Router,
    extract::{DefaultBodyLimit, Path, Request, State},
    http::{Uri, header},
    middleware::{self, Next},
    response::Response,
    routing::{get, post},
};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use serde_json::{Map, Value, json};
use std::{sync::Arc, time::Duration};

pub(crate) mod selection;

#[derive(Clone)]
pub(crate) struct TerminalChatRoutes {
    pub auth: AuthState,
    pub sessions: SessionRoutes,
    pub chat: Option<ChatRoutes>,
    pub providers: ProviderRoutes,
    pub skills: SkillRoutes,
}

#[derive(Clone)]
struct Device {
    user: AuthUser,
    node: String,
}

impl TerminalChatRoutes {
    pub(crate) fn router(self) -> Router {
        Router::new()
            .route("/api/terminal-chat/auth/settings", get(settings))
            .route(
                "/api/terminal-chat/sessions",
                get(list_sessions).post(create_session),
            )
            .route(
                "/api/terminal-chat/sessions/{id}",
                get(session).patch(update_selection),
            )
            .route("/api/terminal-chat/projects/{id}", get(project))
            .route("/api/terminal-chat/providers", get(providers))
            .route("/api/terminal-chat/providers/{id}/models", get(models))
            .route("/api/terminal-chat/skills", get(skills))
            .route("/api/terminal-chat/chat", post(send))
            .route("/api/terminal-chat/chat/cancel", post(cancel))
            .layer(DefaultBodyLimit::max(1024 * 1024))
            .route_layer(middleware::from_fn_with_state(self.auth.clone(), authorize))
            .with_state(Arc::new(self))
    }
}

async fn authorize(State(auth): State<AuthState>, mut request: Request, next: Next) -> Response {
    if !auth.origin_allowed(request.headers()) {
        return response(403, json!({"error":"ORIGIN_FORBIDDEN"}));
    }
    let Some(token) = extract_bearer_token(
        request
            .headers()
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok()),
    ) else {
        return auth::denied();
    };
    // A user session alone never authorizes a remote terminal. Advertise the
    // extra proof before a returning CLI sends its credential to this route.
    let proof = request.headers().get("x-jait-node-credential");
    let (token, owner) = if token.starts_with("jait-terminal-chat-") && token.len() == 62 {
        if proof.is_some() {
            return auth::denied();
        }
        (token.to_owned(), None)
    } else {
        let Some(user) = verify_auth_token(token, &auth.signing_secret()) else {
            return auth::denied();
        };
        let Some(proof) = proof else {
            let mut denied = auth::denied();
            denied.headers_mut().insert(
                header::WWW_AUTHENTICATE,
                axum::http::HeaderValue::from_static("Jait-Paired-Node"),
            );
            return denied;
        };
        let Ok(value) = proof.to_str() else {
            return auth::denied();
        };
        if !value.starts_with("jait-node-") || value.len() != 53 {
            return auth::denied();
        }
        (value.to_owned(), Some(user.id))
    };
    request.headers_mut().remove("x-jait-node-credential");
    let device = auth
        .with_read_database(move |db| {
            let credentials = NodeCredentialsService::new(Some(db));
            let identity = match owner {
                Some(owner) => credentials
                    .resolve_active(&token)?
                    .filter(|identity| identity.user_id == owner),
                None => credentials.resolve_terminal_chat(&token)?,
            };
            let Some(NodeIdentity { user_id, node_id }) = identity else {
                return Ok(None);
            };
            let Some(user) = UserService::new(db).find_by_id(&user_id)? else {
                return Ok(None);
            };
            Ok(Some(Device {
                user: AuthUser {
                    id: user.id,
                    username: user.username,
                },
                node: node_id,
            }))
        })
        .await;
    let mut reply = match device {
        Ok(Some(device)) => {
            request.extensions_mut().insert(device);
            next.run(request).await
        }
        Ok(None) => auth::denied(),
        Err(error) => auth::database_failure(&error),
    };
    reply.headers_mut().insert(
        header::CACHE_CONTROL,
        axum::http::HeaderValue::from_static("no-store"),
    );
    reply
}

fn valid_project_root(path: &str) -> bool {
    path.len() <= 4096 && path_within_root(path, path)
}

fn device_project(
    db: &Connection,
    id: &str,
    owner: &str,
    node: &str,
) -> rusqlite::Result<Option<ProjectRecord>> {
    Ok(ProjectService::new(db)
        .get(id, Some(owner))?
        .filter(|project| {
            project.node_id.as_deref() == Some(node)
                && project.status.as_deref() == Some("active")
                && project.root_path.as_deref().is_some_and(valid_project_root)
        }))
}

/// Derive the target from the active, owned project, never a request field.
pub(super) fn terminal_session_node(
    db: &Connection,
    session: &SessionRecord,
    owner: &str,
) -> rusqlite::Result<Option<String>> {
    let Some(project_id) = session.project_id.as_deref().filter(|_| {
        session.user_id.as_deref() == Some(owner) && session.status.as_deref() == Some("active")
    }) else {
        return Ok(None);
    };
    let Some(path) = session
        .project_path
        .as_deref()
        .filter(|v| valid_project_root(v))
    else {
        return Ok(None);
    };
    let node: Option<String> = db
        .query_row(
            "SELECT p.node_id FROM projects p JOIN nodes n ON n.node_id=p.node_id
         WHERE p.id=?1 AND p.root_path=?2 AND p.status='active'
            AND p.node_id NOT IN ('','gateway') AND p.user_id=?3 AND n.user_id=?3",
            params![project_id, path, owner],
            |row| row.get(0),
        )
        .optional()?;
    Ok(node.filter(|node| {
        session
            .execution_node_id()
            .is_none_or(|bound| bound == *node)
    }))
}

/// Check the live node binding of an owner's session at admission and dispatch.
pub(crate) fn terminal_session_matches(
    db: &Connection,
    session: &SessionRecord,
    owner: &str,
    node: &str,
) -> rusqlite::Result<bool> {
    Ok(terminal_session_node(db, session, owner)?.as_deref() == Some(node))
}

fn scoped_session(
    db: &Connection,
    device: &Device,
    id: &str,
) -> Result<Option<SessionRecord>, Error> {
    let Some(session) = SessionService::new(db).get(id, Some(&device.user.id))? else {
        return Ok(None);
    };
    Ok(terminal_session_matches(db, &session, &device.user.id, &device.node)?.then_some(session))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SessionSummary {
    id: String,
    project_id: Option<String>,
    project_path: Option<String>,
    name: Option<String>,
    updated_at: String,
}

impl From<SessionRecord> for SessionSummary {
    fn from(session: SessionRecord) -> Self {
        Self {
            id: session.id,
            project_id: session.project_id,
            project_path: session.project_path,
            name: session.name,
            updated_at: session.last_active_at,
        }
    }
}

fn missing() -> Response {
    response(404, json!({"error":"NOT_FOUND"}))
}

fn database_reply(reply: Result<Response, Error>) -> Response {
    reply.unwrap_or_else(|error| auth::database_failure(&error))
}

async fn settings(
    State(state): State<Arc<TerminalChatRoutes>>,
    Extension(device): Extension<Device>,
) -> Response {
    database_reply(state.auth.with_read_database(move |db| {
        let settings = UserService::new(db).get_settings_if_present(&device.user.id)?;
        let Some(settings) = settings else {
            return Ok(response(200, json!({})));
        };
        let available = providers::is_terminal_chat_provider(&settings.chat_provider);
        Ok(response(200, json!({
            "chat_provider": if available { settings.chat_provider.as_str() } else { "jait" },
            "selected_model": settings.selected_model.filter(|_| available),
            "reasoning_effort": settings.reasoning_effort.filter(|_| available),
            "default_chat_runtime_mode": settings.default_chat_runtime_mode,
        })))
    }).await)
}

async fn create_session(
    State(state): State<Arc<TerminalChatRoutes>>,
    Extension(device): Extension<Device>,
    Json(body): Json<Value>,
) -> Response {
    let Some(path) = body["projectPath"]
        .as_str()
        .filter(|v| valid_project_root(v))
        .map(str::to_owned)
    else {
        return response(400, json!({"error":"INVALID_TERMINAL_PROJECT"}));
    };
    if body.get("projectId").is_some() {
        return response(400, json!({"error":"INVALID_TERMINAL_PROJECT"}));
    }
    if body
        .get("nodeId")
        .is_some_and(|value| value.as_str() != Some(device.node.as_str()))
    {
        return response(403, json!({"error":"TERMINAL_NODE_FORBIDDEN"}));
    }
    let name = body["name"]
        .as_str()
        .filter(|value| value.len() <= 256)
        .unwrap_or("Terminal chat");
    let body = json!({"name": name, "projectPath": path});
    let sessions = state.sessions.clone();
    database_reply(
        state
            .auth
            .with_database(move |db| {
                sessions::create_session(
                    &sessions,
                    db,
                    &device.user,
                    body,
                    Some((&device.node, &path)),
                )
            })
            .await,
    )
}

async fn list_sessions(
    State(state): State<Arc<TerminalChatRoutes>>,
    Extension(device): Extension<Device>,
    uri: Uri,
) -> Response {
    let mut limit = 20;
    let mut root = None;
    for (name, value) in url::form_urlencoded::parse(uri.query().unwrap_or("").as_bytes()) {
        match name.as_ref() {
            "limit" => limit = value.parse::<i64>().unwrap_or(20).clamp(1, 50),
            "projectPath" if valid_project_root(&value) => root = Some(value.into_owned()),
            "projectPath" => return response(400, json!({"error":"INVALID_TERMINAL_PROJECT"})),
            _ => {}
        }
    }
    database_reply(
        state
            .auth
            .with_read_database(move |db| {
                let mut statement = db.prepare_cached(
                    "SELECT s.id, s.project_id, p.root_path, s.name, s.last_active_at
             FROM sessions s JOIN projects p ON p.id=s.project_id
             WHERE s.user_id=?1 AND p.user_id=?1 AND p.node_id=?2
                AND s.status='active' AND p.status='active' AND p.root_path IS NOT NULL
                AND s.project_path=p.root_path
                AND (?3 IS NULL OR p.root_path=?3)
             ORDER BY s.last_active_at DESC, s.id DESC LIMIT ?4",
                )?;
                let rows = statement
                    .query_map(params![device.user.id, device.node, root, limit], |row| {
                        Ok(SessionSummary {
                            id: row.get(0)?,
                            project_id: row.get(1)?,
                            project_path: row.get(2)?,
                            name: row.get(3)?,
                            updated_at: row.get(4)?,
                        })
                    })?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                Ok(response(200, json!({"sessions":rows})))
            })
            .await,
    )
}

async fn session(
    State(state): State<Arc<TerminalChatRoutes>>,
    Extension(device): Extension<Device>,
    Path(id): Path<String>,
    uri: Uri,
) -> Response {
    let after = url::form_urlencoded::parse(uri.query().unwrap_or("").as_bytes())
        .find(|(key, _)| key == "after")
        .map(|(_, value)| value.into_owned());
    if after.as_ref().is_some_and(|revision| {
        revision.len() != 64 || !revision.bytes().all(|byte| byte.is_ascii_hexdigit())
    }) {
        return response(400, json!({"error":"INVALID_TERMINAL_REVISION"}));
    }
    // Subscribe before reading so a change between the read and the wait is not lost.
    // Only the invalidation crosses a wait. Reading the new snapshot requires
    // fresh authentication and a new check of the session's project binding.
    let mut changes = after.as_ref().and_then(|_| {
        let slot = state.chat.as_ref()?.ws_hub.as_ref()?.lock().ok()?;
        Some(slot.as_ref()?.chat_selection_changes.subscribe())
    });
    let target = id.clone();
    let result = state
        .auth
        .with_read_database(move |db| {
            let tx = db.unchecked_transaction()?;
            let Some(session) = scoped_session(&tx, &device, &target)? else {
                return Ok(None);
            };
            let (choice, _) = selection::Selection::read(&tx, &session)?;
            tx.commit()?;
            Ok(Some((session, choice)))
        })
        .await;
    let (session, choice) = match result {
        Ok(Some(snapshot)) => snapshot,
        Ok(None) => return missing(),
        Err(error) => return auth::database_failure(&error),
    };
    let Some(after) = after else {
        return response(200, choice.snapshot(session));
    };
    if after != choice.revision() {
        return response(200, json!({"changed": true}));
    }
    let Some(ref mut changes) = changes else {
        return response(503, json!({"error":"SESSION_EVENTS_UNAVAILABLE"}));
    };
    let changed = tokio::time::timeout(Duration::from_secs(20), async {
        // A lagged receiver also refreshes. The bounded queue holds no settings.
        while let Ok(changed_id) = changes.recv().await {
            if changed_id == id {
                break;
            }
        }
    })
    .await
    .is_ok();
    response(200, json!({"changed":changed}))
}

async fn update_selection(
    State(state): State<Arc<TerminalChatRoutes>>,
    Extension(device): Extension<Device>,
    Path(id): Path<String>,
    Json(selection): Json<Map<String, Value>>,
) -> Response {
    if !selection::valid_patch(&selection) {
        return response(400, json!({"error":"INVALID_TERMINAL_SELECTION"}));
    }
    let sessions = state.sessions.clone();
    database_reply(
        state
            .auth
            .with_database(move |db| {
                let tx = db.unchecked_transaction()?;
                let Some(session) = scoped_session(&tx, &device, &id)? else {
                    return Ok(missing());
                };
                let choice =
                    selection::Selection::update(&tx, &session, &device.user.id, &selection)?;
                let updated = SessionService::new(&tx)
                    .get(&id, Some(&device.user.id))?
                    .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
                tx.commit()?;
                sessions::publish_terminal_selection(
                    &sessions,
                    db,
                    &device.user,
                    &updated,
                    json!(choice),
                )?;
                Ok(response(200, choice.snapshot(updated)))
            })
            .await,
    )
}

async fn project(
    State(state): State<Arc<TerminalChatRoutes>>,
    Extension(device): Extension<Device>,
    Path(id): Path<String>,
) -> Response {
    database_reply(state.auth.with_read_database(move |db| {
        Ok(device_project(db, &id, &device.user.id, &device.node)?.map_or_else(missing, |project| {
            response(200, json!({"id":project.id,"rootPath":project.root_path,"nodeId":project.node_id}))
        }))
    }).await)
}

async fn providers(
    State(state): State<Arc<TerminalChatRoutes>>,
    Extension(device): Extension<Device>,
) -> Response {
    state.providers.terminal_catalog(&device.user.id)
}

async fn models(
    State(state): State<Arc<TerminalChatRoutes>>,
    Extension(device): Extension<Device>,
    Path(id): Path<String>,
    uri: Uri,
) -> Response {
    state
        .providers
        .terminal_models(&device.user.id, &id, &uri)
        .await
}

async fn skills(State(state): State<Arc<TerminalChatRoutes>>) -> Response {
    state.skills.terminal_catalog()
}

async fn send(
    State(state): State<Arc<TerminalChatRoutes>>,
    Extension(device): Extension<Device>,
    Json(body): Json<Value>,
) -> Response {
    let Some(chat) = state.chat.as_ref() else {
        return missing();
    };
    let Some(fields) = body.as_object() else {
        return response(400, json!({"error":"INVALID_CHAT_REQUEST"}));
    };
    if fields.keys().any(|key| {
        !matches!(
            key.as_str(),
            "sessionId"
                | "content"
                | "mode"
                | "runtimeMode"
                | "provider"
                | "model"
                | "reasoningEffort"
        )
    }) || fields.get("provider").is_some_and(|value| {
        !value.is_null()
            && !value
                .as_str()
                .is_some_and(providers::is_terminal_chat_provider)
    }) {
        return response(400, json!({"error":"INVALID_CHAT_REQUEST"}));
    }
    let Some(session) = body["sessionId"].as_str() else {
        return response(400, json!({"error":"INVALID_CHAT_REQUEST"}));
    };
    if let Err(error) = require_session(&state.auth, &device, session).await {
        return *error;
    }
    chat.terminal_send(device.user, device.node, body).await
}

async fn cancel(
    State(state): State<Arc<TerminalChatRoutes>>,
    Extension(device): Extension<Device>,
    Json(body): Json<Value>,
) -> Response {
    let Some(chat) = state.chat.as_ref() else {
        return missing();
    };
    let Some(session) = body["sessionId"].as_str() else {
        return response(400, json!({"error":"INVALID_CANCEL_REQUEST"}));
    };
    if let Err(error) = require_session(&state.auth, &device, session).await {
        return *error;
    }
    chat.terminal_cancel(&device.user.id, session).await
}

async fn require_session(auth: &AuthState, device: &Device, id: &str) -> Result<(), Box<Response>> {
    let device = device.clone();
    let id = id.to_owned();
    match auth
        .with_read_database(move |db| Ok(scoped_session(db, &device, &id)?.is_some()))
        .await
    {
        Ok(true) => Ok(()),
        Ok(false) => Err(Box::new(missing())),
        Err(error) => Err(Box::new(auth::database_failure(&error))),
    }
}
