//! Runtime-private tables. Health checks and network I/O never hold a
//! database transaction. A reservation and all competing capacity checks do.
use super::*;
use crate::{
    db::identifiers::uuidv7,
    services::{
        node_permissions::{NodeCapability, NodePermissionsService},
        user_secrets::{SaveSecretParams, UserSecretService},
        users::UserService,
    },
    tools::remote_executor,
};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde_json::{Value, json};

pub(crate) fn ensure_schema(db: &Connection) -> rusqlite::Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS rust_machines (
            id TEXT PRIMARY KEY, owner TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            resource TEXT NOT NULL, project TEXT NOT NULL, version TEXT NOT NULL,
            enabled INTEGER NOT NULL, next_check INTEGER NOT NULL DEFAULT 0, record TEXT NOT NULL,
            UNIQUE(owner, project, resource)
        );
        CREATE INDEX IF NOT EXISTS idx_machines_check ON rust_machines(enabled,next_check);
        CREATE TABLE IF NOT EXISTS rust_machine_maintenance (
            resource TEXT PRIMARY KEY, lease TEXT NOT NULL, machine TEXT NOT NULL,
            deadline INTEGER NOT NULL
        );
        CREATE TABLE IF NOT EXISTS rust_machine_jobs (
            id TEXT PRIMARY KEY, owner TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            machine TEXT NOT NULL, resource TEXT NOT NULL, project TEXT NOT NULL,
            session TEXT, task TEXT NOT NULL, state TEXT NOT NULL, started INTEGER NOT NULL,
            finished INTEGER, deadline INTEGER NOT NULL, cpu INTEGER NOT NULL, memory INTEGER NOT NULL,
            disk INTEGER NOT NULL, desktop INTEGER NOT NULL, exit_code INTEGER, revision TEXT,
            cancel_requested INTEGER NOT NULL DEFAULT 0, has_artifacts INTEGER NOT NULL DEFAULT 0
        );
        CREATE INDEX IF NOT EXISTS idx_machine_jobs ON rust_machine_jobs(resource,deadline);
        CREATE INDEX IF NOT EXISTS idx_machine_history ON rust_machine_jobs(owner,started DESC);
        CREATE TABLE IF NOT EXISTS rust_machine_cleanup (
            job TEXT PRIMARY KEY REFERENCES rust_machine_jobs(id) ON DELETE CASCADE,
            checked INTEGER NOT NULL DEFAULT 0
        );
        UPDATE rust_machine_jobs SET state='interrupted',finished=unixepoch()*1000
            WHERE state='running';"
    )
}

fn transaction(db: &Connection) -> rusqlite::Result<Transaction<'_>> {
    Transaction::new_unchecked(db, TransactionBehavior::Immediate)
}

pub(crate) fn project_root(
    db: &Connection,
    owner: &str,
    project: &str,
) -> rusqlite::Result<Option<String>> {
    if !crate::services::projects::local_execution_allowed(db, owner, Some(project))? {
        return Ok(None);
    }
    db.query_row(
        "SELECT root_path FROM projects WHERE id=?1 AND user_id=?2
        AND status='active' AND kind='workspace' AND COALESCE(node_id,'gateway') IN ('','gateway')
        AND length(root_path)>0",
        params![project, owner],
        |r| r.get(0),
    )
    .optional()
}

pub(crate) fn get(db: &Connection, owner: &str, id: &str) -> Result<Option<Machine>, Error> {
    let s = db
        .query_row(
            "SELECT record FROM rust_machines WHERE owner=? AND id=?",
            params![owner, id],
            |row| row.get::<_, String>(0),
        )
        .optional()?;
    Ok(s.map(|s| serde_json::from_str(&s)).transpose()?)
}

pub(crate) fn list(
    db: &Connection,
    owner: &str,
    project: Option<&str>,
) -> Result<Vec<Machine>, Error> {
    let mut statement=db.prepare("SELECT record FROM rust_machines WHERE owner=?1 AND (?2 IS NULL OR project=?2) ORDER BY id LIMIT ?3")?;
    let rows = statement.query_map(params![owner, project, MAX_MACHINES], |r| {
        r.get::<_, String>(0)
    })?;
    rows.map(|s| Ok(serde_json::from_str(&s?)?)).collect()
}

