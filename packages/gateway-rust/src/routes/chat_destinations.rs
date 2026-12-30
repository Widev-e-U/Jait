//! Resolve targets under owner authority twice. No UI-selected default or
//! provider account is guessed. Creation and saving the choice are atomic.
use super::{
    Action, AuthUser, ChatRoutes, PathBuf, SessionRecord, SessionService, SessionStateService,
    ThreadSelectionDefaults, ToolExecutionContext, ToolResult, UserService, Value, changed, field,
    js_trim, json, normalize_reasoning_effort, parse_chat_request, refused, resolve_chat_selection,
    unavailable,
};
use crate::{
    security::path_guard::PathGuard,
    services::{
        projects::{CreateProject, ProjectRecord, ProjectService},
        sessions::CreateSession,
    },
};
use rusqlite::{Connection, Transaction, TransactionBehavior};
use std::path::Path;

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Plan {
    pub action: Action,
    pub source_project: Option<String>,
    pub target: Option<String>,
    pub name: String,
    pub root: PathBuf,
    pub project: Option<String>,
    pub project_title: Option<String>,
    pub message: String,
    pub choice: ThreadSelectionDefaults,
    pub loop_revision: Option<String>,
}

pub(super) struct Destination {
    pub user: AuthUser,
    pub session: SessionRecord,
    pub data: Value,
    created: Option<(bool, ProjectRecord)>,
}

struct Failure(ToolResult);
impl From<rusqlite::Error> for Failure {
    fn from(_: rusqlite::Error) -> Self {
        Self(unavailable())
    }
}
type Result<T> = std::result::Result<T, Failure>;

pub(super) fn personal_session(db: &Connection, owner: &str, id: &str) -> Option<SessionRecord> {
    ordinary(db, owner, id).ok()
}

fn ordinary(db: &Connection, user: &str, id: &str) -> Result<SessionRecord> {
    let fail = || Failure(refused(format!("Chat {id} not found.")));
    let row = SessionService::new(db)
        .get(id, Some(user))?
        .filter(|s| s.user_id.as_deref() == Some(user) && s.status.as_deref() == Some("active"))
        .ok_or_else(fail)?;
    let meta: Value =
        serde_json::from_str(row.metadata.as_deref().unwrap_or("{}")).map_err(|_| fail())?;
    if !row.allows_local_execution(db, user)?
        || !meta.is_object()
        || meta["branch"]["kind"] == "question"
        || !meta["todoDelivery"].is_null()
        || !meta["teamDelivery"].is_null()
        || !meta["teamWork"].is_null()
        || crate::runtime::chat_tools::execution_actor(db, user, id)
            .map_err(|_| fail())?
            .is_some()
    {
        return Err(Failure(refused(
            "Cross-chat actions require ordinary local chats. Use team.chat for an assigned agent.",
        )));
    }
    Ok(row)
}

fn existing_project(db: &Connection, owner: &str, p: ProjectRecord) -> Result<ProjectRecord> {
    if p.user_id.as_deref() != Some(owner)
        || p.status.as_deref() != Some("active")
        || !crate::services::projects::local_execution_allowed(db, owner, Some(&p.id))?
    {
        return Err(Failure(refused(
            "The selected local project was not found.",
        )));
    }
    Ok(p)
}

/// An additional restriction on a controlled send. Restoring this from the
/// owner-editable queue never confers access or bypasses normal admission.
/// Only the in-process submitter can install a receipt.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct Submission {
    session: String,
    project: Option<String>,
    path: Option<String>,
    choice: ThreadSelectionDefaults,
    create: bool,
    #[serde(skip)]
    committed: Option<tokio::sync::watch::Sender<bool>>,
}
impl Submission {
    pub(super) fn new(
        row: &SessionRecord,
        plan: &Plan,
        committed: tokio::sync::watch::Sender<bool>,
    ) -> Self {
        Self {
            session: row.id.clone(),
            project: row.project_id.clone(),
            path: row.project_path.clone(),
            choice: plan.choice.clone(),
            create: plan.action == Action::Create,
            committed: Some(committed),
        }
    }
    pub(crate) fn matches(&self, id: &str, selection: &super::super::TurnSelection) -> bool {
        self.session == id
            && selection.persona.id().is_none()
            && self.choice.provider_id.is_some()
            && self.choice.provider_id == selection.provider
            && self.choice.model == selection.model
            && self.choice.reasoning_effort == selection.reasoning_effort
            && self.choice.runtime_mode.as_deref() != Some("full-access")
    }
    pub(crate) fn current(&self, db: &Connection, owner: &str, id: &str) -> bool {
        let Ok(row) = ordinary(db, owner, id) else {
            return false;
        };
        if row.id != self.session || row.project_id != self.project || row.project_path != self.path
        {
            return false;
        }
        if let Some(pid) = &row.project_id {
            let Ok(Some(project)) = ProjectService::new(db).get(pid, Some(owner)) else {
                return false;
            };
            if existing_project(db, owner, project).is_err() {
                return false;
            }
        }
        let tool = if self.create {
            super::CREATE
        } else {
            super::CONTROL
        };
        UserService::new(db)
            .get_settings(owner)
            .is_ok_and(|settings| !settings.disabled_tools.iter().any(|name| name == tool))
            && resolve_chat_selection(Some(id), Some(&SessionStateService::new(db)))
                .is_ok_and(|current| current == self.choice)
    }
    pub(crate) fn confirm_commit(&self) {
        if let Some(signal) = &self.committed {
            signal.send_replace(true);
        }
    }
}

