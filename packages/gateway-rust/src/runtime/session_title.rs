//! Generate a title on a fresh, supervised provider session. The HTTP
//! completion fallback keeps its own credentials and receives no chat history.
use super::{
    chat_acp::{AcpModel, AcpProjectSources, Authority},
    chat_turn::TurnProvider,
};
use crate::{
    execution::process_runner::ProcessCancellation,
    providers::registry::{ProviderRegistry, supervised_launch},
    routes::{auth::AuthState, sessions::TitleRequest},
    security::consent_manager::ConsentManager,
    services::{
        projects::ProjectService,
        sessions::SessionService,
        thread_title::{THREAD_TITLE_PROMPT, TITLE_TURN_TIMEOUT, normalize_generated_thread_title},
        users::UserService,
    },
};
use serde_json::json;
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};

#[derive(Clone)]
pub(super) struct SessionTitles {
    pub auth: AuthState,
    pub root: PathBuf,
    pub consent: ConsentManager,
    pub hub: Arc<Mutex<Option<Arc<crate::ws::WsHub>>>>,
    pub directory: Arc<dyn crate::routes::providers::ProviderDirectory>,
}

#[derive(Clone, PartialEq, Eq)]
struct Routing {
    project: Option<String>,
    path: Option<String>,
    cwd: PathBuf,
}

impl SessionTitles {
    async fn routing(
        &self,
        owner: &str,
        id: &str,
        provider: &str,
        execution_node: Option<&str>,
    ) -> Option<Routing> {
        let execution_node = execution_node.map(str::to_owned);
        let remote = execution_node.is_some();
        let (owner, id, root) = (owner.to_owned(), id.to_owned(), self.root.clone());
        let tool = format!("acp.{provider}");
        self.auth
            .with_database(move |db| {
                let Some(session) = SessionService::new(db).get(&id, Some(&owner))?.filter(|s| {
                    s.user_id.as_deref() == Some(&owner) && s.status.as_deref() == Some("active")
                }) else {
                    return Ok(None);
                };
                if crate::routes::sessions::user_named(&session)
                    || (!remote && !session.allows_local_execution(db, &owner)?)
                {
                    return Ok(None);
                }
                let users = UserService::new(db);
                if users.find_by_id(&owner)?.is_none()
                    || crate::tools::tool_names::is_tool_disabled(
                        &tool,
                        &users
                            .get_settings(&owner)?
                            .disabled_tools
                            .into_iter()
                            .collect(),
                    )
                {
                    return Ok(None);
                }
                // A standalone session cannot use a request-supplied path to
                // choose the launch directory. Only an owned project can do so.
                let cwd = if let Some(project) = &session.project_id {
                    let Some(row) =
                        ProjectService::new(db)
                            .get(project, Some(&owner))?
                            .filter(|p| {
                                p.user_id.as_deref() == Some(&owner)
                                    && p.status.as_deref() == Some("active")
                                    && (!remote
                                        || p.node_id.as_deref() == execution_node.as_deref())
                            })
                    else {
                        return Ok(None);
                    };
                    let Some(path) = row
                        .root_path
                        .as_deref()
                        .map(str::trim)
                        .filter(|p| !p.is_empty())
                    else {
                        return Ok(None);
                    };
                    PathBuf::from(path)
                } else if let Some(node) = execution_node.as_deref() {
                    if session.execution_node_id().as_deref() != Some(node) {
                        return Ok(None);
                    }
                    PathBuf::from(".")
                } else {
                    root
                };
                if !remote && !cwd.is_absolute() {
                    return Ok(None);
                }
                Ok(Some(Routing {
                    project: session.project_id,
                    path: session.project_path,
                    cwd,
                }))
            })
            .await
            .ok()
            .flatten()
    }

