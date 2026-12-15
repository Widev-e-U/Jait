//! Owner-scoped plan run inspection shared by the API and tool registry.
use super::plan_integration::{IntegrationError, IntegrationView, PlanIntegration};
use crate::{
    db::worker::{DatabaseError, DatabaseWorker},
    security::{consent_manager::ConsentManager, control_access::owns_workflow_consent_session},
    services::{
        plan_runs::{AttemptHistory, IntegrationRepository, PlanRunStore},
        plan_templates::CATALOG_JSON,
    },
};
use serde_json::{Value, json};
use std::sync::LazyLock;

pub(crate) fn definitions() -> &'static [Value] {
    static DEFINITIONS: LazyLock<Vec<Value>> = LazyLock::new(|| {
        serde_json::from_str(include_str!("plan-inspection-tools.json"))
            .expect("embedded plan inspection tool definitions")
    });
    &DEFINITIONS
}

#[derive(Clone)]
pub(crate) struct PlanRunInspection {
    db: DatabaseWorker,
    consent: ConsentManager,
    integration: PlanIntegration,
}

impl PlanRunInspection {
    pub(crate) fn new(
        db: DatabaseWorker,
        consent: ConsentManager,
        integration: PlanIntegration,
    ) -> Self {
        Self {
            db,
            consent,
            integration,
        }
    }

    pub(crate) async fn list(&self, owner: String) -> Result<Vec<Value>, DatabaseError> {
        let consent = self.consent.clone();
        self.db
            .run(move |db| {
                let mut runs = PlanRunStore(db).list(&owner)?;
                for run in &mut runs {
                    attach_pending_approvals(db, &owner, &consent, run)?;
                }
                Ok(runs)
            })
            .await
    }

    pub(crate) async fn get(
        &self,
        owner: String,
        run: String,
    ) -> Result<Option<Value>, DatabaseError> {
        let consent = self.consent.clone();
        self.db
            .run(move |db| {
                let mut run = PlanRunStore(db).get(&owner, &run)?;
                if let Some(run) = &mut run {
                    attach_pending_approvals(db, &owner, &consent, run)?;
                }
                Ok(run)
            })
            .await
    }

    pub(crate) async fn attempts(
        &self,
        owner: String,
        run: String,
        task: String,
    ) -> Result<AttemptHistory, DatabaseError> {
        self.db
            .run(move |db| Ok(PlanRunStore(db).attempts(&owner, &run, &task)?))
            .await
    }

    pub(crate) async fn integration(
        &self,
        owner: String,
        run: String,
    ) -> Result<Option<IntegrationView>, IntegrationError> {
        let lookup = run.clone();
        let repository = self
            .db
            .run(move |db| Ok(PlanRunStore(db).integration_repository(&owner, &lookup)?))
            .await
            .map_err(|_| IntegrationError::Git)?;
        match repository {
            Some(IntegrationRepository::Local(path)) => {
                self.integration.status(&run, &path).await.map(Some)
            }
            Some(IntegrationRepository::Unavailable) => Err(IntegrationError::Unavailable),
            None => Ok(None),
        }
    }

    pub(crate) async fn execute(&self, name: &str, input: Value, owner: String) -> Value {
        const INTERNAL_ERROR: &str = "Internal Server Error";
        let in_result =
            |message, data: Value| json!({"ok": true, "message": message, "data": data});
        let failure = |message: &str| json!({"ok": false, "message": message});
        match name {
            "plan.template.list" => {
                static CATALOG: LazyLock<Value> = LazyLock::new(|| {
                    serde_json::from_str(CATALOG_JSON).expect("embedded plan templates")
                });
                return in_result("Plan templates", CATALOG["templates"].clone());
            }
            "plan.run.list" => {
                return match self.list(owner).await {
                    Ok(runs) => in_result("Plan runs", json!(runs)),
                    Err(_) => failure(INTERNAL_ERROR),
                };
            }
            _ => {}
        }
        let Some(args) = input.as_object() else {
            return failure("Invalid plan run arguments");
        };
        let read_id = |key| {
            args.get(key)
                .and_then(Value::as_str)
                .filter(|id| !id.is_empty() && id.encode_utf16().take(201).count() <= 200)
                .map(str::to_owned)
        };
        let Some(run) = read_id("runId") else {
            return failure("A valid runId is required");
        };
        let expected = if name == "plan.run.attempts" { 2 } else { 1 };
        if args.len() != expected {
            return failure("Invalid plan run arguments");
        }
        match name {
            "plan.run.status" => match self.get(owner, run).await {
                Ok(Some(run)) => in_result("Plan run", run),
                Ok(None) => failure("run not found"),
                Err(_) => failure(INTERNAL_ERROR),
            },
            "plan.run.attempts" => {
                let Some(task) = read_id("taskId") else {
                    return failure("A valid taskId is required");
                };
                match self.attempts(owner, run, task).await {
                    Ok(AttemptHistory::Found(attempts)) => {
                        in_result("Task attempts", json!(attempts))
                    }
                    Ok(AttemptHistory::RunMissing) => failure("run not found"),
                    Ok(AttemptHistory::TaskMissing) => failure("task not found"),
                    Err(_) => failure(INTERNAL_ERROR),
                }
            }
            "plan.run.integration" => match self.integration(owner, run).await {
                Ok(Some(view)) => in_result("Review branch", json!(view)),
                Ok(None) => failure("run not found"),
                Err(IntegrationError::Unavailable) => failure(
                    "Workflow integration requires an owned gateway-local Git checkout inside the project",
                ),
                Err(IntegrationError::Busy) => failure("Workflow integration inspection is busy"),
                Err(IntegrationError::Conflict(message)) => failure(&message),
                Err(IntegrationError::Git) => failure(INTERNAL_ERROR),
            },
            _ => failure("Unknown plan inspection tool"),
        }
    }
}

fn attach_pending_approvals(
    db: &rusqlite::Connection,
    owner: &str,
    consent: &ConsentManager,
    run: &mut Value,
) -> rusqlite::Result<()> {
    let Some(worker_session) = run["workerSessionId"].as_str() else {
        return Ok(());
    };
    if !owns_workflow_consent_session(db, worker_session, owner)? {
        return Ok(());
    }
    let approvals = consent.list_pending(Some(worker_session)).into_iter().map(|request| {
        let request = request.snapshot();
        json!({"id": request.id, "toolName": request.tool_name, "summary": request.summary, "createdAt": request.created_at})
    }).collect();
    run["pendingApprovals"] = Value::Array(approvals);
    Ok(())
}