fn selection(
    db: &Connection,
    id: &str,
    input: &Value,
    create: bool,
) -> Result<ThreadSelectionDefaults> {
    let mut stored = resolve_chat_selection(Some(id), Some(&SessionStateService::new(db)))?;
    if create {
        let provider = field(input, "providerId")
            .map(str::to_owned)
            .or_else(|| stored.provider_id.clone());
        let same_provider = provider == stored.provider_id;
        let model = field(input, "model").map(str::to_owned).or_else(|| {
            if same_provider {
                stored.model.clone()
            } else {
                None
            }
        });
        let same_model = model == stored.model;
        stored.provider_id = provider;
        stored.model = model;
        let prior = stored
            .reasoning_effort
            .take()
            .filter(|_| same_provider && same_model);
        stored.reasoning_effort = normalize_reasoning_effort(&input["reasoningEffort"]).or(prior);
        // A separate chat inherits the model, never elevated permissions.
        stored.runtime_mode = Some("supervised".to_owned());
    }
    let provider = stored.provider_id.as_deref();
    if provider.is_none() || (provider == Some("jait") && stored.model.is_none()) {
        return Err(Failure(refused(if create {
            "Choose a provider and model in the current chat or supply them explicitly before creating a project chat."
        } else {
            "That chat has no recorded provider or model selection. Open it and choose one first."
        })));
    }
    if stored.runtime_mode.as_deref() == Some("full-access") {
        return Err(Failure(refused(
            "This gateway requires supervised execution. Choose it in the target chat first.",
        )));
    }
    // Apply the same parser as the HTTP adapter before creating anything.
    parse_chat_request(json!({"sessionId":id,"content":input["message"],"provider":provider,
        "model":stored.model,"reasoningEffort":stored.reasoning_effort,"runtimeMode":stored.runtime_mode}))
        .map_err(|_|Failure(refused("The chosen chat settings are invalid.")))?;
    Ok(stored)
}