fn write(db: &Connection, owner: &str, m: &Machine, next: i64) -> Result<(), Error> {
    db.execute("INSERT INTO rust_machines (id,owner,resource,project,version,enabled,next_check,record)
        VALUES(?,?,?,?,?,?,?,?) ON CONFLICT(id) DO UPDATE SET
        version=excluded.version,enabled=excluded.enabled,next_check=excluded.next_check,record=excluded.record
        WHERE owner=excluded.owner AND project=excluded.project AND resource=excluded.resource",
        params![m.id,owner,m.config.target.resource(),m.config.project_id,m.version,
            m.config.policy.enabled,next,serde_json::to_string(m)?])?;
    Ok(())
}

pub(crate) fn current(
    db: &Connection,
    owner: &str,
    m: &Machine,
    tool: &str,
) -> Result<bool, Error> {
    if !m.config.policy.enabled
        || !db.query_row(
            "SELECT EXISTS(SELECT 1 FROM rust_machines WHERE
        id=? AND owner=? AND version=? AND enabled=1)",
            params![m.id, owner, m.version],
            |r| r.get::<_, bool>(0),
        )?
        || project_root(db, owner, &m.config.project_id)?.as_deref()
            != Some(m.project_root.as_str())
    {
        return Ok(false);
    }
    let users = UserService::new(db);
    let disabled = users.get_disabled_tools(owner)?.into_iter().collect();
    if remote_executor::disabled("terminal.run", &disabled)
        || remote_executor::disabled(tool, &disabled)
    {
        return Ok(false);
    }
    match &m.config.target {
        Target::Gateway | Target::Ssh{..} => Ok(users.is_owner(owner)?),
        Target::Node{node_id}=> Ok(NodePermissionsService::new(Some(db)).is_granted(node_id,NodeCapability::Terminal)
            && db.query_row("SELECT EXISTS(SELECT 1 FROM node_credentials c JOIN nodes n
                ON c.node_id=n.node_id AND c.user_id=n.user_id WHERE c.token_hash=? AND c.node_id=? AND c.user_id=?)",
                params![m.pairing,node_id,owner],|r|r.get::<_,bool>(0))?),
    }
}

pub(crate) fn has_secret(
    db: &Connection,
    owner: &str,
    id: &str,
    kind: &str,
) -> rusqlite::Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM user_secrets WHERE user_id=? AND type=? AND key=?)",
        params![owner, kind, id],
        |r| r.get(0),
    )
}

fn forget_secret(db: &Connection, owner: &str, id: &str, kind: &str) -> rusqlite::Result<()> {
    db.execute(
        "DELETE FROM user_secrets WHERE user_id=? AND type=? AND key=?",
        params![owner, kind, id],
    )?;
    Ok(())
}

// Automatic restarts are a property of the service on this worker. The
// enrollment owns the grant, credential and health sample. Only the two
// counters are shared. Do not copy a peer's permissions or task history.
fn read_recovery(tx: &Transaction<'_>, owner: &str, m: &mut Machine) -> rusqlite::Result<()> {
    let Some(unit) = &m.config.policy.service else {
        return Ok(());
    };
    let (attempts, last) = tx.query_row(
        "SELECT json_extract(record,'$.doctor.restartAttempts'), json_extract(record,'$.doctor.lastRestart')
         FROM rust_machines WHERE owner=? AND resource=? AND json_extract(record,'$.config.policy.service')=?
         ORDER BY 2 DESC, 1 DESC LIMIT 1",
        params![owner, m.config.target.resource(), unit],
        |r| Ok((r.get::<_, u8>(0)?, r.get::<_, i64>(1)?)),
    ).optional()?.unwrap_or_default();
    m.doctor.restart_attempts = attempts;
    m.doctor.last_restart = last;
    Ok(())
}

fn share_recovery(tx: &Transaction<'_>, owner: &str, m: &Machine) -> rusqlite::Result<()> {
    tx.execute(
        "UPDATE rust_machines SET record=json_set(record,
            '$.doctor.restartAttempts',?1,'$.doctor.lastRestart',?2,'$.doctor.recovery',NULL)
         WHERE owner=?3 AND resource=?4 AND json_extract(record,'$.config.policy.service')=?5",
        params![
            m.doctor.restart_attempts,
            m.doctor.last_restart,
            owner,
            m.config.target.resource(),
            m.config.policy.service
        ],
    )?;
    Ok(())
}

pub(crate) struct Pairing {
    pub hash: String,
    pub connection_id: String,
    pub windows: bool,
    pub private_admin: bool,
    pub renew: bool,
}

