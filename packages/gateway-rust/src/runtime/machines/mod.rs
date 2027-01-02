//! Shared execution service for Network and authenticated project tools.
mod doctor;
mod jobs;
#[cfg(unix)]
mod ssh;
#[cfg(all(test, unix))]
mod tests;
pub(crate) mod tools;
mod transport;

use crate::{
    execution::process_runner::ProcessCancellation,
    routes::auth::AuthState,
    security::{
        consent_executor::ToolExecutionContext,
        project_source_restrictions::ProjectSourceRestrictions,
    },
    services::{
        machines::{self, Machine, Target, store},
        sessions::SessionService,
        user_secrets::UserSecretService,
    },
    ws::{ProviderDispatchCheck, WsHub},
};
use serde_json::{Value, json};
#[cfg(unix)]
pub use ssh::askpass_entry;
use std::{
    collections::HashSet,
    sync::{Arc, Mutex, Weak},
    time::Duration,
};
use tokio::sync::Semaphore;
use transport::{Operation, permit_spawn};

const UNAVAILABLE: &str = "Machine unavailable. Check its connection and terminal permission.";
const BLOCKED: &str = "Machine access changed or the project no longer permits this action.";
const FAILED: &str = "Could not read the machine configuration.";
const CAPACITY: &str = "Machine management is busy. Try again shortly.";
const PROBE_SECONDS: u64 = 18;
fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

#[derive(Clone)]
pub(crate) struct Machines {
    pub(crate) auth: AuthState,
    pub(crate) vault: UserSecretService,
    hub: Weak<Mutex<Option<Arc<WsHub>>>>,
    jobs: Arc<Semaphore>,
    monitor: crate::services::background_command_monitor::BackgroundCommandMonitor,
    runtime: tokio::runtime::Handle,
    probes: Arc<Semaphore>,
    checking: Arc<Mutex<HashSet<String>>>,
    active: jobs::ActiveJobs,
}

#[derive(Clone)]
struct Dispatch {
    owner: String,
    session: String,
    machine: Machine,
    windows: bool,
    private_admin: bool,
    renew: bool,
    timeout: Duration,
    check: ProviderDispatchCheck,
}

impl Machines {
    pub(crate) fn new(
        auth: AuthState,
        vault: UserSecretService,
        hub: Weak<Mutex<Option<Arc<WsHub>>>>,
        monitor: crate::services::background_command_monitor::BackgroundCommandMonitor,
    ) -> Self {
        Self {
            auth,
            vault,
            hub,
            monitor,
            runtime: tokio::runtime::Handle::current(),
            jobs: Arc::new(Semaphore::new(32)),
            probes: Arc::new(Semaphore::new(6)),
            checking: Default::default(),
            active: Default::default(),
        }
    }

    fn hub(&self) -> Option<Arc<WsHub>> {
        self.hub.upgrade()?.lock().ok()?.clone()
    }

    pub(crate) fn pairing(&self, owner: &str, node: &str) -> Option<store::Pairing> {
        self.hub()?.machine_pairing(owner, node)
    }

    pub(crate) fn selected_pairing(
        &self,
        owner: &str,
        node: &str,
        selection: Option<&str>,
    ) -> Option<store::Pairing> {
        self.pairing(owner, node)
            .filter(|p| Some(p.connection_id.as_str()) == selection)
    }