fn inspect(
    db: &Connection,
    default_root: &Path,
    ctx: &ToolExecutionContext,
    action: Action,
    input: &Value,
) -> Result<Plan> {
    let owner = &ctx.user_id;
    let source = ordinary(db, owner, &ctx.session_id)?;
    let tool = if action == Action::Create {
        super::CREATE
    } else {
        super::CONTROL
    };
    if source
        .project_path
        .as_deref()
        .map(Path::new)
        .unwrap_or(default_root)
        != ctx.project_root
        || UserService::new(db)
            .get_settings(owner)?
            .disabled_tools
            .iter()
            .any(|name| name == tool)
    {
        return Err(Failure(changed()));
    }
    let sessions = SessionService::new(db);
    if action == Action::Status {
        if sessions.isolated_context(&source.id)? {
            return Err(Failure(refused(
                "An isolated chat can inspect its own conversation.",
            )));
        }
        if crate::runtime::chat_store::fresh_context_pending(db, owner, &source.id)? {
            return Err(Failure(refused(
                "A fresh chat can inspect other chats after its first completed answer.",
            )));
        }
    }
    let projects = ProjectService::new(db);
    let message = input["message"].as_str().unwrap_or_default().to_owned();
    if action != Action::Create {
        let id = field(input, "sessionId").ok_or_else(|| Failure(changed()))?;
        let target = ordinary(db, owner, id)?;
        if sessions.isolated_context(id)? {
            return Err(Failure(refused(format!("Chat {id} not found."))));
        }
        let root = target
            .project_path
            .as_deref()
            .map(Path::new)
            .unwrap_or(default_root);
        let project_title = if let Some(pid) = &target.project_id {
            let project = projects
                .get(pid, Some(owner))?
                .ok_or_else(|| Failure(changed()))?;
            existing_project(db, owner, project)?.title
        } else {
            None
        };
        let choice = if action.submits() {
            selection(db, id, input, false)?
        } else {
            Default::default()
        };
        let loop_revision = if action == Action::Stop {
            let value: Value = serde_json::from_str(target.metadata.as_deref().unwrap_or("{}"))
                .map_err(|_| Failure(changed()))?;
            Some(
                json!([
                    value["loop"]["id"],
                    value["loop"]["revision"],
                    value["loop"]["status"]
                ])
                .to_string(),
            )
        } else {
            None
        };
        return Ok(Plan {
            action,
            source_project: source.project_id,
            target: Some(id.into()),
            name: target.name.unwrap_or_else(|| "chat".into()),
            root: root.into(),
            project: target.project_id,
            project_title,
            message,
            choice,
            loop_revision,
        });
    }
    let choice = selection(db, &source.id, input, true)?;
    let project = match field(input, "projectId") {
        Some(id) => Some(
            projects
                .get(id, Some(owner))?
                .ok_or_else(|| Failure(refused(format!("Project {id} not found."))))?,
        ),
        None => {
            let path = field(input, "projectRoot")
                .filter(|p| Path::new(p).is_absolute())
                .ok_or_else(|| Failure(refused("projectRoot must be an absolute path.")))?;
            projects.find_by_root(path, "gateway", Some(owner))?
        }
    };
    let (project, project_title, root) = match project {
        Some(p) => {
            let p = existing_project(db, owner, p)?;
            let root = p
                .root_path
                .filter(|s| Path::new(s).is_absolute())
                .ok_or_else(|| {
                    Failure(refused(
                        "The selected project needs a local folder before starting an agent.",
                    ))
                })?;
            (Some(p.id), p.title, PathBuf::from(root))
        }
        None => {
            let root = field(input, "projectRoot").ok_or_else(|| Failure(changed()))?;
            let path = PathGuard::new(&ctx.project_root, &[], true)
                .ok()
                .and_then(|guard| guard.validate(root).ok())
                .filter(|p| p == Path::new(root))
                .ok_or_else(|| {
                    Failure(refused(
                        "Choose an existing project or a folder inside the current project.",
                    ))
                })?;
            (None, None, path)
        }
    };
    let name = field(input, "title").map(str::to_owned).unwrap_or_else(|| {
        let line = js_trim(&message).split('\n').next().unwrap_or("New chat");
        if line.encode_utf16().count() > 60 {
            format!("{}...", crate::text::utf16_truncate(line, 57))
        } else {
            line.to_owned()
        }
    });
    Ok(Plan {
        action,
        source_project: source.project_id,
        target: None,
        name,
        root,
        project,
        project_title,
        message,
        choice,
        loop_revision: None,
    })
}

fn confirm(
    db: &Connection,
    default_root: &Path,
    ctx: &ToolExecutionContext,
    input: &Value,
    plan: &Plan,
) -> Result<Destination> {
    let owner = &ctx.user_id;
    let tx = Transaction::new_unchecked(db, TransactionBehavior::Immediate)?;
    if inspect(&tx, default_root, ctx, plan.action, input)? != *plan
        || ctx.cancellation.is_cancelled()
    {
        return Err(Failure(changed()));
    }
    let user = UserService::new(&tx)
        .find_by_id(owner)?
        .ok_or_else(|| Failure(unavailable()))?;
    let user = AuthUser {
        id: user.id,
        username: user.username,
    };
    let (session, created) = if let Some(id) = &plan.target {
        (ordinary(&tx, owner, id)?, None)
    } else {
        let projects = ProjectService::new(&tx);
        let path = plan.root.to_str().ok_or_else(|| Failure(changed()))?;
        let project = match &plan.project {
            Some(id) => projects
                .get(id, Some(owner))?
                .ok_or_else(|| Failure(changed()))?,
            None => projects.get_or_create_for_root(CreateProject {
                user_id: Some(owner.clone()),
                root_path: Some(path.into()),
                node_id: Some("gateway".into()),
                ..Default::default()
            })?,
        };
        let project = existing_project(&tx, owner, project)?;
        let session = SessionService::new(&tx).create(CreateSession {
            user_id: Some(owner.clone()),
            project_id: Some(project.id.clone()),
            project_path: Some(path.into()),
            name: Some(plan.name.clone()),
            ..Default::default()
        })?;
        projects.touch(&project.id)?;
        let provider = plan
            .choice
            .provider_id
            .as_deref()
            .ok_or_else(|| Failure(changed()))?;
        let mut stored =
            serde_json::Map::from_iter([("chat.provider".to_owned(), json!(provider))]);
        if let Some(model) = &plan.choice.model {
            stored.insert("chat.cliModels".into(), json!({(provider):model}));
        }
        if let Some(mode) = &plan.choice.runtime_mode {
            stored.insert("chat.providerRuntimeMode".into(), json!(mode));
        }
        if let Some(effort) = &plan.choice.reasoning_effort {
            stored.insert("chat.reasoningEffort".into(), json!(effort));
        }
        SessionStateService::new(&tx).set(&session.id, &stored)?;
        (session, Some((plan.project.is_none(), project)))
    };
    if ctx.cancellation.is_cancelled() {
        return Err(Failure(changed()));
    }
    tx.commit()?;
    let href = format!(
        "/chat?sessionId={}",
        url::form_urlencoded::byte_serialize(session.id.as_bytes()).collect::<String>()
    );
    let (mut data, title) = match &created {
        Some((_, project)) => (
            json!({"project":{"id":project.id,"title":project.title,"rootPath":project.root_path,"nodeId":project.node_id},
            "session":session}),
            "Open the new project chat".to_string(),
        ),
        None => (
            json!({"sessionId":session.id,"name":session.name}),
            format!("Open {}", plan.name),
        ),
    };
    data["href"] = json!(href);
    data["pageLinks"] = json!([{"pageId":"chat","title":title,"href":href}]);
    if created.is_some() {
        data["destinationLinks"] = json!([{"label":"Open new project chat","href":href}]);
    }
    Ok(Destination {
        user,
        session,
        data,
        created,
    })
}