pub(crate) fn save(
    db: &Connection,
    vault: &UserSecretService,
    owner: &str,
    input: Enrollment,
    pairing: Option<Pairing>,
) -> Result<Machine, Error> {
    input.validate()?;
    let tx = transaction(db)?;
    let c = &input.config;
    let project_root = project_root(&tx, owner, &c.project_id)?.ok_or("Project unavailable")?;
    let prior = match &input.id {
        Some(id) => {
            let prior = get(&tx, owner, id)?
                .filter(|m| {
                    Some(&m.version) == input.version.as_ref()
                        && m.config.target == c.target
                        && m.config.project_id == c.project_id
                        && m.project_root == project_root
                        && m.config.directory == c.directory
                })
                .ok_or("Machine changed")?;
            Some(prior)
        }
        None => {
            let count: i64 = tx.query_row(
                "SELECT COUNT(*) FROM rust_machines WHERE owner=?",
                [owner],
                |r| r.get(0),
            )?;
            if count >= MAX_MACHINES {
                return Err("Machine limit reached".into());
            }
            None
        }
    };
    let id = prior
        .as_ref()
        .map(|m| m.id.clone())
        .unwrap_or_else(|| uuidv7().to_string());
    let windows = match &c.target {
        Target::Node { node_id } => {
            let paired = pairing.as_ref().ok_or("Connect the paired node first")?;
            if prior.as_ref().is_some_and(|m| m.pairing.as_ref()!=Some(&paired.hash))
                || !NodePermissionsService::new(Some(&tx)).is_granted(node_id,NodeCapability::Terminal)
                || !tx.query_row("SELECT EXISTS(SELECT 1 FROM node_credentials c JOIN nodes n
                    ON n.node_id=c.node_id AND n.user_id=c.user_id WHERE c.token_hash=? AND c.node_id=? AND c.user_id=?)",
                    params![paired.hash,node_id,owner],|r|r.get::<_,bool>(0))?
                || ((input.admin_password.is_some() || c.policy.auto_recover) && !paired.private_admin) {
                return Err("Missing node grant or secure admin capability".into());
            }
            paired.windows
        }
        Target::Gateway | Target::Ssh { .. } => {
            if !UserService::new(&tx).is_owner(owner)? {
                return Err("Only the gateway owner can enroll this target".into());
            }
            if matches!(c.target, Target::Gateway) && c.directory != project_root {
                return Err("Use the registered project folder".into());
            }
            match &c.target {
                Target::Ssh { windows, .. } => *windows,
                _ => cfg!(windows),
            }
        }
    };
    if !valid_directory(&c.directory, windows)
        || (windows
            && (input.admin_password.is_some()
                || c.policy.service.is_some()
                || c.policy.strict_limits
                || c.policy.tasks.iter().any(|t| t.desktop)))
    {
        return Err("Unsupported directory or platform".into());
    }
    let login = if input.use_saved_login {
        let key = c.target.login_key().ok_or("Invalid login method")?;
        Some(
            vault
                .get_value(&tx, Some(owner), "ssh-password", &key)?
                .filter(|s| valid_secret(s))
                .ok_or("Saved password unavailable")?,
        )
    } else {
        input.login_password
    };
    let admin = input.admin_password;
    let uses_admin_password = admin.is_some()
        || (!input.clear_admin && prior.as_ref().is_some_and(|m| m.uses_admin_password));
    if input.clear_admin {
        forget_secret(&tx, owner, &id, ADMIN)?;
    }
    if uses_admin_password && admin.is_none() && !has_secret(&tx, owner, &id, ADMIN)? {
        return Err("Administrator password missing. Replace it or clear the grant.".into());
    }
    for (kind, label, value) in [(LOGIN, "SSH login", login), (ADMIN, "Administrator", admin)] {
        if let Some(value) = value {
            vault.save_machine(
                &tx,
                SaveSecretParams {
                    user_id: Some(owner.to_owned()),
                    r#type: kind.into(),
                    key: id.clone(),
                    label: format!("{} · {label}", c.name),
                    value,
                },
            )?;
        }
    }
    if c.target.login_key().is_some() && !has_secret(&tx, owner, &id, LOGIN)? {
        return Err("SSH password required".into());
    }
    let mut machine = Machine {
        id,
        version: uuidv7().to_string(),
        project_root,
        config: input.config,
        pairing: pairing.map(|v| v.hash),
        uses_admin_password,
        doctor: Doctor::default(),
    };
    read_recovery(&tx, owner, &mut machine)?;
    write(&tx, owner, &machine, 0)?;
    tx.commit()?;
    Ok(machine)
}

