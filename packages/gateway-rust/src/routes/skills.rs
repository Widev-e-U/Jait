//! Opt-in skills HTTP adapter. Registry, tool checking and installer are explicit ports;
//! mounting never discovers files or runs a package manager by itself.
use super::auth::{self, AuthState, response};
use crate::security::project_source_restrictions::ProjectSourceRestrictions;
use axum::{
    Router,
    extract::{Path, Request, State},
    response::Response,
    routing::{get, patch, post},
};
use futures_util::future::BoxFuture;
use serde_json::{Map, Value, json};
use std::sync::{Arc, Mutex};

pub type SkillRecord = Arc<Mutex<Value>>;
pub(crate) type ListSkills =
    Arc<dyn Fn(&ProjectSourceRestrictions) -> Result<Vec<SkillRecord>, String> + Send + Sync>;
pub(crate) type GetSkill = Arc<
    dyn Fn(&str, &ProjectSourceRestrictions) -> Result<Option<SkillRecord>, String> + Send + Sync,
>;
pub(crate) type SetEnabled =
    Arc<dyn Fn(&str, &SkillRecord, bool) -> Result<(), String> + Send + Sync>;
pub type CheckTools = Arc<dyn Fn(&Value) -> Result<ToolStatus, String> + Send + Sync>;
pub type InstallTool = Arc<
    dyn Fn(SkillRecord, Option<Value>) -> BoxFuture<'static, Result<Value, String>> + Send + Sync,
>;
#[derive(Clone, Debug)]
pub struct ToolStatus {
    pub satisfied: bool,
    pub missing: Vec<String>,
}

#[derive(Clone)]
pub struct SkillRoutes {
    pub auth: AuthState,
    pub(crate) list: ListSkills,
    pub(crate) get: GetSkill,
    pub(crate) set_enabled: SetEnabled,
    pub check_tools: CheckTools,
    pub install_tool: InstallTool,
}
impl SkillRoutes {
    pub fn router(self) -> Router {
        Router::new()
            .route("/api/skills", get(list))
            .route("/api/skills/{id}", patch(update))
            .route("/api/skills/{id}/install-tool", post(install))
            .with_state(self)
    }
    async fn sources(&self, owner: &str) -> Result<ProjectSourceRestrictions, Box<Response>> {
        ProjectSourceRestrictions::for_owner(&self.auth.worker(), owner)
            .await
            .map_err(|_| Box::new(auth::internal_error()))
    }

    async fn records(
        &self,
        sources: ProjectSourceRestrictions,
    ) -> Result<Vec<SkillRecord>, String> {
        let list = self.list.clone();
        tokio::task::spawn_blocking(move || list(&sources))
            .await
            .map_err(|_| "Skill discovery could not finish")?
    }

    async fn record(
        &self,
        id: &str,
        sources: ProjectSourceRestrictions,
    ) -> Result<SkillRecord, Box<Response>> {
        let get = self.get.clone();
        let id = id.to_owned();
        match tokio::task::spawn_blocking(move || get(&id, &sources)).await {
            Ok(Ok(Some(skill))) => Ok(skill),
            Ok(Ok(None)) => Err(Box::new(response(404, json!({"error":"Skill not found"})))),
            Ok(Err(message)) => Err(Box::new(failure(message))),
            Err(_) => Err(Box::new(auth::internal_error())),
        }
    }

    pub(super) async fn terminal_catalog(&self, owner: &str) -> Response {
        let sources = match self.sources(owner).await {
            Ok(sources) => sources,
            Err(error) => return *error,
        };
        let Ok(records) = self.records(sources).await else {
            return auth::internal_error();
        };
        let mut skills = Vec::new();
        for record in records {
            let Ok(record) = record.lock() else {
                return auth::internal_error();
            };
            if record["enabled"] == true {
                skills.push(json!({
                    "id": record["id"], "name": record["name"],
                    "description": record["description"], "enabled": true,
                }));
            }
        }
        response(200, json!(skills))
    }
    fn serialize(&self, record: &SkillRecord) -> Result<Value, String> {
        let skill = record
            .lock()
            .map_err(|_| "Skill record lock poisoned")?
            .clone();
        let status = (self.check_tools)(&skill)?;
        let mut result = Map::new();
        for field in ["id", "name", "description", "filePath", "source", "enabled"] {
            if let Some(value) = skill.get(field) {
                result.insert(field.into(), value.clone());
            }
        }
        for field in ["requires", "install"] {
            if let Some(value) = skill.get(field).filter(|v| truthy(v)) {
                result.insert(field.into(), value.clone());
            }
        }
        result.insert("toolsSatisfied".into(), json!(status.satisfied));
        result.insert("missingTools".into(), json!(status.missing));
        Ok(Value::Object(result))
    }
}
fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(v) => *v,
        Value::Number(v) => v.as_f64().is_some_and(|n| n != 0.),
        Value::String(v) => !v.is_empty(),
        _ => true,
    }
}
fn failure(message: String) -> Response {
    response(
        500,
        json!({"statusCode":500,"error":"Internal Server Error","message":message}),
    )
}
fn unique_enabled_choice(text: &str) -> bool {
    #[derive(serde::Deserialize)]
    struct Toggle {
        #[serde(rename = "enabled")]
        _enabled: Option<serde::de::IgnoredAny>,
    }
    serde_json::from_str::<Toggle>(text).is_ok()
}

