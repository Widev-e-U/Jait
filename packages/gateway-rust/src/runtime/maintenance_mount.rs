//! Production maintenance backend. Reads are served from `scheduled_job_runs`,
//! and authenticated manual runs execute bounded repository checks through
//! `MaintenanceService` in an isolated environment and persist proposed fix plans.
use crate::{
    db::worker::DatabaseWorker,
    execution::process_runner::{ProcessCancellation, ProcessPool, ProcessRequest},
    routes::maintenance::MaintenanceBackend,
    runtime::blocking::BlockingLane,
    services::{
        maintenance::{
            MaintenanceAuthority, MaintenanceCheck, MaintenanceConfig, MaintenanceRunRecord,
            MaintenanceService,
        },
        repositories::{RepositoryRecord, RepositoryService},
    },
    tools::maintenance::MaintenanceError,
};
use futures_util::future::BoxFuture;
use serde_json::Value;
use std::{collections::HashMap, num::NonZeroU16, path::Path, sync::Arc};

fn shell_prefix() -> Vec<String> {
    #[cfg(windows)]
    {
        vec!["cmd.exe".into(), "/C".into()]
    }
    #[cfg(not(windows))]
    {
        vec!["/bin/sh".into(), "-c".into()]
    }
}

fn isolated_maintenance_env() -> HashMap<String, String> {
    [
        "PATH",
        "HOME",
        "USER",
        "LOGNAME",
        "LANG",
        "LC_ALL",
        "TMPDIR",
        "TERM",
        "BUN_INSTALL",
        "NVM_DIR",
        "NODE_PATH",
    ]
    .into_iter()
    .filter_map(|name| std::env::var(name).ok().map(|value| (name.into(), value)))
    .collect()
}

struct LocalMaintenanceAuthority {
    shell: Vec<String>,
}

impl MaintenanceAuthority for LocalMaintenanceAuthority {
    fn repository(&self, repo: &RepositoryRecord) -> Result<Arc<dyn Send + Sync>, String> {
        if repo
            .device_id
            .as_deref()
            .is_some_and(|device| !device.is_empty() && device != "gateway")
        {
            return Err(
                "Remote repository maintenance is not supported on the gateway host".into(),
            );
        }
        if repo.local_path.is_empty() {
            return Err("Repository local path is empty".into());
        }
        Ok(Arc::new(()))
    }

    fn check(
        &self,
        repo: &RepositoryRecord,
        check: &MaintenanceCheck,
        request: &ProcessRequest,
    ) -> Result<Arc<dyn Send + Sync>, String> {
        if request.cwd.as_path() != Path::new(&repo.local_path) {
            return Err("Maintenance check working directory mismatch".into());
        }
        if request.argv.len() != self.shell.len() + 1
            || request.argv[..self.shell.len()] != self.shell[..]
            || request.argv.last().map(String::as_str) != Some(check.command.as_str())
        {
            return Err("Maintenance check command mismatch".into());
        }
        Ok(Arc::new(()))
    }

    fn propose_plan(
        &self,
        _repo: &RepositoryRecord,
        _tasks: &[Value],
    ) -> Result<Arc<dyn Send + Sync>, String> {
        // Fix plans always keep tasks in "proposed" status until explicitly approved.
        Ok(Arc::new(()))
    }

    // Callers are authenticated by the route before any read reaches the service.
    fn read_run(&self, _: &MaintenanceRunRecord) -> Result<(), String> {
        Ok(())
    }
}

pub struct ServiceBackend {
    db: DatabaseWorker,
    service: MaintenanceService,
}
impl ServiceBackend {
    pub fn new(db: DatabaseWorker) -> Result<Self, String> {
        let shell = shell_prefix();
        let service = MaintenanceService::new(
            db.clone(),
            BlockingLane::new(NonZeroU16::new(2).unwrap()),
            ProcessPool::new(NonZeroU16::new(2).unwrap()),
            isolated_maintenance_env(),
            shell.clone(),
            Arc::new(LocalMaintenanceAuthority { shell }),
        )?;
        Ok(Self { db, service })
    }
}
fn message(e: String) -> MaintenanceError {
    MaintenanceError::Message(e)
}
fn json<T: serde::Serialize>(value: &T) -> Result<Value, MaintenanceError> {
    serde_json::to_value(value).map_err(|e| message(e.to_string()))
}
impl MaintenanceBackend for ServiceBackend {
    fn list_runs(
        &self,
        job_id: Option<String>,
        limit: f64,
    ) -> BoxFuture<'_, Result<Vec<Value>, MaintenanceError>> {
        Box::pin(async move {
            let limit = if limit.is_finite() {
                limit.max(0.0) as usize
            } else {
                20
            };
            let runs = self
                .service
                .list_runs(job_id, limit)
                .await
                .map_err(message)?;
            runs.iter().map(json).collect()
        })
    }
    fn get_run(&self, id: String) -> BoxFuture<'_, Result<Option<Value>, MaintenanceError>> {
        Box::pin(async move {
            self.service
                .get_run(&id)
                .await
                .map_err(message)?
                .as_ref()
                .map(json)
                .transpose()
        })
    }
    fn run_for_repo(
        &self,
        repo_id: String,
        job_id: String,
    ) -> BoxFuture<'_, Result<Value, MaintenanceError>> {
        Box::pin(async move {
            let result = self
                .service
                .run_for_repo(
                    &repo_id,
                    &job_id,
                    MaintenanceConfig::default(),
                    ProcessCancellation::default(),
                )
                .await
                .map_err(message)?;
            json(&result)
        })
    }
    fn run_for_repo_as(
        &self,
        user_id: &str,
        repo_id: String,
        job_id: String,
    ) -> BoxFuture<'_, Result<Value, MaintenanceError>> {
        let user_id = user_id.to_owned();
        Box::pin(async move {
            let lookup_id = repo_id.clone();
            let repo = self
                .db
                .run(move |db| Ok(RepositoryService::new(db).get(&lookup_id)?))
                .await
                .map_err(|e| message(e.to_string()))?;
            if let Some(repo) = repo
                && repo
                    .user_id
                    .as_deref()
                    .is_some_and(|owner| !owner.is_empty() && owner != user_id)
            {
                return Err(message(format!("Repository not found: {repo_id}")));
            }
            let result = self
                .service
                .run_for_repo(
                    &repo_id,
                    &job_id,
                    MaintenanceConfig::default(),
                    ProcessCancellation::default(),
                )
                .await
                .map_err(message)?;
            json(&result)
        })
    }
}