pub(crate) fn revoke(
    db: &Connection,
    owner: &str,
    id: &str,
    version: &str,
    remove: bool,
) -> Result<bool, Error> {
    let tx = transaction(db)?;
    let Some(mut m) = get(&tx, owner, id)?.filter(|m| m.version == version) else {
        return Ok(false);
    };
    if remove {
        tx.execute(
            "DELETE FROM rust_machines WHERE id=? AND owner=?",
            params![id, owner],
        )?;
        forget_secret(&tx, owner, id, ADMIN)?;
        forget_secret(&tx, owner, id, LOGIN)?;
    } else {
        m.config.policy.enabled = false;
        m.version = uuidv7().to_string();
        m.doctor = Doctor::default();
        read_recovery(&tx, owner, &mut m)?;
        write(&tx, owner, &m, 0)?;
    }
    tx.execute("UPDATE rust_machine_jobs SET cancel_requested=1 WHERE owner=? AND machine=? AND state='running'",params![owner,id])?;
    tx.commit()?;
    Ok(true)
}

/// A scheduled sweep only sees enabled, due entries. Deferring the next
/// attempt before doing I/O prevents a failed host monopolizing the batch.
pub(crate) fn due(db: &Connection, now: i64) -> Result<Vec<(String, Machine)>, Error> {
    let tx = transaction(db)?;
    // Checks serialize on the physical worker. Claim one entry per worker so a
    // sibling project never loses its turn just because the first probe is busy.
    let mut statement = tx.prepare(
        "WITH due AS (
            SELECT id, next_check,
                   ROW_NUMBER() OVER (PARTITION BY resource ORDER BY next_check, id) AS position
            FROM rust_machines WHERE enabled=1 AND next_check<=?1
         )
         SELECT m.owner, m.record FROM due
         JOIN rust_machines m ON m.id=due.id
         WHERE due.position=1 ORDER BY due.next_check, due.id LIMIT 32",
    )?;
    let rows = statement.query_map([now], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
    })?;
    let mut batch = Vec::new();
    for row in rows {
        let (owner, s) = row?;
        let m: Machine = serde_json::from_str(&s)?;
        batch.push((owner, m));
    }
    drop(statement);
    for (_, m) in &batch {
        tx.execute(
            "UPDATE rust_machines SET next_check=? WHERE id=?",
            params![now + 60_000, m.id],
        )?;
    }
    tx.execute(
        "DELETE FROM rust_machine_maintenance WHERE deadline<=?",
        [now],
    )?;
    tx.execute("UPDATE rust_machine_jobs SET state='interrupted',finished=? WHERE state='running' AND deadline<=?",params![now,now])?;
    tx.execute(
        "DELETE FROM rust_machine_jobs WHERE deadline<?",
        [now - 30 * 86_400_000],
    )?;
    tx.commit()?;
    Ok(batch)
}

pub(crate) fn record_doctor(
    db: &Connection,
    owner: &str,
    m: &Machine,
    now: i64,
) -> Result<bool, Error> {
    let tx = transaction(db)?;
    if !current(&tx, owner, m, "machine.doctor")? {
        return Ok(false);
    }
    let mut sample = m.clone();
    // A check which started before another project claimed a restart must
    // neither undo its attempt nor reset the window using old health.
    read_recovery(&tx, owner, &mut sample)?;
    let doctor = &mut sample.doctor;
    if doctor.restart_attempts > 0
        && doctor.checked_at <= now
        && doctor.checked_at.saturating_sub(doctor.last_restart) > 3_600_000
        && doctor
            .health
            .as_ref()
            .and_then(|h| h.service_state.as_deref())
            == Some("active")
    {
        doctor.restart_attempts = 0;
        doctor.recovery = None;
        share_recovery(&tx, owner, &sample)?;
    }
    let delay = 60_000i64 * (1i64 << sample.doctor.failures.min(4));
    write(&tx, owner, &sample, now + delay)?;
    tx.commit()?;
    Ok(true)
}

/// Work and maintenance share the same admission lock. A lost maintenance
/// reply keeps the target unavailable through its bounded command deadline.
pub(crate) fn maintaining(db: &Connection, m: &Machine, now: i64) -> rusqlite::Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM rust_machine_maintenance WHERE resource=? AND deadline>?)",
        params![m.config.target.resource(), now],
        |r| r.get(0),
    )
}

