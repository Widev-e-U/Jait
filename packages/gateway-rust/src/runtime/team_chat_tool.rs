//! Bind the existing team.chat tool to one owner-scoped database transaction.
#[path = "team_direct.rs"]
pub(super) mod direct;
#[path = "team_notify.rs"]
pub(super) mod notify;
use super::{SqlSessions, with_service};
use crate::routes::chat::ChatRoutes;
use crate::{
    db::worker::DatabaseWorker,
    security::consent_executor::{RuntimeMode, ToolExecutionContext},
    services::{
        agent_control::AgentControlService,
        sessions::SessionService,
        team_chat::{
            MilestoneUpdate, PostInput, SessionLookup, TeamChatError, TeamChatService, TeamSender,
            TeamWorkContext, team_root,
        },
        team_handoff_authority,
    },
    tools::{core_io::HostError, team_chat::TeamChat},
};
use direct::DirectRelay;
use futures_util::FutureExt;
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    sync::{Arc, OnceLock, Weak},
};
use tokio::sync::Notify;

#[derive(Clone)]
pub(crate) struct TeamTools {
    db: DatabaseWorker,
    chat: Arc<OnceLock<Weak<ChatRoutes>>>,
    github: Arc<OnceLock<crate::services::agent_github_port::GithubPort>>,
    // Tool calls run on a temporary LocalSet. Admitted turns and push
    // notifications must outlive the source turn's tool executor.
    gateway: tokio::runtime::Handle,
    pub(crate) wake: Arc<Notify>,
}

#[derive(Clone, Default)]
pub(crate) struct Scope {
    pub allowed: Option<HashSet<String>>,
    pub consent_session: Option<String>,
    pub supervised: bool,
}

impl TeamTools {
    pub(crate) fn new(db: DatabaseWorker) -> Self {
        Self {
            db,
            wake: Arc::default(),
            chat: Arc::default(),
            github: Arc::default(),
            gateway: tokio::runtime::Handle::current(),
        }
    }

    pub(crate) fn bind_github(&self, port: crate::services::agent_github_port::GithubPort) {
        assert!(self.github.set(port).is_ok());
    }

    pub(crate) async fn github(&self, input: Value, ctx: &ToolExecutionContext) -> Value {
        use crate::services::agent_github_port::GithubOperation;
        let Some(port) = self.github.get() else {
            return failed("GitHub Apps unavailable.");
        };
        if input.get("agentId").is_some() || ctx.cancellation.is_cancelled() {
            return failed("Only the current agent can inspect its board.");
        }
        let owner = ctx.user_id.clone();
        let session = ctx.session_id.clone();
        let Ok(Some(agent)) = self
            .db
            .run(move |db| Ok(board_agent(db, &owner, &session)?))
            .await
        else {
            return failed("An active assigned agent thread is required.");
        };
        let op = match input["action"].as_str() {
            Some("project") => GithubOperation::Project(ctx.user_id.clone(), agent, input),
            Some("test") => GithubOperation::Test(ctx.user_id.clone(), agent),
            _ => return failed("Expected project or test."),
        };
        tokio::select! {
            _=ctx.cancellation.wait_cancelled()=>failed("Cancelled"),
            result=port(op)=>match result{
                Ok(data)=>json!({"ok":true,"message":"GitHub App result.","data":data}),
                Err(_)=>failed("Check the agent's GitHub App connection, organization, project number and Projects read permission.")
            }
        }
    }

    pub(crate) fn chat_reviewer(
        &self,
    ) -> Option<crate::security::consent_executor::ActionReviewer> {
        self.chat
            .get()
            .map(|weak| crate::routes::chat::actions::reviewer(weak.clone(), self.gateway.clone()))
    }
    pub(crate) fn bind(&self, chat: &Arc<ChatRoutes>) {
        assert!(self.chat.set(Arc::downgrade(chat)).is_ok());
    }

    pub(crate) async fn execute(
        &self,
        input: Value,
        ctx: &ToolExecutionContext,
        scope: Scope,
    ) -> Value {
        let ctx = ctx.clone();
        let send = input["action"] == "send";
        let result = self
            .db
            .run(move |db| {
                let relay = OnceLock::new();
                let result = execute_in_transaction(db, &input, &ctx, scope, &relay)?;
                Ok((result, relay.into_inner()))
            })
            .await;
        match result {
            Ok((value, Some(relay))) if value["ok"] == true => {
                let Some(chat) = self.chat.get().and_then(Weak::upgrade) else {
                    return failed("Direct chat is unavailable.");
                };
                // Dropping this set cancels an admission still in flight. Once
                // admitted, the recipient owns its own lease and cancellation.
                let mut admission = tokio::task::JoinSet::new();
                admission.spawn_on(
                    async move { chat.admit_profile_relay(relay).await },
                    &self.gateway,
                );
                match admission.join_next().await {
                    Some(Ok(Ok(()))) => value,
                    Some(Ok(Err(message))) => failed(message),
                    _ => failed("Direct chat is unavailable."),
                }
            }
            Ok((value, _)) => {
                if send && value["ok"] == true {
                    self.wake.notify_one();
                }
                value
            }
            Err(_) => failed("Team chat operation failed."),
        }
    }
}

fn board_agent(db: &Connection, owner: &str, session: &str) -> rusqlite::Result<Option<String>> {
    if let Some((agent, _)) =
        crate::services::persona_self_check::assigned_room(db, owner, session)?
    {
        return Ok(Some(agent));
    }
    if AgentControlService::new(db, &String::new).is_halted(owner)? {
        return Ok(None);
    }
    let mut stmt = db.prepare(
        "SELECT t.id,t.persona_agent_id FROM agent_threads t
        JOIN sessions s ON s.id=t.session_id AND s.user_id=t.user_id
        WHERE t.user_id=?1 AND s.id=?2 AND t.kind='delivery' AND t.status='running'
          AND s.status='active' AND t.persona_agent_id IS NOT NULL LIMIT 2",
    )?;
    let mut rows = stmt.query(params![owner, session])?;
    let Some(row) = rows.next()? else {
        return Ok(None);
    };
    let thread: String = row.get(0)?;
    let agent: String = row.get(1)?;
    if rows.next()?.is_some() {
        return Ok(None);
    }
    with_service(db, |service| {
        let work = service.work_for_session(owner, &thread, None)?;
        let profile = service.profile_for_session(owner, &thread)?;
        (work.agent_id == agent && profile.id == agent && !profile.paused).then_some(agent)
    })
}

