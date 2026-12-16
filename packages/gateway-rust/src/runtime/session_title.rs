//! Generate a title on a fresh, supervised provider session. The HTTP
//! completion fallback keeps its own credentials and receives no chat history.
use super::{
    chat_acp::{AcpModel, Authority},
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
}

#[derive(Clone, PartialEq, Eq)]
struct Routing {
    project: Option<String>,
    path: Option<String>,
    cwd: PathBuf,
}

impl SessionTitles {
    async fn routing(&self, owner: &str, id: &str, provider: &str) -> Option<Routing> {
        let (owner, id, root) = (owner.to_owned(), id.to_owned(), self.root.clone());
        let tool = format!("acp.{provider}");
        self.auth
            .with_database(move |db| {
                let Some(session) = SessionService::new(db).get(&id, Some(&owner))?.filter(|s| {
                    s.user_id.as_deref() == Some(&owner) && s.status.as_deref() == Some("active")
                }) else {
                    return Ok(None);
                };
                if !session.allows_local_execution(db, &owner)?
                    || crate::routes::sessions::user_named(&session)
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
                            })
                    else {
                        return Ok(None);
                    };
                    let Some(path) = row.root_path.as_deref().filter(|p| !p.trim().is_empty())
                    else {
                        return Ok(None);
                    };
                    PathBuf::from(path)
                } else {
                    root
                };
                if !cwd.is_absolute() {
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
        let route = self.routing(owner, &request.session, provider).await?;
        let source = supervised_launch(registry, owner, provider)?;
        tokio::time::timeout_at(deadline, source.adapter.check_availability())
            .await
            .ok()?
            .ok()?;
        let authority: Authority = {
            let titles = self.clone();
            let registry = registry.clone();
            let adapter = source.adapter.clone();
            let route = route.clone();
            let (owner, id) = (owner.clone(), request.session.clone());
            Arc::new(move || {
                let (titles, registry, adapter, route, owner, id) = (
                    titles.clone(),
                    registry.clone(),
                    adapter.clone(),
                    route.clone(),
                    owner.clone(),
                    id.clone(),
                );
                Box::pin(async move {
                    titles.routing(&owner, &id, adapter.id()).await.as_ref() == Some(&route)
                        && registry
                            .get_for_user(adapter.id(), &owner)
                            .is_some_and(|p| Arc::ptr_eq(&adapter, &p))
                })
            })
        };
        let launch = source.launch;
        let agent = AcpModel {
            config: launch.config,
            env: launch.env,
            account: launch.account,
            cwd: route.cwd,
            consent: self.consent.clone(),
            session_id: crate::db::identifiers::uuidv7().to_string(),
            model: request.model.clone().filter(|m| !m.is_empty()),
            persona: None,
            reasoning_effort: None,
            response_style: None,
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