impl Plan {
    pub(super) async fn prepare(
        chat: &ChatRoutes,
        ctx: &ToolExecutionContext,
        action: Action,
        input: &Value,
    ) -> std::result::Result<Self, ToolResult> {
        let ctx = ctx.clone();
        let data = input.clone();
        let default_root = chat.project_root.clone();
        let plan = chat
            .auth
            .with_database(move |db| {
                Ok(inspect(db, &default_root, &ctx, action, &data).map_err(|e| e.0))
            })
            .await
            .map_err(|_| unavailable())??;
        Ok(plan)
    }

    /// Check existing paths on the blocking pool, outside the database lock.
    /// No new root is authorized merely by naming it in a tool argument.
    pub(super) async fn check_folder(
        &self,
        ctx: &ToolExecutionContext,
    ) -> std::result::Result<(), ToolResult> {
        if self.action != Action::Create {
            return Ok(());
        }
        let root = self.root.clone();
        let source = ctx.project_root.clone();
        let saved = self.project.is_some();
        let ok = tokio::task::spawn_blocking(move || {
            if !root.is_absolute()
                || !root.is_dir()
                || std::fs::canonicalize(&root).as_deref().ok() != Some(root.as_path())
            {
                return false;
            }
            saved
                || root
                    .to_str()
                    .and_then(|path| {
                        PathGuard::new(&source, &[], true)
                            .ok()?
                            .validate_with_symlink_check(path)
                            .ok()
                    })
                    .as_deref()
                    == Some(root.as_path())
        })
        .await
        .unwrap_or(false);
        if ok {
            Ok(())
        } else {
            Err(refused(
                "The selected folder is inaccessible or outside the approved project.",
            ))
        }
    }

    pub(super) async fn destination(
        &self,
        chat: &ChatRoutes,
        ctx: &ToolExecutionContext,
        input: &Value,
    ) -> std::result::Result<Destination, ToolResult> {
        self.check_folder(ctx).await?;
        let plan = self.clone();
        let ctx = ctx.clone();
        let data = input.clone();
        let default_root = chat.project_root.clone();
        let target = chat
            .auth
            .with_database(move |db| {
                Ok(confirm(db, &default_root, &ctx, &data, &plan).map_err(|e| e.0))
            })
            .await
            .map_err(|_| unavailable())??;
        if let (Some(events), Some((new, project))) = (&chat.user_events, &target.created) {
            if *new {
                events(
                    &target.user.id,
                    "project.created",
                    json!({"project":project}),
                );
            }
            events(
                &target.user.id,
                "chat.created",
                json!({"projectId":project.id,"session":target.session}),
            );
        }
        Ok(target)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_chat_creation_does_not_inherit_full_access() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE session_state(session_id TEXT, key TEXT, value TEXT, updated_at TEXT);
             INSERT INTO session_state VALUES
             ('source','chat.provider','codex','now'),
             ('source','chat.providerRuntimeMode','full-access','now');",
        )
        .unwrap();
        let input = json!({"message":"Check camera support"});
        let choice = selection(&db, "source", &input, true).ok().unwrap();
        assert_eq!(choice.provider_id.as_deref(), Some("codex"));
        assert_eq!(choice.runtime_mode.as_deref(), Some("supervised"));
        assert!(selection(&db, "source", &input, false).is_err());
    }
}