fn failed(message: &str) -> Value {
    json!({"ok":false,"message":message})
}

// The service implements each port synchronously. Keeping validation, sender
// resolution, durable fan-out and the private grant in one transaction means a
// delivery can never be claimed without its grant, even on a concurrent retry.
#[cfg(test)]
fn execute(
    db: &Connection,
    input: &Value,
    ctx: &ToolExecutionContext,
    scope: Scope,
) -> rusqlite::Result<Value> {
    execute_in_transaction(db, input, ctx, scope, &OnceLock::new())
}

fn execute_in_transaction(
    db: &Connection,
    input: &Value,
    ctx: &ToolExecutionContext,
    scope: Scope,
    relay: &OnceLock<DirectRelay>,
) -> rusqlite::Result<Value> {
    if ctx.cancellation.is_cancelled() {
        return Ok(failed("Cancelled"));
    }
    let tx = Transaction::new_unchecked(db, TransactionBehavior::Immediate)?;
    let owner = &ctx.user_id;
    let session = &ctx.session_id;
    let Some(source) = SessionService::new(&tx)
        .get(session, Some(owner))?
        .filter(|s| s.status.as_deref() == Some("active"))
    else {
        return Ok(failed("Source chat not found."));
    };
    let mut statement =
        tx.prepare("SELECT id FROM agent_threads WHERE user_id=?1 AND session_id=?2 LIMIT 2")?;
    let threads = statement
        .query_map(params![owner, session], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    drop(statement);
    if threads.len() > 1 {
        return Ok(failed("Ambiguous source thread."));
    }
    let thread = threads.first().map(String::as_str);
    let source_id = thread.unwrap_or(session);
    let work = with_service(&tx, |s| s.work_for_session(owner, source_id, None))?;
    // Session metadata is editable by its owner. Only a linked delivery thread
    // is a work identity. A caller cannot turn a regular chat into a worker.
    if thread.is_none() && work.is_some() {
        return Ok(failed("Work chat has no delivery thread."));
    }
    let mut scope = scope;
    if let Some(thread) = thread
        && let Some(inherited) = team_handoff_authority::for_thread(&tx, owner, thread)?
    {
        scope.supervised |= inherited.requires_supervision();
        scope.consent_session = Some(inherited.consent_session_id);
        if let Some(allowed) = inherited.allowed_tools {
            scope.intersect(allowed.into_iter().collect());
        }
    }
    let persona = with_service(&tx, |s| s.profile_for_session(owner, source_id))?;
    if let Some(agent) = &persona {
        if agent.paused {
            return Ok(failed("Agent is paused."));
        }
        let raw: String = tx.query_row(
            "SELECT data FROM persona_agents WHERE id=?1 AND user_id=?2",
            params![agent.id, owner],
            |r| r.get(0),
        )?;
        let Ok(profile) = serde_json::from_str::<Value>(&raw) else {
            return Ok(failed("Invalid agent profile."));
        };
        if let Some(tools) = profile.get("allowedTools") {
            let Ok(mut tools) = serde_json::from_value::<HashSet<String>>(tools.clone()) else {
                return Ok(failed("Invalid agent tool restrictions."));
            };
            if !tools.is_empty() {
                tools.extend(
                    ["team.chat", "todo", "tools.search", "jait.catalog"].map(str::to_owned),
                );
                scope.intersect(tools);
            }
        }
    }
    if scope
        .allowed
        .as_ref()
        .is_some_and(|tools| !tools.contains("team.chat"))
    {
        return Ok(failed("Team chat is outside this turn's permissions."));
    }
    if !matches!(input["action"].as_str(), Some("list" | "get"))
        && AgentControlService::new(&tx, &String::new).is_halted(owner)?
    {
        return Ok(failed("Agents are halted."));
    }
    let mut out = {
        let host = Host {
            db: &tx,
            ctx,
            scope,
            thread,
            work,
            persona,
            project: source.project_id.as_deref(),
            explicit_room: input["roomId"].as_str(),
            relay,
        };
        let adapter = TeamChat {
            service: Arc::new(|method, args, host: &Host<'_>| {
                Box::pin(std::future::ready(host.call(method, &args).map(Some)))
            }),
            retry_key: Arc::new(|| crate::db::identifiers::uuidv7().to_string()),
        };
        let context = json!({"userId":owner,"sessionId":source_id,"actionId":ctx.action_id, "directRelay":true});
        let Some(out) = adapter.execute(input, &context, &host).now_or_never() else {
            return Ok(failed("Team chat service did not finish."));
        };
        out
    };
    if ctx.cancellation.is_cancelled() {
        return Ok(failed("Cancelled"));
    }
    if out["ok"] == true {
        if let Some(room) = out["data"]["room"]["id"].as_str() {
            let href = format!(
                "/?panel=team-chats&teamRoom={}",
                url::form_urlencoded::byte_serialize(room.as_bytes()).collect::<String>()
            );
            out["data"]["destinationLinks"] = json!([{"label":"Open team chat","href":href}]);
        }
        if input["action"] == "send"
            && let Some(id) = out["data"]["room"]["id"].as_str()
        {
            let refreshed = with_service(&tx, |service| service.get(owner, id))?;
            if let Ok(room) = refreshed {
                out["data"]["room"] = json!(room);
            }
        }
        tx.commit()?;
    }
    Ok(out)
}

impl Scope {
    fn intersect(&mut self, tools: HashSet<String>) {
        if let Some(earlier) = self.allowed.as_mut() {
            earlier.retain(|name| tools.contains(name))
        } else {
            self.allowed = Some(tools)
        }
    }
}

struct Host<'a> {
    db: &'a Connection,
    ctx: &'a ToolExecutionContext,
    scope: Scope,
    thread: Option<&'a str>,
    work: Option<TeamWorkContext>,
    persona: Option<crate::services::team_chat::PersonaAgentProfile>,
    project: Option<&'a str>,
    explicit_room: Option<&'a str>,
    relay: &'a OnceLock<DirectRelay>,
}

type ResultValue = Result<Value, HostError>;
fn error(message: &str) -> HostError {
    HostError::Error(message.to_owned())
}
fn invalid(_: rusqlite::Error) -> HostError {
    error("Could not persist team chat changes.")
}
fn denied(reason: TeamChatError) -> HostError {
    HostError::Error(reason.to_string())
}
fn strings(value: &Value) -> Result<Vec<String>, HostError> {
    serde_json::from_value(value.clone()).map_err(|_| error("Expected a list of strings."))
}