pub(crate) fn begin_maintenance(
    db: &Connection,
    owner: &str,
    m: &Machine,
    now: i64,
    action: &Maintenance,
    automatic: bool,
) -> Result<Option<String>, Error> {
    let tx = transaction(db)?;
    if !current(&tx, owner, m, "machine.doctor")?
        || reserved(&tx, m, now)?.jobs != 0
        || maintaining(&tx, m, now)?
        || matches!(action, Maintenance::Restart{unit} if m.config.policy.service.as_ref()!=Some(unit))
        || (m.uses_admin_password && !has_secret(&tx, owner, &m.id, ADMIN)?)
    {
        return Ok(None);
    }
    if automatic {
        // Count the attempt in the lease transaction, before sending credentials
        // or a command. An uncertain reply or a restart cannot restore a retry.
        let mut sample = m.clone();
        read_recovery(&tx, owner, &mut sample)?;
        if !matches!(action, Maintenance::Restart { .. })
            || !(0..MAX_AGE_MS).contains(&now.saturating_sub(sample.doctor.checked_at))
            || !sample.auto_restart_due(now)
        {
            return Ok(None);
        }
        sample.doctor.last_restart = now;
        sample.doctor.restart_attempts += 1;
        share_recovery(&tx, owner, &sample)?;
    }
    let id = uuidv7().to_string();
    let deadline = now + (i64::try_from(action.seconds())? + 60) * 1000;
    tx.execute("INSERT INTO rust_machine_maintenance(resource,lease,machine,deadline) VALUES(?,?,?,?)
        ON CONFLICT(resource) DO UPDATE SET lease=excluded.lease,machine=excluded.machine,deadline=excluded.deadline",
        params![m.config.target.resource(),id,m.id,deadline])?;
    tx.commit()?;
    Ok(Some(id))
}

/// A maintenance operation may wait for a process slot or an SSH handshake.
/// Only the original, unexpired lease may receive its credential or dispatch.
pub(crate) fn maintenance_live(
    db: &Connection,
    owner: &str,
    machine: &Machine,
    lease: &str,
    now: i64,
) -> Result<bool, Error> {
    Ok(current(db, owner, machine, "machine.doctor")?
        && (!machine.uses_admin_password || has_secret(db, owner, &machine.id, ADMIN)?)
        && db.query_row(
            "SELECT EXISTS(SELECT 1 FROM rust_machine_maintenance
                WHERE resource=? AND machine=? AND lease=? AND deadline>?)",
            params![machine.config.target.resource(), machine.id, lease, now],
            |r| r.get::<_, bool>(0),
        )?)
}

pub(crate) fn end_maintenance(db: &Connection, lease: &str) -> rusqlite::Result<()> {
    db.execute(
        "DELETE FROM rust_machine_maintenance WHERE lease=?",
        [lease],
    )?;
    Ok(())
}

pub(crate) fn reserved(db: &Connection, m: &Machine, now: i64) -> rusqlite::Result<Reserved> {
    db.query_row("SELECT COUNT(*),COALESCE(SUM(cpu),0),COALESCE(SUM(memory),0),COALESCE(SUM(disk),0)
        FROM rust_machine_jobs WHERE resource=? AND deadline>? AND state IN ('running','interrupted','cancelling')",
        params![m.config.target.resource(),now],
        |r| Ok(Reserved{
            jobs:r.get(0)?,cpu:r.get(1)?,
            memory_mib:r.get::<_,i64>(2)?.try_into().unwrap_or(u64::MAX),
            disk_mib:r.get::<_,i64>(3)?.try_into().unwrap_or(u64::MAX),
        }))
}

#[derive(Clone)]
pub(crate) struct Request {
    pub owner: String,
    pub project: String,
    pub session: String,
    pub root: String,
    pub id: Option<String>,
    pub task: Option<String>,
    /// Only versions that were admitted before review may compete.
    pub versions: std::collections::HashSet<String>,
    pub revision: Option<String>,
    /// An exact one-off reviewed earlier. Never inferred from a free command.
    pub reviewed: Option<(String, String)>,
}

pub(crate) struct Reservation {
    pub id: String,
    pub machine: Machine,
    pub task: Task,
}