    pub(crate) async fn overview(
        &self,
        owner: String,
        project: Option<String>,
    ) -> Result<Value, &'static str> {
        let user = owner.clone();
        let store::Snapshot {
            mut data,
            connections,
        } = self
            .auth
            .with_database(move |db| store::snapshot(db, &user, project.as_deref(), now()))
            .await
            .map_err(|_| FAILED)?;
        for (index, node, hash) in connections {
            if self
                .pairing(&owner, &node)
                .is_none_or(|live| live.hash != hash)
            {
                let row = &mut data["machines"][index];
                row["reason"] = json!(UNAVAILABLE);
                if let Some(tasks) = row["tasks"].as_array() {
                    let issues: serde_json::Map<String, Value> = tasks
                        .iter()
                        .filter_map(|task| Some((task.as_str()?.to_owned(), json!(UNAVAILABLE))))
                        .collect();
                    row["taskIssues"] = Value::Object(issues);
                }
            }
        }
        if let Some(jobs) = data["jobs"].as_array_mut()
            && let Ok(active) = self.active.lock()
        {
            for job in jobs {
                if let Some(id) = job["id"].as_str()
                    && let Some((user, stop)) = active.get(id)
                    && *user == owner
                    && stop.is_cancelled()
                {
                    job["cancelRequested"] = json!(true);
                }
            }
        }
        if let Some(nodes) = data["nodes"].as_array_mut() {
            for row in nodes {
                let link = row["nodeId"]
                    .as_str()
                    .and_then(|id| self.pairing(&owner, id));
                row["online"] = json!(link.is_some());
                row["connectionId"] = json!(link.as_ref().map(|p| &p.connection_id));
                row["privateAdmin"] = json!(link.is_some_and(|p| p.private_admin));
            }
        }
        Ok(data)
    }

    pub(crate) async fn get(&self, owner: &str, id: &str) -> Result<Machine, &'static str> {
        let (owner, id) = (owner.to_owned(), id.to_owned());
        self.auth
            .with_database(move |db| store::get(db, &owner, &id))
            .await
            .map_err(|_| FAILED)?
            .ok_or(UNAVAILABLE)
    }

    async fn dispatch(
        &self,
        owner: &str,
        m: &Machine,
        tool: &'static str,
        session: Option<&str>,
        job: Option<&str>,
    ) -> Result<Dispatch, &'static str> {
        let db = self.auth.worker();
        let (user, machine, sid, job) = (
            owner.to_owned(),
            m.clone(),
            session.map(str::to_owned),
            job.map(str::to_owned),
        );
        let check: ProviderDispatchCheck = Arc::new(move || {
            let (db, user, m, sid, job) = (
                db.clone(),
                user.clone(),
                machine.clone(),
                sid.clone(),
                job.clone(),
            );
            Box::pin(async move {
                db.run(move |conn| {
                    if !store::current(conn, &user, &m, tool)?
                        || !ProjectSourceRestrictions::load(conn, &user)?.is_empty()
                    {
                        return Ok(false);
                    }
                    if m.config.target.login_key().is_some()
                        && !store::has_secret(conn, &user, &m.id, machines::LOGIN)?
                    {
                        return Ok(false);
                    }
                    if let Some(id) = job
                        && !store::job_live(conn, &user, &m.id, &id, now())?
                    {
                        return Ok(false);
                    }
                    if let Some(sid) = sid {
                        let Some(s) = SessionService::new(conn).get(&sid, Some(&user))? else {
                            return Ok(false);
                        };
                        if s.status.as_deref() != Some("active")
                            || s.user_id.as_ref() != Some(&user)
                            || s.project_id.as_ref() != Some(&m.config.project_id)
                            || s.project_path.as_ref() != Some(&m.project_root)
                            || !s.allows_local_execution(conn, &user)?
                        {
                            return Ok(false);
                        }
                    }
                    Ok(true)
                })
                .await
                .unwrap_or(false)
            })
        });
        let (windows, private_admin, renew, check) = match &m.config.target {
            Target::Gateway => (cfg!(windows), cfg!(target_os = "linux"), false, check),
            Target::Ssh { windows, .. } => (
                *windows,
                !windows
                    && m.doctor
                        .health
                        .as_ref()
                        .is_none_or(|h| h.platform == "linux"),
                false,
                check,
            ),
            Target::Node { node_id } => {
                let hub = self.hub().ok_or(UNAVAILABLE)?;
                let link = hub
                    .machine_pairing(owner, node_id)
                    .filter(|p| Some(&p.hash) == m.pairing.as_ref())
                    .ok_or(UNAVAILABLE)?;
                let (node, pinned, user) = (node_id.clone(), link.hash, owner.to_owned());
                let (windows, admin, renew) = (link.windows, link.private_admin, link.renew);
                let weak = Arc::downgrade(&hub);
                let live: ProviderDispatchCheck = Arc::new(move || {
                    let ok = weak
                        .upgrade()
                        .and_then(|h| h.machine_pairing(&user, &node))
                        .is_some_and(|p| {
                            p.hash == pinned
                                && p.windows == windows
                                && p.private_admin == admin
                                && p.renew == renew
                        });
                    Box::pin(async move { ok })
                });
                let check = hub
                    .review_device(
                        owner,
                        node_id,
                        "execute",
                        WsHub::check_provider_socket(check, live),
                    )
                    .await
                    .ok_or(UNAVAILABLE)?;
                (link.windows, link.private_admin, link.renew, check)
            }
        };
        if !check().await {
            return Err(BLOCKED);
        }
        Ok(Dispatch {
            owner: owner.to_owned(),
            machine: m.clone(),
            windows,
            private_admin,
            renew,
            check,
            session: session.unwrap_or("machine-maintenance").to_owned(),
            timeout: Duration::from_secs(PROBE_SECONDS),
        })
    }

    pub(crate) async fn frame(
        &self,
        owner: &str,
        id: &str,
        job: &str,
    ) -> Result<String, &'static str> {
        use base64::{Engine, engine::general_purpose::STANDARD};
        let _slot = self
            .probes
            .clone()
            .try_acquire_owned()
            .map_err(|_| CAPACITY)?;
        let m = self.get(owner, id).await?;
        let (a, b, c) = (owner.to_owned(), id.to_owned(), job.to_owned());
        if !self
            .auth
            .with_database(move |db| Ok(store::watchable(db, &a, &b, &c, now())?))
            .await
            .unwrap_or(false)
        {
            return Err(UNAVAILABLE);
        }
        let mut d = self
            .dispatch(owner, &m, "machine.run", None, Some(job))
            .await?;
        d.timeout = Duration::from_secs(8);
        let frame = tokio::time::timeout(
            d.timeout,
            self.worker(
                &d,
                Operation::Frame,
                json!({"job":job}),
                ProcessCancellation::default(),
            ),
        )
        .await
        .map_err(|_| UNAVAILABLE)??;
        let png = frame["png"]
            .as_str()
            .filter(|s| s.len() <= 256 * 1024)
            .ok_or(UNAVAILABLE)?;
        let bytes = STANDARD.decode(png).map_err(|_| UNAVAILABLE)?;
        if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") || !(d.check)().await {
            return Err(UNAVAILABLE);
        }
        Ok(png.to_owned())
    }
}