fn unique_install_option(text: &str) -> bool {
    #[derive(serde::Deserialize)]
    struct Selection {
        #[serde(rename = "installId")]
        _id: Option<serde::de::IgnoredAny>,
    }
    serde_json::from_str::<Selection>(text).is_ok()
}

async fn authorize_and_parse(
    state: &SkillRoutes,
    request: Request,
    check: Option<fn(&str) -> bool>,
) -> Result<(String, Value), Box<Response>> {
    let headers = request.headers().clone();
    let method = request.method().clone();
    let user = auth::require_user(&state.auth, &headers).await?;
    let body = auth::parse_body_for_method_with_json_object_check(
        &method,
        request.into_body(),
        &headers,
        check,
    )
    .await?;
    Ok((user.id, body))
}
async fn list(State(state): State<SkillRoutes>, request: Request) -> Response {
    let owner = match authorize_and_parse(&state, request, None).await {
        Ok((owner, _)) => owner,
        Err(error) => return *error,
    };
    let sources = match state.sources(&owner).await {
        Ok(sources) => sources,
        Err(error) => return *error,
    };
    match state.records(sources).await.and_then(|records| {
        records
            .iter()
            .map(|r| state.serialize(r))
            .collect::<Result<Vec<_>, _>>()
    }) {
        Ok(skills) => response(200, json!(skills)),
        Err(error) => failure(error),
    }
}
async fn update(
    State(state): State<SkillRoutes>,
    Path(id): Path<String>,
    request: Request,
) -> Response {
    let (owner, body) =
        match authorize_and_parse(&state, request, Some(unique_enabled_choice)).await {
            Ok(parsed) => parsed,
            Err(error) => return *error,
        };
    let sources = match state.sources(&owner).await {
        Ok(sources) => sources,
        Err(error) => return *error,
    };
    let skill = match state.record(&id, sources).await {
        Ok(skill) => skill,
        Err(error) => return *error,
    };
    if let Some(enabled) = body.get("enabled").and_then(Value::as_bool)
        && let Err(error) = (state.set_enabled)(&id, &skill, enabled)
    {
        return failure(error);
    }
    match state.serialize(&skill) {
        Ok(skill) => response(200, skill),
        Err(error) => failure(error),
    }
}
async fn install(
    State(state): State<SkillRoutes>,
    Path(id): Path<String>,
    request: Request,
) -> Response {
    let (owner, body) =
        match authorize_and_parse(&state, request, Some(unique_install_option)).await {
            Ok(parsed) => parsed,
            Err(error) => return *error,
        };
    let sources = match state.sources(&owner).await {
        Ok(sources) => sources,
        Err(error) => return *error,
    };
    let skill = match state.record(&id, sources.clone()).await {
        Ok(skill) => skill,
        Err(error) => return *error,
    };
    // Keep the shared record alive across await: the installer may update its tools.
    let result = (state.install_tool)(skill.clone(), body.get("installId").cloned()).await;
    let current = match state.sources(&owner).await {
        Ok(current) => current,
        Err(error) => return *error,
    };
    let skill = if current == sources {
        skill
    } else {
        match state.record(&id, current).await {
            Ok(skill) => skill,
            Err(error) => return *error,
        }
    };
    match result.and_then(|result| {
        let mut result = result
            .as_object()
            .cloned()
            .ok_or("Invalid native install result")?;
        result.insert("skill".into(), state.serialize(&skill)?);
        Ok(Value::Object(result))
    }) {
        Ok(result) => response(200, result),
        Err(message) => {
            let status = if message.contains("Unsupported install kind")
                || message.contains("No matching install option")
                || message.contains("Invalid or unsupported npm package specifier")
            {
                400
            } else {
                500
            };
            response(status, json!({"error":message}))
        }
    }
}