    pub(super) async fn selected(
        &self,
        registry: &ProviderRegistry,
        request: &TitleRequest,
        provider: &str,
    ) -> Option<String> {
        let deadline = tokio::time::Instant::now() + TITLE_TURN_TIMEOUT;
        let owner = &request.owner;
        let adapter = registry.get_for_user(provider, owner)?;
        let remote_node = adapter
            .execution_node_id()
            .filter(|node| !node.trim().is_empty() && *node != "gateway")
            .map(str::to_owned);
        let route = self
            .routing(owner, &request.session, provider, remote_node.as_deref())
            .await?;
        let project_sources = AcpProjectSources::for_owner(self.auth.worker(), owner);
        let local = if remote_node.is_none() {
            if adapter.acp_launch().is_some() {
                project_sources.check().await.ok()?;
            }
            tokio::time::timeout_at(deadline, adapter.check_availability())
                .await
                .ok()?
                .ok()?;
            supervised_launch(registry, owner, provider)
        } else {
            // Named paired accounts carry metadata on the gateway. The device
            // and account checks below determine whether they can run a title.
            None
        };
        let authority: Authority = {
            let titles = self.clone();
            let registry = registry.clone();
            let adapter = adapter.clone();
            let route = route.clone();
            let remote_node = remote_node.clone();
            let (owner, id) = (owner.clone(), request.session.clone());
            Arc::new(move || {
                let (titles, registry, adapter, route, remote_node, owner, id) = (
                    titles.clone(),
                    registry.clone(),
                    adapter.clone(),
                    route.clone(),
                    remote_node.clone(),
                    owner.clone(),
                    id.clone(),
                );
                Box::pin(async move {
                    titles
                        .routing(&owner, &id, adapter.id(), remote_node.as_deref())
                        .await
                        .as_ref()
                        == Some(&route)
                        && registry
                            .get_for_user(adapter.id(), &owner)
                            .is_some_and(|p| {
                                Arc::ptr_eq(&adapter, &p)
                                    && (remote_node.is_none() || p.info()["available"] != false)
                            })
                })
            })
        };
        let Some(source) = local else {
            let paired_hub = self.hub.lock().ok().and_then(|slot| slot.clone());
            if let Some(node) = remote_node.as_deref()
                && let Some(hub) = paired_hub.as_ref()
                && let Some(account) = self.directory.get_account(provider, owner).await
                && account.get("id").and_then(serde_json::Value::as_str) == Some(provider)
                && account.get("userId").and_then(serde_json::Value::as_str) == Some(owner)
                && account.get("nodeId").and_then(serde_json::Value::as_str) == Some(node)
                && let Some(provider_type) = crate::providers::paired_mcp::provider_type(provider)
                && account
                    .get("providerType")
                    .and_then(serde_json::Value::as_str)
                    == Some(provider_type)
                && hub.has_paired_provider(node, provider_type)
            {
                let transport = crate::providers::remote_cli::HubRemoteProviderTransport::new(
                    Arc::clone(hub),
                    self.directory.clone(),
                    owner.clone(),
                    node.to_owned(),
                    provider.to_owned(),
                    account,
                )
                .with_turn_authority(authority.clone());
                let remote = crate::providers::remote_cli::RemoteCliProvider::new(
                    Arc::new(transport),
                    node.to_owned(),
                    provider.to_owned(),
                    Some(provider_type.to_owned()),
                );
                let cwd = route.cwd.to_string_lossy().into_owned();
                let response = tokio::time::timeout_at(
                    deadline,
                    remote.title_turn(
                        &request.prompt,
                        &cwd,
                        request.model.clone().filter(|m| !m.is_empty()),
                    ),
                )
                .await
                .ok()?
                .ok()?;
                if !authority().await {
                    return None;
                }
                let title = normalize_generated_thread_title(&response, "");
                return (!title.0.is_empty()).then(|| String::from_utf16_lossy(&title.0));
            }
            if remote_node.is_some() {
                tokio::time::timeout_at(deadline, adapter.check_availability())
                    .await
                    .ok()?
                    .ok()?;
            }
            if !authority().await {
                return None;
            }
            let turn = adapter.title_turn(
                request.prompt.clone(),
                route.cwd.to_string_lossy().into_owned(),
                request.model.clone().filter(|m| !m.is_empty()),
            )?;
            let response = tokio::time::timeout_at(deadline, turn).await.ok()?.ok()?;
            if !authority().await {
                return None;
            }
            let title = normalize_generated_thread_title(&response, "");
            return (!title.0.is_empty()).then(|| String::from_utf16_lossy(&title.0));
        };
        if !Arc::ptr_eq(&adapter, &source.adapter) || !authority().await {
            return None;
        }
        let launch = source.launch;
        let agent = AcpModel {
            thread_execution: false,
            allow_session_approve_all: false,
            config: launch.config,
            env: launch.env,
            account: launch.account,
            pool: None,
            project_sources,
            cwd: route.cwd,
            consent: self.consent.clone(),
            session_id: crate::db::identifiers::uuidv7().to_string(),
            model: request.model.clone().filter(|m| !m.is_empty()),
            persona: None,
            instructions: None,
            reasoning_effort: None,
            response_style: None,
            runtime_mode: None,
            question_branch: false,
            steering: Mutex::new(None),
            mcp: None,
            workflow: None,
            text_only: Some(authority.clone()),
        };
        let cancel = ProcessCancellation::default();
        let body = json!({"messages":[{"role":"user","content":format!("{THREAD_TITLE_PROMPT}\n\n{}",request.prompt)}]});
        let run = agent.stream(body, &cancel, Arc::new(|_| Box::pin(async { Ok(()) })));
        tokio::pin!(run);
        let mut recheck = tokio::time::interval(Duration::from_millis(500));
        recheck.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        recheck.tick().await;
        let response = loop {
            tokio::select! {
                biased;
                _=tokio::time::sleep_until(deadline)=>(),
                result=&mut run=>break result.ok()?,
                _=recheck.tick()=>{if authority().await{continue;}}
            }
            cancel.cancel();
            let _ = run.await;
            return None;
        };
        if response.interrupted
            || response.finish_reason.as_deref() != Some("stop")
            || !authority().await
        {
            return None;
        }
        let title = normalize_generated_thread_title(&response.content_text, "");
        (!title.0.is_empty()).then(|| String::from_utf16_lossy(&title.0))
    }
}