pub(crate) fn reserve(
    db: &Connection,
    req: &Request,
    now: i64,
) -> Result<Result<Reservation, &'static str>, Error> {
    let tx = transaction(db)?;
    let mut best = None;
    let mut high_score = 0;
    let mut reason =
        "No eligible machine for this task. Check machine health and project permissions.";
    for m in list(&tx, &req.owner, Some(&req.project))? {
        if req.id.as_ref().is_some_and(|id| id != &m.id)
            || m.project_root != req.root
            || !req.versions.contains(&m.version)
        {
            continue;
        }
        let (task, tool) = match (&req.task, &req.reviewed) {
            (Some(name), None) => {
                let Some(t) = m.task(name) else {
                    continue;
                };
                if !crate::security::consent_executor::machine_routine_allowed(&t.command) {
                    continue;
                }
                (t.clone(), "machine.run")
            }
            (None, Some((version, command)))
                if req.id.as_ref() == Some(&m.id)
                    && &m.version == version
                    && m.config.policy.allow_commands
                    && valid_command(command) =>
            {
                (
                    Task {
                        name: "One-off command".into(),
                        command: command.clone(),
                        requires: vec![],
                        desktop: false,
                    },
                    "machine.exec",
                )
            }
            _ => continue,
        };
        if !current(&tx, &req.owner, &m, tool)?
            || !crate::security::project_source_restrictions::ProjectSourceRestrictions::load(
                &tx, &req.owner,
            )?
            .is_empty()
            || (m.config.target.login_key().is_some()
                && !has_secret(&tx, &req.owner, &m.id, LOGIN)?)
        {
            continue;
        }
        if maintaining(&tx, &m, now)? {
            if req.id.is_some() {
                reason = "Maintenance in progress or awaiting confirmation";
            }
            continue;
        }
        match m.score(
            now,
            &reserved(&tx, &m, now)?,
            Some(&task),
            req.revision.as_deref(),
        ) {
            Ok(score) if score > high_score => {
                high_score = score;
                best = Some((m, task));
            }
            Err(error) if req.id.is_some() => reason = error,
            _ => {}
        }
    }
    let Some((machine, task)) = best else {
        return Ok(Err(reason));
    };
    let p = &machine.config.policy;
    let id = uuidv7().to_string();
    let deadline = now + i64::from(p.timeout_seconds) * 1000 + 60_000;
    tx.execute(
        "INSERT INTO rust_machine_jobs(id,owner,machine,resource,project,session,task,state,
        started,deadline,cpu,memory,disk,desktop,revision)
        VALUES(?,?,?,?,?,?,?,'running',?,?,?,?,?,?,?)",
        params![
            id,
            req.owner,
            machine.id,
            machine.config.target.resource(),
            req.project,
            req.session,
            task.name,
            now,
            deadline,
            p.cpu,
            i64::try_from(p.memory_mib)?,
            i64::try_from(p.disk_mib)?,
            task.desktop,
            req.revision
        ],
    )?;
    // Persist the cleanup obligation before dispatch. A gateway crash can
    // leave a job directory even when the outcome never reaches us.
    tx.execute("INSERT INTO rust_machine_cleanup(job) VALUES(?)", [&id])?;
    tx.execute("DELETE FROM rust_machine_jobs WHERE owner=? AND id IN (
        SELECT id FROM rust_machine_jobs WHERE owner=? AND deadline<? ORDER BY started DESC LIMIT -1 OFFSET 200)",
        params![req.owner,req.owner,now])?;
    tx.commit()?;
    Ok(Ok(Reservation { id, machine, task }))
}

pub(crate) fn job_live(
    db: &Connection,
    owner: &str,
    machine: &str,
    id: &str,
    now: i64,
) -> rusqlite::Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM rust_machine_jobs WHERE owner=? AND machine=? AND id=? AND state='running'
        AND cancel_requested=0 AND deadline>?)",
        params![owner, machine, id, now],
        |r| r.get(0),
    )
}

pub(crate) fn cancel(db: &Connection, owner: &str, id: &str) -> rusqlite::Result<bool> {
    Ok(db.execute("UPDATE rust_machine_jobs SET cancel_requested=1 WHERE owner=? AND id=? AND state='running'",
        params![owner,id])?==1)
}

pub(crate) struct FinishedJob<'a> {
    pub state: &'a str,
    pub exit: Option<i32>,
    pub revision: Option<&'a str>,
    pub cleaned: bool,
    pub has_artifacts: bool,
}

pub(crate) fn finish(
    db: &Connection,
    owner: &str,
    id: &str,
    now: i64,
    result: FinishedJob<'_>,
) -> rusqlite::Result<()> {
    let tx = transaction(db)?;
    let changed = tx.execute(
        "UPDATE rust_machine_jobs SET state=?,finished=?,exit_code=?,revision=coalesce(?,revision),has_artifacts=?
        WHERE id=? AND owner=? AND state='running'",
        params![result.state, now, result.exit, result.revision, result.has_artifacts, id, owner],
    )?;
    if changed == 1 && result.cleaned {
        tx.execute("DELETE FROM rust_machine_cleanup WHERE job=?", [id])?;
    }
    tx.commit()
}

