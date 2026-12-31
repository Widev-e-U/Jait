//! Run one supervised ACP turn using the same typed transport, callback
//! routing and child teardown as chat. A workflow never leases chat MCP tools.
use super::{
    Access, AttemptLease, PlanWorker, Role, TextAttempt, TurnProvider, WORKER_FAILED,
    WORKER_STOPPED, WORKER_TIMED_OUT, identity,
};
use crate::{
    execution::process_runner::ProcessCancellation,
    runtime::chat_acp::{AcpModel, AcpProjectSources, WorkflowApproval},
    services::{plan_runs::workers::launch, users::UserService},
};
use serde_json::json;
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

impl PlanWorker {
    pub(in crate::services::plan_worker) async fn acp_turn(
        &self,
        attempt: Arc<TextAttempt>,
        provider: &str,
        model: Option<String>,
        cancel: &ProcessCancellation,
    ) -> Result<(String, String), &'static str> {
        let workspace = attempt
            .workspace
            .as_ref()
            .filter(|w| w.writing)
            .ok_or(WORKER_FAILED)?;
        let provider = provider.to_owned();
        let launch = launch(&self.providers, &attempt.owner, &provider)
            .filter(|p| Some(p.stamp) == attempt.task.provider_stamp)
            .ok_or(WORKER_STOPPED)?;
        let owner = attempt.owner.clone();
        let settings = self
            .database
            .run(move |db| Ok(UserService::new(db).get_settings(&owner)?))
            .await
            .map_err(|_| WORKER_STOPPED)?;
        if crate::tools::tool_names::is_tool_disabled(
            &format!("acp.{provider}"),
            &settings.disabled_tools.iter().cloned().collect(),
        ) {
            return Err(WORKER_STOPPED);
        }
        let lease = AttemptLease {
            database: self.database.clone(),
            attempt: attempt.clone(),
            root: Some(workspace.path.clone()),
            account: identity(&settings),
            provider: super::AttemptProvider::Acp(provider.clone()),
            phase: "acp",
        };
        let registry = self.providers.clone();
        let adapter = launch.adapter.clone();
        let authority: crate::runtime::chat_acp::Authority = Arc::new(move || {
            let adapter = adapter.clone();
            let lease = lease.clone();
            let registry = registry.clone();
            Box::pin(async move {
                registry
                    .get_for_user(adapter.id(), &lease.attempt.owner)
                    .is_some_and(|p| Arc::ptr_eq(&adapter, &p))
                    && lease.verify(None).await.is_ok()
            })
        });
        if cancel.is_cancelled() || !authority().await {
            return Err(WORKER_STOPPED);
        }
        let project_sources = AcpProjectSources::for_owner(self.database.clone(), &attempt.owner);
        project_sources
            .check()
            .await
            .map_err(|_| "The ACP worker cannot verify account source restrictions.")?;
        let start = tokio::time::Instant::now();
        let deadline = start + Duration::from_secs(attempt.task.timeout_seconds.clamp(1, 3600));
        tokio::select! {
            biased;
            _=cancel.wait_cancelled()=>return Err(WORKER_STOPPED),
            _=tokio::time::sleep_until(deadline)=>return Err(WORKER_TIMED_OUT),
            result=launch.adapter.check_availability()=>result.map_err(|_|"The approved ACP worker is unavailable.")?,
        }
        if cancel.is_cancelled() || !authority().await {
            return Err(WORKER_STOPPED);
        }
        let access = Access::worker(&attempt.task);
        let role = Role::Worker {
            requested: model.as_deref(),
            backend: None,
        };
        let (system, prompt) = role.prompts(&attempt, &access, "");
        let body = json!({"messages":[{"role":"system","content":system},{"role":"user","content":prompt}]});
        let launch = launch.launch;
        let worker = AcpModel {
            thread_execution: false,
            allow_session_approve_all: false,
            text_only: None,
            config: launch.config,
            env: launch.env,
            account: launch.account,
            pool: None,
            project_sources,
            cwd: workspace.path.clone(),
            consent: self.consent.clone(),
            session_id: format!("workflow:{}", attempt.run),
            model,
            persona: None,
            instructions: None,
            reasoning_effort: None,
            response_style: None,
            runtime_mode: None,
            question_branch: false,
            steering: Mutex::new(None),
            mcp: None,
            workflow: Some(WorkflowApproval {
                workspace: workspace.clone(),
                attempt: attempt.id.clone(),
                task: attempt.task.id.clone(),
                authority: authority.clone(),
            }),
        };
        let stop = ProcessCancellation::default();
        let turn = worker.stream(body, &stop, Arc::new(|_| Box::pin(async { Ok(()) })));
        tokio::pin!(turn);
        let mut recheck = tokio::time::interval(Duration::from_millis(500));
        recheck.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let result = loop {
            let reason = tokio::select! {
                biased;
                _=cancel.wait_cancelled()=>WORKER_STOPPED,
                _=tokio::time::sleep_until(deadline)=>WORKER_TIMED_OUT,
                value=&mut turn=>break value.map_err(|_|WORKER_FAILED)?,
                admitted = async {
                    recheck.tick().await;
                    authority().await
                } => {
                    if admitted {
                        continue;
                    }
                    WORKER_STOPPED
                }
            };
            // Do not release the task worktree until the session owner has
            // drained pending callbacks and stopped the agent process.
            stop.cancel();
            let _ = turn.await;
            return Err(reason);
        };
        if result.interrupted || cancel.is_cancelled() || !authority().await {
            return Err(WORKER_STOPPED);
        }
        if result.finish_reason.as_deref() != Some("stop") {
            return Err(WORKER_FAILED);
        }
        Ok((result.content_text, String::new()))
    }
}