fn normalize_project_path_for_scope(path: &str) -> String {
    let bytes = path.as_bytes();
    let drive = bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'/' | b'\\');
    if drive || path.starts_with("\\\\") {
        let replaced = path.replace('\\', "/");
        let (prefix, rest) = if let Some(unc) = replaced.strip_prefix("//") {
            ("//".to_owned(), unc)
        } else if replaced.len() >= 2 {
            (replaced[..2].to_owned(), &replaced[2..])
        } else {
            (String::new(), replaced.as_str())
        };
        let mut segments = Vec::new();
        for segment in rest.split('/') {
            match segment {
                "" | "." => {}
                ".." => {
                    segments.pop();
                }
                other => segments.push(other),
            }
        }
        if prefix.len() == 2 {
            format!("{}\\{}", prefix, segments.join("\\")).to_lowercase()
        } else {
            format!("//{}", segments.join("/")).to_lowercase()
        }
    } else {
        let absolute = if path.starts_with('/') {
            std::path::PathBuf::from(path)
        } else {
            std::env::current_dir().unwrap_or_default().join(path)
        };
        let mut segments = Vec::new();
        for component in absolute.components() {
            match component {
                std::path::Component::RootDir | std::path::Component::CurDir => {}
                std::path::Component::ParentDir => {
                    segments.pop();
                }
                std::path::Component::Normal(part) => {
                    segments.push(part.to_string_lossy().into_owned())
                }
                _ => {}
            }
        }
        format!("/{}", segments.join("/"))
    }
}

#[allow(clippy::too_many_arguments)]
fn validate_handoff_scope(
    room_project_path: Option<&str>,
    sender_kind: &str,
    sender_id: &str,
    recipients: &[String],
    target: Option<&str>,
    executable: bool,
    bound_project: Option<&str>,
    source_in_room: bool,
) -> Result<(), &'static str> {
    if sender_kind == "agent"
        && executable
        && target.is_none()
        && recipients.iter().any(|recipient| recipient == sender_id)
    {
        return Err(
            "You cannot assign a new work thread to yourself. Continue in your current thread, pass targetSessionId to follow up on an existing thread, or address another team member.",
        );
    }
    if executable
        && !recipients.is_empty()
        && let (Some(bound), Some(room_project)) = (bound_project, room_project_path)
        && !source_in_room
        && normalize_project_path_for_scope(bound) != normalize_project_path_for_scope(room_project)
    {
        return Err(
            "This handoff is scoped to the source project. Ask the user to start work in the other project directly.",
        );
    }
    Ok(())
}