/// Rotate through uncertain jobs, including those older than the first
/// batch. Failed probes and directories marked .keep must not starve others.
pub(crate) fn expired_workspaces(
    db: &Connection,
    owner: &str,
    machine: &str,
    now: i64,
) -> rusqlite::Result<Vec<String>> {
    let tx = transaction(db)?;
    let ids = {
        let mut query = tx.prepare(
            "SELECT j.id FROM rust_machine_jobs j JOIN rust_machine_cleanup c ON j.id=c.job
            WHERE j.owner=? AND j.machine=? AND j.deadline<=? AND j.state!='running'
            ORDER BY c.checked, j.deadline, j.id LIMIT 32",
        )?;
        query
            .query_map(params![owner, machine, now], |r| r.get(0))?
            .collect::<rusqlite::Result<Vec<String>>>()?
    };
    for id in &ids {
        tx.execute(
            "UPDATE rust_machine_cleanup SET checked=? WHERE job=?",
            params![now, id],
        )?;
    }
    tx.commit()?;
    Ok(ids)
}

pub(crate) fn history(
    db: &Connection,
    owner: &str,
    project: Option<&str>,
) -> rusqlite::Result<Vec<Value>> {
    let mut query=db.prepare("SELECT id,machine,task,state,started,finished,exit_code,desktop,revision,cancel_requested,deadline,has_artifacts
        FROM rust_machine_jobs WHERE owner=?1 AND (?2 IS NULL OR project=?2) ORDER BY (state='running') DESC, started DESC LIMIT 50")?;
    query.query_map(params![owner,project],|r|Ok(json!({
        "id":r.get::<_,String>(0)?,"machineId":r.get::<_,String>(1)?,"task":r.get::<_,String>(2)?,
        "state":r.get::<_,String>(3)?,"started":r.get::<_,i64>(4)?,"finished":r.get::<_,Option<i64>>(5)?,
        "exitCode":r.get::<_,Option<i32>>(6)?,"desktop":r.get::<_,bool>(7)?,
        "revision":r.get::<_,Option<String>>(8)?,"cancelRequested":r.get::<_,bool>(9)?,"deadline":r.get::<_,i64>(10)?, "hasArtifacts":r.get::<_,bool>(11)?
    })))?.collect()
}

pub(crate) fn watchable(
    db: &Connection,
    owner: &str,
    machine: &str,
    job: &str,
    now: i64,
) -> rusqlite::Result<bool> {
    db.query_row("SELECT EXISTS(SELECT 1 FROM rust_machine_jobs WHERE owner=? AND machine=? AND id=? AND state='running'
        AND cancel_requested=0 AND desktop=1 AND deadline>?)",params![owner,machine,job,now],|r|r.get(0))
}

pub(crate) fn machine_view(
    db: &Connection,
    owner: &str,
    m: &Machine,
    private: bool,
    now: i64,
) -> Result<Value, Error> {
    let busy = reserved(db, m, now)?;
    let reason = if !m.config.policy.enabled {
        Some("Paused")
    } else if !current(db, owner, m, "machine.run")?
        || !crate::security::project_source_restrictions::ProjectSourceRestrictions::load(
            db, owner,
        )?
        .is_empty()
    {
        Some("Check project or terminal access")
    } else if m.config.target.login_key().is_some() && !has_secret(db, owner, &m.id, LOGIN)? {
        Some("Saved machine credential unavailable. Review the connection.")
    } else if maintaining(db, m, now)? {
        Some("Maintenance in progress or awaiting confirmation")
    } else if m.doctor.issue.is_some() {
        m.doctor.issue.as_deref()
    } else {
        m.score(now, &busy, None, None).err()
    };
    let mut view = json!({"id":m.id,"name":m.config.name,"kind":m.config.target.kind(),
        "enabled":m.config.policy.enabled,"reason":reason,"reserved":busy,"slots":m.config.policy.slots,
        "tasks":m.config.policy.tasks.iter().map(|t|&t.name).collect::<Vec<_>>(),
        "allowCommands":m.config.policy.allow_commands,"doctor":m.doctor});
    view["taskIssues"] = Value::Object(
        m.config
            .policy
            .tasks
            .iter()
            .filter_map(|task| {
                let issue = reason.or_else(|| m.score(now, &busy, Some(task), None).err())?;
                Some((task.name.clone(), json!(issue)))
            })
            .collect(),
    );
    if private {
        view["version"] = json!(m.version);
        view["config"] = json!(m.config);
        view["hasLoginPassword"] = json!(has_secret(db, owner, &m.id, LOGIN)?);
        view["usesAdminPassword"] = json!(m.uses_admin_password);
        view["hasAdminPassword"] = json!(has_secret(db, owner, &m.id, ADMIN)?);
    }
    Ok(view)
}

impl Target {
    fn kind(&self) -> &'static str {
        match self {
            Target::Node { .. } => "node",
            Target::Ssh { .. } => "ssh",
            Target::Gateway => "gateway",
        }
    }
}