impl Host<'_> {
    fn sender(&self, service: &TeamChatService<'_>, room: &str) -> Result<TeamSender, HostError> {
        let owner = &self.ctx.user_id;
        let session = SqlSessions(self.db).get_by_id(owner, &self.ctx.session_id);
        service
            .sender(
                owner,
                self.thread.unwrap_or(&self.ctx.session_id),
                room,
                session.as_ref(),
                self.work.as_ref(),
                self.persona.as_ref(),
            )
            .map_err(denied)
    }

    fn call(&self, method: &str, args: &[Value]) -> ResultValue {
        let owner = &self.ctx.user_id;
        if args.first().and_then(Value::as_str) != Some(owner)
            || self.ctx.cancellation.is_cancelled()
        {
            return Err(error("Source chat is unavailable."));
        }
        let arg = |i: usize| args.get(i).unwrap_or(&Value::Null);
        let text = |i: usize| arg(i).as_str().unwrap_or_default();
        let opt = |i: usize| arg(i).as_str().map(str::to_owned);
        let source = self.thread.unwrap_or(&self.ctx.session_id);
        with_service(self.db, |service| {
            match method {
                "list" => {
                    let mut rooms = service.list(owner);
                    if let Some(work) = &self.work {
                        rooms.retain(|room| room.id == work.room_id)
                    }
                    return Ok(json!(rooms));
                }
                "workForSession" => return Ok(json!(self.work)),
                "directRelay" => return self.direct(service, text(1), text(2)),
                "threadById" => return Ok(self.thread.map_or(Value::Null, |id| json!({"id":id}))),
                "ensureRoom" => {
                    if let Some(room) = self.explicit_room {
                        let current = service.get(owner, room).map_err(denied)?;
                        if current.root_agent_id != text(1) {
                            return Err(error("Team room changed."));
                        }
                        // A relay to an explicit group must never create a second hierarchy room.
                        return Ok(json!(current));
                    }
                    let agent = text(1);
                    let root = team_root(agent, &service.agents(owner)).map_err(denied)?;
                    if let Some(room) = service.find_room(owner, agent).map_err(denied)? {
                        return Ok(json!(room));
                    }
                    if self.persona.is_some() && self.work.is_none() {
                        return Err(error("Direct chats never create team chats."));
                    }
                    if service.members(owner, &root).len() < 2 {
                        return Err(error(
                            "This agent has no team. Open the agent's direct chat.",
                        ));
                    }
                    return Ok(json!(
                        service
                            .ensure_room(owner, agent, Some(source))
                            .map_err(denied)?
                    ));
                }
                _ => {}
            }
            let room_id = if method == "sender" { text(2) } else { text(1) };
            if self
                .work
                .as_ref()
                .is_some_and(|work| work.room_id != room_id)
            {
                return Err(error("The work chat belongs to another team room."));
            }
            let room = service.get(owner, room_id).map_err(denied)?;
            match method {
                "get" => return Ok(json!(room)),
                "roomMembers" => {
                    return Ok(json!(service.room_members(owner, room_id).map_err(denied)?));
                }
                "history" => return Ok(json!(service.history(owner, room_id).map_err(denied)?)),
                "deliveries" => {
                    return Ok(json!(service.deliveries(owner, room_id).map_err(denied)?));
                }
                _ => {}
            }
            let sender = self.sender(service, room_id)?;
            let saved = match method {
                "sender" => return Ok(json!(sender)),
                "setGoal" => service.set_goal(owner, room_id, text(2), strings(arg(3))?, &sender),
                "updateMilestone" => service.update_milestone(
                    owner,
                    room_id,
                    &MilestoneUpdate {
                        criterion: arg(2).as_i64(),
                        status: opt(3),
                        evidence: strings(arg(4))?,
                        owner_id: opt(5),
                        blocked_reason: opt(6),
                        expected_revision: arg(7).as_u64(),
                        depends_on: serde_json::from_value(arg(9).clone()).map_err(|_| {
                            error("Use a list of zero-based criterion indices for dependsOn.")
                        })?,
                    },
                    &sender,
                ),
                "completeGoal" => service.complete_goal(owner, room_id, strings(arg(2))?, &sender),
                "postRouted" => return self.post(service, room, sender, arg(2)),
                _ => return Err(error("Unknown team chat action.")),
            }
            .map_err(denied)?;
            if service.get(owner, room_id).map_err(denied)? != saved {
                return Err(error("Could not save team goal."));
            }
            Ok(json!(saved))
        })
        .map_err(invalid)?
    }

    fn post(
        &self,
        service: &mut TeamChatService<'_>,
        mut room: crate::services::team_chat::TeamRoom,
        sender: TeamSender,
        options: &Value,
    ) -> ResultValue {
        let owner = &self.ctx.user_id;
        let optional = |field: &str| options[field].as_str().map(str::to_owned);
        let key = optional("clientKey").unwrap_or_default();
        let prior: Option<String> = self
            .db
            .query_row(
                "SELECT id FROM team_room_messages WHERE room_id=?1 AND client_key=?2",
                params![room.id, key],
                |r| r.get(0),
            )
            .optional()
            .map_err(invalid)?;
        let privileged = self.ctx.runtime_mode == RuntimeMode::FullAccess && !self.scope.supervised;
        let target = optional("targetSessionId");
        let id = room.id.clone();
        if prior.is_none()
            && sender.kind == "chat"
            && let (Some(project), Some(root)) = (self.project, self.ctx.project_root.to_str())
        {
            // Only a regular chat can bind a new room. A delivery's worktree
            // is not a new project root and cannot change the room binding.
            if room.project_path.is_none()
                && self.thread.is_none()
                && room.project_id.as_deref().is_none_or(|p| p == project)
            {
                room.project_id = Some(project.to_owned());
                room.project_path = Some(root.to_owned());
                if self
                    .db
                    .execute(
                        "UPDATE team_rooms SET data=?3 WHERE id=?1 AND user_id=?2",
                        params![id, owner, json!(room).to_string()],
                    )
                    .map_err(invalid)?
                    != 1
                {
                    return Err(error("Team room is unavailable."));
                }
            }
        }
        let mut source_in_room = false;
        if prior.is_none() {
            let kind = optional("kind");
            let executable = sender.kind != "agent"
                || target.is_some()
                || matches!(kind.as_deref(), Some("assignment" | "question" | "review"));
            let explicit_recipients = options.get("recipientIds").map(strings).transpose()?;
            let recipients: Vec<String> = match explicit_recipients {
                Some(recipients) => recipients,
                None if matches!(sender.kind.as_str(), "user" | "chat") => {
                    vec![room.root_agent_id.clone()]
                }
                None => Vec::new(),
            };
            let bound_project = if sender.kind == "user" {
                None
            } else {
                self.db
                    .query_row(
                        "SELECT project_path FROM sessions WHERE id=?1 AND user_id=?2",
                        params![self.ctx.session_id.as_str(), owner],
                        |row| row.get::<_, Option<String>>(0),
                    )
                    .optional()
                    .map_err(invalid)?
                    .flatten()
            };
            source_in_room = self
                .work
                .as_ref()
                .is_some_and(|work| work.room_id == room.id)
                || (executable
                    && sender.kind == "agent"
                    && self.thread.is_some()
                    && crate::services::persona_self_check::assigned_room(
                        self.db,
                        owner,
                        &self.ctx.session_id,
                    )
                    .map_err(invalid)?
                    .is_some_and(|(agent, id)| agent == sender.id && id == room.id));
            validate_handoff_scope(
                room.project_path.as_deref(),
                &sender.kind,
                &sender.id,
                &recipients,
                target.as_deref(),
                executable,
                bound_project.as_deref(),
                source_in_room,
            )
            .map_err(error)?;
            if sender.kind != "user"
                && let Some(target_id) = target.as_deref()
            {
                let target_provider: Option<String> = self
                    .db
                    .query_row(
                        "SELECT provider_id FROM agent_threads WHERE id=?1 AND user_id=?2",
                        params![target_id, owner],
                        |row| row.get::<_, Option<String>>(0),
                    )
                    .optional()
                    .map_err(invalid)?
                    .flatten();
                let Some(target_provider) = target_provider.filter(|_| privileged) else {
                    return Err(error(
                        "A supervised chat must authorize a new assignment before starting work.",
                    ));
                };
                let recipient_agent = recipients.first().cloned().unwrap_or_default();
                let profile: Option<String> = self
                    .db
                    .query_row(
                        "SELECT data FROM persona_agents WHERE id=?1 AND user_id=?2",
                        params![recipient_agent, owner],
                        |row| row.get(0),
                    )
                    .optional()
                    .map_err(invalid)?;
                let target_has_tools = profile
                    .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
                    .and_then(|profile| profile.get("allowedTools").cloned())
                    .and_then(|tools| serde_json::from_value::<Vec<String>>(tools).ok())
                    .is_some_and(|tools| !tools.is_empty());
                let has_authority_tools = self.scope.allowed.is_some();
                if target_provider != "jait" && (has_authority_tools || target_has_tools) {
                    return Err(error(
                        "The target provider cannot enforce this handoff's tool limits. Choose a Jait work thread.",
                    ));
                }
            }
        }
        let message = service
            .post_routed(
                owner,
                &id,
                PostInput {
                    content: optional("content").unwrap_or_default(),
                    sender,
                    kind: optional("kind"),
                    recipient_ids: options.get("recipientIds").map(strings).transpose()?,
                    client_key: key,
                    parent_message_id: self.work.as_ref().map(|w| w.message_id.clone()),
                    work_session_id: optional("workSessionId"),
                    work_thread_id: self.thread.map(str::to_owned),
                    target_session_id: target,
                    routing_decision: None,
                    attachments: None,
                },
            )
            .map_err(denied)?;
        if let Some(existing) = prior {
            if existing != message.id {
                return Err(error("Team chat retry conflict."));
            }
            return Ok(json!(message));
        }
        let executable = message.sender.kind != "agent"
            || message.target_session_id.is_some()
            || matches!(message.kind.as_str(), "assignment" | "question" | "review");
        if executable && !message.recipient_ids.is_empty() {
            let Some(project) = self.project else {
                return Err(error("Team delivery requires an authorized project."));
            };
            let Some(root) = self.ctx.project_root.to_str() else {
                return Err(error("Project is unavailable."));
            };
            if !crate::services::projects::local_execution_allowed(self.db, owner, Some(project))
                .map_err(invalid)?
                || !crate::services::projects::ProjectService::new(self.db)
                    .get(project, Some(owner))
                    .map_err(invalid)?
                    .is_some_and(|p| p.root_path.is_some() && p.root_path == room.project_path)
            {
                return Err(error("The team project is unavailable."));
            }
            if room.project_id.as_deref() != Some(project)
                || (!source_in_room && room.project_path.as_deref() != Some(root))
            {
                return Err(error("Team room is bound to another project."));
            }
            let count:i64=self.db.query_row("SELECT count(*) FROM team_room_deliveries d JOIN agent_threads t ON t.id=d.session_id AND t.user_id=?1 AND t.persona_agent_id=d.agent_id WHERE d.room_id=?2 AND d.message_id=?3",params![owner,id,message.id],|r|r.get(0)).map_err(invalid)?;
            if count != message.recipient_ids.len() as i64 {
                return Err(error("Could not queue all team recipients."));
            }
        }
        let allowed = self.scope.allowed.as_ref().map(|tools| {
            let mut names = tools.iter().cloned().collect::<Vec<_>>();
            names.sort();
            names
        });
        team_handoff_authority::ThreadHandoff::relay(
            privileged,
            allowed,
            self.scope
                .consent_session
                .as_deref()
                .unwrap_or(&self.ctx.session_id),
            None,
        )
        .store(self.db, owner, &id, &message.id)
        .map_err(invalid)?;
        Ok(json!(message))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        security::consent_executor::ExecutionOrigin,
        services::{
            projects::{CreateProject, ProjectService},
            sessions::CreateSession,
        },
    };

    pub(super) fn fixture() -> (Connection, ToolExecutionContext) {
        let db = Connection::open_in_memory().unwrap();
        crate::db::migrate_database(&db).unwrap();
        db.execute_batch(r#"
            INSERT INTO users (id,username,password_hash,created_at,updated_at) VALUES ('owner','owner','unused','now','now'),('other','other','unused','now','now');
            INSERT INTO persona_agents VALUES ('worker','owner','{"name":"Worker","providerId":"jait"}','now');
            INSERT INTO team_rooms VALUES('room','owner','worker','{"id":"room","rootAgentId":"worker","name":"Review"}');
            INSERT INTO team_rooms VALUES('private','other','stranger','{"id":"private","rootAgentId":"stranger","name":"Private"}');
        "#).unwrap();
        let project = ProjectService::new(&db)
            .create(CreateProject {
                root_path: Some("/repo".into()),
                user_id: Some("owner".into()),
                ..Default::default()
            })
            .unwrap();
        let session = SessionService::new(&db)
            .create(CreateSession {
                user_id: Some("owner".into()),
                project_id: Some(project.id),
                project_path: Some("/repo".into()),
                ..Default::default()
            })
            .unwrap();
        let context = ToolExecutionContext {
            user_id: "owner".into(),
            session_id: session.id,
            action_id: "action".into(),
            project_root: "/repo".into(),
            origin: ExecutionOrigin::Agent,
            runtime_mode: RuntimeMode::Guarded,
            cancellation: Default::default(),
            on_output: None,
            on_nested_event: None,
        };
        (db, context)
    }

    fn send() -> Value {
        json!({"action":"send","roomId":"room","content":"Read the file.","recipientIds":["worker"]})
    }

    pub(super) fn solo(db: &Connection) -> Value {
        let profile = json!({"id":"solo","name":"Solo","providerId":"jait","model":"fixture","persona":"Review only",
            "avatar":"Nova","skillIds":[],"repositoryIds":[],"allowedTools":["file.read","terminal.run"],"paused":false,
            "schedule":{"kind":"adaptive","rules":""},"notificationChannels":[],"notificationEvents":[]});
        db.execute(
            "INSERT INTO persona_agents VALUES('solo','owner',?1,'now')",
            [profile.to_string()],
        )
        .unwrap();
        json!({"action":"send","agentId":"solo","content":"Review the project."})
    }

    fn solo_with_chat(db: &Connection, ctx: &ToolExecutionContext) -> Value {
        let input = solo(db);
        let source = SessionService::new(db)
            .get(&ctx.session_id, Some("owner"))
            .unwrap()
            .unwrap();
        super::super::profile_chat_in_transaction(db, "owner", "solo", Some(&source))
            .unwrap()
            .unwrap();
        let tools: String = db
            .query_row(
                "SELECT json_extract(data, '$.allowedTools') FROM persona_agents WHERE id='solo'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(tools, "[]");
        input
    }

    #[test]
    fn relay_cannot_create_a_direct_chat() {
        let (db, ctx) = fixture();
        let input = solo(&db);
        let slot = OnceLock::new();
        let result = execute_in_transaction(&db, &input, &ctx, Scope::default(), &slot).unwrap();
        assert_eq!(result["ok"], false);
        assert!(slot.get().is_none());
        assert_eq!(
            db.query_row("SELECT count(*) FROM sessions", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            1
        );
    }

    #[test]
    fn agent_only_message_stays_private_when_the_agent_has_reports() {
        let (db, ctx) = fixture();
        let input = solo_with_chat(&db, &ctx);
        db.execute(
            "UPDATE persona_agents SET data=json_set(data,'$.reportsToId','solo') WHERE id='worker'",
            [],
        )
        .unwrap();
        let slot = OnceLock::new();
        let result = execute_in_transaction(&db, &input, &ctx, Scope::default(), &slot).unwrap();
        assert_eq!(result["ok"], true, "{result}");
        assert!(slot.into_inner().unwrap().valid(&db).unwrap());
        assert_eq!(
            db.query_row(
                "SELECT COUNT(*) FROM team_rooms WHERE root_agent_id='solo'",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
            0
        );
    }

    #[test]
    fn solo_recipient_reuses_a_private_chat_and_inherits_the_source_grant() {
        let (db, ctx) = fixture();
        let input = solo_with_chat(&db, &ctx);
        let scope = Scope {
            allowed: Some(["team.chat", "file.read"].map(str::to_owned).into()),
            ..Default::default()
        };
        let mut ids = Vec::new();
        for _ in 0..2 {
            let slot = OnceLock::new();
            let result = execute_in_transaction(&db, &input, &ctx, scope.clone(), &slot).unwrap();
            assert_eq!(result["ok"], true, "{result}");
            let relay = slot.into_inner().unwrap();
            assert!(relay.valid(&db).unwrap());
            assert_eq!(result["data"]["sessionId"], relay.session);
            assert_eq!(
                result["data"]["destinationLinks"][0]["href"],
                format!("/chat?sessionId={}", relay.session)
            );
            assert!(!result.to_string().contains("allowedTools"));
            assert!(relay.prompt.contains("Review the project."));
            let grant = relay.grant.as_ref().unwrap();
            assert!(grant.requires_supervision());
            assert_eq!(grant.consent_session_id, ctx.session_id);
            assert_eq!(
                grant.allowed_tools.as_deref().unwrap(),
                ["file.read", "team.chat"]
            );
            ids.push(relay.session);
        }
        assert_eq!(ids[0], ids[1]);
        assert_eq!(
            db.query_row(
                "SELECT COUNT(*) FROM team_rooms WHERE root_agent_id='solo'",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
            0
        );
        let mut from_profile = ctx.clone();
        from_profile.session_id = ids[0].clone();
        assert_eq!(
            execute(&db, &input, &from_profile, Scope::default()).unwrap()["ok"],
            false
        );
    }

    #[test]
    fn external_provider_team_follow_up_is_rejected_by_tool_limits() {
        let (db, mut ctx) = fixture();
        ctx.runtime_mode = RuntimeMode::FullAccess;
        db.execute_batch(
            "UPDATE persona_agents SET data=json_set(data,'$.providerId','codex') WHERE id='worker'",
        )
        .unwrap();
        let scope = Scope {
            allowed: Some(["team.chat", "file.read"].map(str::to_owned).into()),
            consent_session: Some("original".into()),
            ..Default::default()
        };
        let slot = OnceLock::new();
        let first = execute_in_transaction(&db, &send(), &ctx, scope.clone(), &slot).unwrap();
        assert_eq!(first["ok"], true, "{first}");
        let thread: String = db
            .query_row(
                "SELECT session_id FROM team_room_deliveries LIMIT 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let mut follow = send();
        follow["targetSessionId"] = json!(thread);
        follow["content"] = json!("Follow up in the existing external-provider thread.");
        ctx.action_id = "follow-up".into();
        let slot = OnceLock::new();
        let second = execute_in_transaction(&db, &follow, &ctx, scope, &slot).unwrap();
        assert_eq!(second["ok"], false, "{second}");
        assert!(
            second
                .to_string()
                .contains("target provider cannot enforce"),
            "{second}"
        );
        assert_eq!(
            db.query_row("SELECT count(*) FROM team_room_deliveries", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            1
        );
    }

    #[test]
    fn direct_relay_to_external_provider_preserves_allowlist_and_consent() {
        let (db, ctx) = fixture();
        let input = solo_with_chat(&db, &ctx);
        db.execute_batch(
            "UPDATE persona_agents SET data=json_set(data,'$.providerId','codex') WHERE id='solo'",
        )
        .unwrap();
        let consent = SessionService::new(&db)
            .create(CreateSession {
                user_id: Some(ctx.user_id.clone()),
                ..Default::default()
            })
            .unwrap();
        let scope = Scope {
            allowed: Some(["team.chat", "file.read"].map(str::to_owned).into()),
            consent_session: Some(consent.id.clone()),
            ..Default::default()
        };
        let slot = OnceLock::new();
        let result = execute_in_transaction(&db, &input, &ctx, scope, &slot).unwrap();
        assert_eq!(result["ok"], true, "{result}");
        let relay = slot.into_inner().unwrap();
        assert!(relay.valid(&db).unwrap());
        let grant = relay.grant.as_ref().unwrap();
        assert!(grant.requires_supervision());
        assert_eq!(grant.consent_session_id, consent.id);
        assert_eq!(
            grant.allowed_tools.as_deref().unwrap(),
            ["file.read", "team.chat"]
        );
    }

    #[test]
    fn provider_change_invalidates_pending_relay_and_fresh_request_uses_new_provider() {
        let (db, ctx) = fixture();
        let input = solo_with_chat(&db, &ctx);
        let prepare = || {
            let slot = OnceLock::new();
            let result =
                execute_in_transaction(&db, &input, &ctx, Scope::default(), &slot).unwrap();
            assert_eq!(result["ok"], true, "{result}");
            slot.into_inner().unwrap()
        };
        let pending = prepare();
        assert!(pending.valid(&db).unwrap());
        db.execute(
            "UPDATE persona_agents SET data=json_set(data,'$.providerId','codex') WHERE id='solo'",
            [],
        )
        .unwrap();
        assert!(!pending.valid(&db).unwrap());
        let fresh = prepare();
        assert_eq!(fresh.agent.provider_id, "codex");
        assert!(fresh.valid(&db).unwrap());
    }

    #[test]
    fn solo_handoff_rechecks_cancellation_project_and_agent_before_start() {
        for change in [
            "UPDATE persona_agents SET data=json_set(data,'$.paused',json('true')) WHERE id='solo'",
            "UPDATE sessions SET project_path='/elsewhere' WHERE id=(SELECT json_extract(data,'$.chatSessionId') FROM persona_agents WHERE id='solo')",
            "UPDATE sessions SET status='archived'",
        ] {
            let (db, ctx) = fixture();
            let input = solo_with_chat(&db, &ctx);
            let slot = OnceLock::new();
            let value = execute_in_transaction(&db, &input, &ctx, Scope::default(), &slot).unwrap();
            assert_eq!(value["ok"], true, "{value}");
            let relay = slot.into_inner().unwrap();
            assert!(relay.valid(&db).unwrap());
            db.execute(change, []).unwrap();
            assert!(!relay.valid(&db).unwrap(), "{change}");
            assert_eq!(
                execute(&db, &input, &ctx, Scope::default()).unwrap()["ok"],
                false
            );
            ctx.cancellation.cancel();
            assert!(!relay.valid(&db).unwrap());
        }
    }

    #[test]
    fn retry_is_idempotent_and_cannot_rewrite_the_private_handoff() {
        let (db, mut ctx) = fixture();
        let scope = Scope {
            allowed: Some(HashSet::from([
                "file.read".to_owned(),
                "team.chat".to_owned(),
            ])),
            consent_session: Some("original".into()),
            supervised: true,
        };
        let out = execute(&db, &send(), &ctx, scope).unwrap();
        assert_eq!(out["ok"], true, "{out}");
        assert_eq!(out["data"]["message"]["sender"]["kind"], "chat");
        assert_eq!(out["data"]["message"]["kind"], "relay");
        assert_eq!(
            out["data"]["destinationLinks"][0]["href"],
            "/?panel=team-chats&teamRoom=room"
        );
        assert_eq!(out["data"]["deliveries"].as_array().unwrap().len(), 1);
        assert!(!out.to_string().contains("handoffAuthority"));
        let thread = out["data"]["deliveries"][0]["sessionId"].as_str().unwrap();
        ctx.runtime_mode = RuntimeMode::FullAccess;
        let second = execute(&db, &send(), &ctx, Scope::default()).unwrap();
        assert_eq!(
            second["data"]["message"]["id"],
            out["data"]["message"]["id"]
        );
        assert_eq!(
            db.query_row("SELECT count(*) FROM team_room_deliveries", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            1
        );
        assert_eq!(
            db.query_row(
                "SELECT working_directory FROM agent_threads WHERE id=?1",
                [thread],
                |r| r.get::<_, String>(0)
            )
            .unwrap(),
            "/repo"
        );
        db.execute_batch("UPDATE team_room_deliveries SET status='running'")
            .unwrap();
        let saved = team_handoff_authority::for_thread(&db, "owner", thread)
            .unwrap()
            .unwrap();
        assert!(saved.requires_supervision());
        assert_eq!(saved.consent_session_id, "original");
        assert_eq!(saved.allowed_tools.unwrap(), ["file.read", "team.chat"]);
        let read = execute(
            &db,
            &json!({"action":"get","roomId":"room"}),
            &ctx,
            Scope::default(),
        )
        .unwrap();
        assert_eq!(read["data"]["messages"].as_array().unwrap().len(), 1);
        assert!(!read.to_string().contains("handoffAuthority"));
    }

    #[test]
    fn source_owner_scope_cancellation_and_goal_authority_are_mandatory() {
        let (db, mut ctx) = fixture();
        let list = execute(&db, &json!({"action":"list"}), &ctx, Scope::default()).unwrap();
        assert_eq!(list["data"]["rooms"].as_array().unwrap().len(), 1);
        for input in [
            json!({"action":"get","roomId":"private"}),
            json!({"action":"goal","roomId":"room","content":"Goal","criteria":["Done"]}),
            json!({"action":"send","roomId":"room","recipientIds":["unknown"],"content":"test"}),
        ] {
            assert_eq!(
                execute(&db, &input, &ctx, Scope::default()).unwrap()["ok"],
                false
            );
        }
        assert_eq!(
            execute(
                &db,
                &send(),
                &ctx,
                Scope {
                    allowed: Some(HashSet::new()),
                    ..Default::default()
                }
            )
            .unwrap()["ok"],
            false
        );
        ctx.user_id = "other".into();
        assert_eq!(
            execute(&db, &send(), &ctx, Scope::default()).unwrap()["ok"],
            false
        );
        ctx.user_id = "owner".into();
        ctx.cancellation.cancel();
        assert_eq!(
            execute(&db, &send(), &ctx, Scope::default()).unwrap()["ok"],
            false
        );
        assert_eq!(
            db.query_row("SELECT count(*) FROM team_room_messages", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            0
        );
    }

    #[test]
    fn readback_rejects_rewritten_team_goal_and_milestone() {
        let (db, ctx) = fixture();
        let project_id = SessionService::new(&db)
            .get(&ctx.session_id, Some("owner"))
            .unwrap()
            .unwrap()
            .project_id
            .unwrap();
        db.execute(
            "UPDATE team_rooms SET data=json_set(data,'$.projectId',?1,'$.projectPath','/repo')
             WHERE id='room'",
            [&project_id],
        )
        .unwrap();
        db.execute(
            "INSERT INTO agent_threads
             (id, user_id, session_id, title, provider_id, persona_agent_id, created_at, updated_at)
             VALUES ('coordinator', 'owner', ?1, 'Review', 'jait', 'worker', 'now', 'now')",
            [&ctx.session_id],
        )
        .unwrap();
        db.execute_batch(
            r#"INSERT INTO persona_agents VALUES
                ('reviewer','owner','{"name":"Reviewer","providerId":"jait","reportsToId":"worker"}','now');"#,
        )
        .unwrap();

        let call = |input: &Value| execute(&db, input, &ctx, Scope::default()).unwrap();
        let goal = |room| json!({"action":"goal","roomId":room,"content":"Review","criteria":["Check the result"]});
        let read_room = || {
            db.query_row("SELECT data FROM team_rooms WHERE id = 'room'", [], |row| {
                row.get::<_, String>(0)
            })
            .unwrap()
        };
        let review_count = || {
            db.query_row(
                "SELECT COUNT(*) FROM agent_project_reviews WHERE user_id = 'owner' AND room_id = 'room'",
                [],
                |row| row.get::<_, i64>(0),
            )
            .unwrap()
        };
        assert_eq!(call(&goal("private"))["ok"], false);
        let started = call(&goal("room"));
        assert_eq!(started["ok"], true, "{started}");
        let revision = started["data"]["room"]["goal"]["revision"]
            .as_u64()
            .unwrap();
        let previous = read_room();
        assert_eq!(review_count(), 1);
        let milestone = |revision| {
            json!({"action":"milestone","roomId":"room","criterionIndex":0,"status":"blocked",
                   "revision":revision,"blockedReason":"Awaiting evidence"})
        };
        assert_eq!(call(&milestone(revision + 1))["ok"], false);
        assert_eq!(read_room(), previous);

        let complete = json!({"action":"complete","roomId":"room","evidence":["Reviewed"]});
        assert_eq!(call(&complete)["ok"], false);
        let verification = json!({
            "id":"verification","roomId":"room","kind":"verification","content":"Checked the result.",
            "sender":{"id":"reviewer","kind":"agent","name":"Reviewer"},
            "recipientIds":[],"depth":0,"createdAt":"now"
        });
        db.execute(
            "INSERT INTO team_room_messages (id, room_id, client_key, data)
             VALUES ('verification', 'room', 'verification', ?1)",
            [verification.to_string()],
        )
        .unwrap();
        db.execute_batch(
            "CREATE TRIGGER retain_team_goal AFTER UPDATE OF data ON team_rooms
             WHEN NEW.id = 'room' AND (
                json_extract(NEW.data, '$.goal.status') = 'completed' OR
                json_extract(NEW.data, '$.goal.milestones[0].status') = 'blocked'
             )
             BEGIN UPDATE team_rooms SET data=OLD.data WHERE id=NEW.id; END;",
        )
        .unwrap();
        for input in [milestone(revision), complete.clone()] {
            let failed = call(&input);
            assert_eq!(
                failed,
                json!({"ok":false,"message":"Could not save team goal."})
            );
            assert_eq!(read_room(), previous);
            assert_eq!(review_count(), 1);
        }
        db.execute_batch("DROP TRIGGER retain_team_goal").unwrap();

        let blocked = call(&milestone(revision));
        assert_eq!(blocked["ok"], true, "{blocked}");
        assert_eq!(
            blocked["data"]["room"]["goal"]["milestones"][0]["status"],
            "blocked"
        );
        // A blocker still has an owner. Here the owner and coordinator are
        // the same person, so the transition must produce just one review.
        assert_eq!(review_count(), 1);
        assert!(
            db.prepare(
                "SELECT 1 FROM agent_project_reviews WHERE user_id='owner'
            AND agent_id='worker' AND room_id='room' AND goal_revision=?1 AND reason='milestone'"
            )
            .unwrap()
            .exists([i64::try_from(revision).unwrap()])
            .unwrap()
        );
        let completed = call(&complete);
        assert_eq!(completed["ok"], true, "{completed}");
        assert_eq!(review_count(), 0);
        let persisted = serde_json::from_str::<Value>(&read_room()).unwrap();
        assert_eq!(persisted["goal"]["status"], "completed");
        assert_eq!(
            persisted["goal"]["milestones"][0]["evidence"],
            json!(["Reviewed"])
        );
    }

    #[test]
    fn failed_fan_out_rolls_back_the_binding_message_and_thread() {
        let (db, ctx) = fixture();
        db.execute_batch("CREATE TRIGGER reject_delivery BEFORE INSERT ON team_room_deliveries BEGIN SELECT RAISE(ABORT,'test'); END").unwrap();
        assert_eq!(
            execute(&db, &send(), &ctx, Scope::default()).unwrap()["ok"],
            false
        );
        for table in [
            "team_room_messages",
            "team_room_deliveries",
            "agent_threads",
        ] {
            assert_eq!(
                db.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r
                    .get::<_, i64>(0))
                    .unwrap(),
                0
            );
        }
        assert!(
            with_service(&db, |s| s.get("owner", "room"))
                .unwrap()
                .unwrap()
                .project_path
                .is_none()
        );
    }

    #[test]
    fn forged_team_metadata_and_another_project_cannot_delegate() {
        let (db, ctx) = fixture();
        db.execute_batch("UPDATE team_rooms SET data=json_set(data,'$.projectPath','/elsewhere') WHERE id='room'").unwrap();
        assert_eq!(
            execute(&db, &send(), &ctx, Scope::default()).unwrap()["ok"],
            false
        );
        db.execute_batch(r#"UPDATE sessions SET metadata='{"teamWork":{"roomId":"room","agentId":"worker","deliveryId":"forged","messageId":"fake"}}'"#).unwrap();
        let result = execute(
            &db,
            &json!({"action":"get","roomId":"room"}),
            &ctx,
            Scope::default(),
        )
        .unwrap();
        assert_eq!(result["ok"], false);
        assert_eq!(
            db.query_row("SELECT count(*) FROM agent_threads", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            0
        );
    }

    #[test]
    fn assigned_checkout_can_send_an_executable_question() {
        let (db, session, _) =
            crate::services::persona_self_check::provider_check_at(true, "/repo-check");
        assert_eq!(
            board_agent(&db, "u", &session).unwrap().as_deref(),
            Some("a")
        );
        assert!(board_agent(&db, "other", &session).unwrap().is_none());
        let (_, mut ctx) = fixture();
        ctx.user_id = "u".into();
        ctx.session_id = session;
        ctx.runtime_mode = RuntimeMode::FullAccess;
        ctx.project_root = "/repo-check".into();
        let input = json!({"action":"send","roomId":"room","recipientIds":["lead"],"kind":"question","content":"Please verify the updated candidate."});
        let out = execute(&db, &input, &ctx, Scope::default()).unwrap();
        assert_eq!(out["ok"], true, "{out}");
        assert_eq!(
            db.query_row(
                "SELECT count(*) FROM team_room_deliveries WHERE agent_id='lead'",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
            1
        );
    }

    #[test]
    fn handoff_scope_rejects_self_assignment_and_cross_project_handoffs() {
        let recipients = vec!["worker".to_owned()];
        assert!(
            validate_handoff_scope(
                Some("/repo"),
                "agent",
                "worker",
                &recipients,
                None,
                true,
                Some("/repo"),
                false,
            )
            .unwrap_err()
            .contains("cannot assign a new work thread to yourself")
        );
        assert!(
            validate_handoff_scope(
                Some("/repo"),
                "agent",
                "worker",
                &recipients,
                None,
                false,
                Some("/elsewhere"),
                false,
            )
            .is_ok()
        );
        assert!(
            validate_handoff_scope(
                Some("/repo"),
                "agent",
                "other",
                &recipients,
                None,
                true,
                Some("/elsewhere"),
                false,
            )
            .unwrap_err()
            .contains("scoped to the source project")
        );
        assert!(
            validate_handoff_scope(
                Some("/repo"),
                "agent",
                "other",
                &recipients,
                None,
                true,
                Some("/elsewhere"),
                true,
            )
            .is_ok()
        );
        assert!(
            validate_handoff_scope(
                Some("/repo"),
                "agent",
                "other",
                &recipients,
                Some("thread"),
                true,
                Some("/elsewhere"),
                false,
            )
            .unwrap_err()
            .contains("scoped to the source project")
        );
    }

    #[test]
    fn handoff_scope_normalizes_project_paths_like_typescript() {
        let normalize = normalize_project_path_for_scope;
        assert_eq!(normalize("/repo/./sub/../"), "/repo");
        assert_eq!(normalize("/repo"), normalize("/repo/"));
        assert_eq!(normalize("C:\\Repo\\Sub\\.."), "c:\\repo");
        assert_eq!(normalize("C:/Repo/"), normalize("c:\\repo\\"));
    }
}