/// Keep socket identity evidence separate from anything serialized to the owner or the agent.
pub(crate) struct Snapshot {
    pub data: Value,
    pub connections: Vec<(usize, String, String)>,
}

pub(crate) fn snapshot(
    db: &Connection,
    owner: &str,
    project: Option<&str>,
    now: i64,
) -> Result<Snapshot, Error> {
    let private = project.is_none();
    let enrolled = list(db, owner, project)?;
    let connections = enrolled
        .iter()
        .enumerate()
        .filter_map(|(idx, m)| {
            if !m.config.policy.enabled {
                return None;
            }
            match &m.config.target {
                Target::Node { node_id } => Some((idx, node_id.clone(), m.pairing.clone()?)),
                _ => None,
            }
        })
        .collect();
    let machines = enrolled
        .iter()
        .map(|m| machine_view(db, owner, m, private, now))
        .collect::<Result<Vec<_>, _>>()?;
    let mut result = json!({"machines":machines,"jobs":history(db,owner,project)?});
    if !private {
        return Ok(Snapshot {
            data: result,
            connections,
        });
    }
    let gateway = UserService::new(db).is_owner(owner)?;
    result["gatewayOwner"] = json!(gateway);
    result["gatewayPlatform"] = json!(std::env::consts::OS);
    result["sshSupported"] = json!(cfg!(unix));
    result["tools"] = json!(CHECK_TOOLS);
    let mut stmt=db.prepare("SELECT id,title,root_path FROM projects WHERE user_id=?1 AND status='active'
        AND kind='workspace' AND COALESCE(node_id,'gateway') IN ('','gateway') AND length(root_path)>0
        ORDER BY last_active_at DESC LIMIT 1024")?;
    result["projects"]=Value::Array(stmt.query_map([owner],|r|Ok(json!({
        "id":r.get::<_,String>(0)?,"title":r.get::<_,Option<String>>(1)?,"root":r.get::<_,String>(2)?
    })))?.collect::<rusqlite::Result<_>>()?);
    let mut stmt = db.prepare(
        "SELECT node_id,name,platform FROM nodes WHERE user_id=?1 AND node_id<>'gateway'
        AND EXISTS(SELECT 1 FROM node_credentials c WHERE c.node_id=nodes.node_id AND c.user_id=?1)
        ORDER BY name,node_id LIMIT 1024",
    )?;
    let grants = NodePermissionsService::new(Some(db));
    result["nodes"]=Value::Array(stmt.query_map([owner],|r|{
        let id=r.get::<_,String>(0)?;
        Ok(json!({"nodeId":id,"name":r.get::<_,Option<String>>(1)?,"platform":r.get::<_,Option<String>>(2)?,
            "terminalGranted":grants.is_granted(&id,NodeCapability::Terminal)}))
    })?.collect::<rusqlite::Result<_>>()?);
    let mut accounts = vec![];
    if gateway {
        let mut stmt = db.prepare(
            "SELECT key FROM user_secrets WHERE user_id=? AND type='ssh-password'
            AND length(key)<=330 ORDER BY updated_at DESC LIMIT 1024",
        )?;
        for key in stmt.query_map([owner], |r| r.get::<_, String>(0))? {
            let key = key?;
            let Some((username, host_port)) = key.split_once('@') else {
                continue;
            };
            let Some((host, port)) = host_port.rsplit_once(':') else {
                continue;
            };
            let Ok(port) = port.parse::<u16>() else {
                continue;
            };
            if valid_account(username, host, port) && key == format!("{username}@{host}:{port}") {
                accounts.push(json!({"username":username,"host":host,"port":port}));
            }
        }
    }
    result["sshAccounts"] = json!(accounts);
    Ok(Snapshot {
        data: result,
        connections,
    })
}

#[cfg(test)]
pub(crate) fn overview(
    db: &Connection,
    owner: &str,
    project: Option<&str>,
    now: i64,
) -> Result<Value, Error> {
    Ok(snapshot(db, owner, project, now)?.data)
}
