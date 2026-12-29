//! Native port of the thread restart-recovery lifecycle from
//! `packages/gateway/src/services/threads.ts`.
//!
//! Reference spans (TypeScript, `ThreadStore`):
//! - constants:        `RESTART_ERROR`, `RESTART_ACTIVITY_SUMMARY`,
//!   `CANCELLED_DELIVERY_ERROR`, `BLOCKED_ERROR_PREFIX`
//! - `queueRestartRecovery` / `listPendingRecovery` / `claimRecovery` /
//!   `getRecovery` / `clearRecovery`
//! - status transitions: `markRunning`, `markCompleted`,
//!   `markCompletedAndClearSession`, `clearSession`,
//!   `markError`, `markInterrupted`
//!
//! Semantics preserved from the reference:
//! - `queue_restart_recovery` is idempotent: it re-queues rows that are still
//!   `running`, plus rows that are already `interrupted` *and* still have a
//!   `thread_recovery` row (so a restart in the middle of a recovery attempt
//!   does not forget it), de-duplicated by thread id, running rows first in
//!   `updated_at DESC` order within that set. It also recovers legacy paired
//!   blocks with a current owned chat and a live session on the saved device.
//! - a stale provider session id is only overwritten when the thread still
//!   carries one; a `None` session never erases a previous stale id.
//! - queue records and their thread status and handle changes are committed
//!   together so recovery only sees complete transitions.
//! - `claim_recovery` is a compare-and-set: it only succeeds while
//!   `pending = 1`, and increments `attempts` on success.
//! - `mark_error` maps any `Execution blocked: …` message onto the `blocked`
//!   status and keeps the provider session id for manual continuation.
//!   `record_paired_error` can queue a blocked turn and retire its handle in
//!   the transaction that records the failure.
//! - `mark_interrupted` deliberately does *not* touch `error`; the reference
//!   leaves the previous error text in place and only the restart path
//!   (`RESTART_ERROR`) rewrites it.
//!
//! - interruption atomically clears recovery, updates the thread, and cancels
//!   its queued team deliveries, including when invoked inside a transaction.

use crate::runtime::execution_sessions::MAX_RESTART_ATTEMPTS;
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde_json::{Value, json};

use super::{
    execution_guard::ExecutionCheckpoint, sessions::SessionService,
    thread_activity::MAX_ACTIVITY_PAYLOAD_BYTES,
};
use crate::runtime::team_chat_mount::with_service;
use crate::services::agent_control::AgentControlService;
use crate::services::projects::{ProjectService, local_execution_allowed};
use crate::services::repositories::RepositoryService;
use crate::services::team_chat::{PersonaAgentProfile, TeamRoom, TeamRoomMessage};
use crate::services::team_handoff_authority;

/// Status while boot recovery records interrupted work for manual continuation.
pub const RESTART_ERROR: &str = "Gateway restarted. Resume this thread to continue saved work.";
pub(crate) const RESTART_ATTEMPTS_EXHAUSTED: &str =
    "Automatic recovery stopped after repeated gateway failures. Resume this thread manually.";
pub(crate) const BLOCKED_ATTEMPTS_EXHAUSTED: &str = "Automatic continuation stopped after repeated execution blocks. Resume this thread manually; the blocker evidence is in the activity log.";
/// Activity summary recorded alongside the interrupted status.
pub const RESTART_ACTIVITY_SUMMARY: &str = "Gateway restarted. Thread interrupted.";
/// Activity `kind` used when the restart queue records itself on a thread.
pub const RESTART_ACTIVITY_KIND: &str = "session";
/// Reference `CANCELLED_DELIVERY_ERROR`.
pub const CANCELLED_DELIVERY_ERROR: &str = "Thread was stopped before this delivery started.";
/// Reference `BLOCKED_ERROR_PREFIX`.
pub const BLOCKED_ERROR_PREFIX: &str = "Execution blocked:";

pub type Result<T> = std::result::Result<T, rusqlite::Error>;

/// A row of `thread_recovery`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoveryEntry {
    pub thread_id: String,
    pub pending: bool,
    pub attempts: i64,
    pub stale_provider_session_id: Option<String>,
}

/// The `agent_threads` columns the recovery lifecycle reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoveryThread {
    pub id: String,
    pub status: String,
    pub provider_session_id: Option<String>,
}

const SELECT_RECOVERY: &str =
    "select thread_id, pending, attempts, stale_provider_session_id from thread_recovery";

fn row_to_entry(row: &rusqlite::Row<'_>) -> rusqlite::Result<RecoveryEntry> {
    Ok(RecoveryEntry {
        thread_id: row.get(0)?,
        pending: row.get::<_, i64>(1)? != 0,
        attempts: row.get(2)?,
        stale_provider_session_id: row.get(3)?,
    })
}

/// `select * from agent_threads where status = 'running' order by updated_at desc`
pub fn list_running(connection: &Connection) -> Result<Vec<RecoveryThread>> {
    let mut statement = connection.prepare(
        "select id, status, provider_session_id from agent_threads \
         where status = 'running' order by updated_at desc, id asc",
    )?;
    let rows = statement.query_map([], |row| {
        Ok(RecoveryThread {
            id: row.get(0)?,
            status: row.get(1)?,
            provider_session_id: row.get(2)?,
        })
    })?;
    rows.collect()
}

/// Single-row read used to join `thread_recovery` back onto its thread.
pub fn get_thread(connection: &Connection, id: &str) -> Result<Option<RecoveryThread>> {
    connection
        .query_row(
            "select id, status, provider_session_id from agent_threads where id = ?1",
            params![id],
            |row| {
                Ok(RecoveryThread {
                    id: row.get(0)?,
                    status: row.get(1)?,
                    provider_session_id: row.get(2)?,
                })
            },
        )
        .optional()
}

/// `getRecovery(threadId)`.
pub fn get_recovery(connection: &Connection, thread_id: &str) -> Result<Option<RecoveryEntry>> {
    connection
        .query_row(
            &format!("{SELECT_RECOVERY} where thread_id = ?1"),
            params![thread_id],
            row_to_entry,
        )
        .optional()
}

/// `listPendingRecovery()`.
pub fn list_pending_recovery(connection: &Connection) -> Result<Vec<RecoveryEntry>> {
    let mut statement = connection.prepare(&format!(
        "{SELECT_RECOVERY} where pending = 1 order by thread_id asc"
    ))?;
    let rows = statement.query_map([], row_to_entry)?;
    rows.collect()
}

pub(crate) struct RestartCandidate {
    pub thread_id: String,
    pub session_id: String,
    pub owner: crate::security::http_auth::AuthUser,
    pub attempts: i64,
}

// Local blocks need a checkpoint written under the current chat binding.
// Paired recovery still requires a live or retired provider handle.
const RECOVERY_PENDING: &str = "r.pending = 1 \
    AND ((t.provider_session_id IS NULL \
          AND (t.execution_node_id IS NULL OR t.execution_node_id IN ('gateway', '')) \
          AND (t.status = 'interrupted' \
               OR (t.status = 'blocked' AND t.error GLOB 'Execution blocked:*' \
                   AND r.stale_provider_session_id IS NULL \
                   AND EXISTS (SELECT 1 FROM agent_thread_activities a \
                                WHERE a.thread_id = t.id AND a.kind = 'execution.checkpoint' \
                                  AND a.summary = t.error \
                                  AND CASE WHEN json_valid(a.payload) \
                                      THEN json_extract(a.payload, '$.sessionId') END = t.session_id)))) \
         OR (t.execution_node_id NOT IN ('gateway', '') \
             AND ((t.status = 'interrupted' AND t.provider_session_id <> '') \
                  OR (t.status IN ('interrupted', 'blocked') AND t.provider_session_id IS NULL \
                      AND r.stale_provider_session_id <> '')))) \
    AND (t.pr_state IS NULL OR t.pr_state NOT IN ('merged', 'closed'))";

pub(crate) fn list_restart_candidates(
    db: &Connection,
    after: Option<&str>,
) -> Result<Vec<RestartCandidate>> {
    let mut statement = db.prepare(&format!(
        "SELECT t.id, t.session_id, u.id, u.username, r.attempts \
           FROM thread_recovery r JOIN agent_threads t ON t.id = r.thread_id \
           JOIN users u ON u.id = t.user_id \
          WHERE {RECOVERY_PENDING} AND t.session_id IS NOT NULL AND (?1 IS NULL OR t.id > ?1) \
          ORDER BY t.id LIMIT 32"
    ))?;
    statement
        .query_map([after], |row| {
            Ok(RestartCandidate {
                thread_id: row.get(0)?,
                session_id: row.get(1)?,
                owner: crate::security::http_auth::AuthUser {
                    id: row.get(2)?,
                    username: row.get(3)?,
                },
                attempts: row.get(4)?,
            })
        })?
        .collect()
}

pub(crate) fn pending_owned_recovery(
    db: &Connection,
    thread_id: &str,
    owner: &str,
    session_id: &str,
) -> Result<Option<RecoveryEntry>> {
    db.query_row(
        &format!(
            "SELECT r.thread_id, r.pending, r.attempts, r.stale_provider_session_id \
           FROM thread_recovery r JOIN agent_threads t ON t.id = r.thread_id \
           JOIN users u ON u.id = t.user_id \
          WHERE {RECOVERY_PENDING} AND t.id = ?1 AND u.id = ?2 AND t.session_id = ?3"
        ),
        params![thread_id, owner, session_id],
        row_to_entry,
    )
    .optional()
}

/// The assignment admitted on a local thread. A reused chat session can retain
/// the first assignment's provenance, so the turn carries its own binding.
#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub(crate) struct LocalDelivery {
    pub(crate) id: String,
    pub(crate) room_id: String,
    pub(crate) agent_id: String,
    pub(crate) message_id: String,
    pub(crate) session_id: String,
    pub(crate) owner: String,
    pub(crate) provider: String,
    pub(crate) model: Option<String>,
    pub(crate) project_id: Option<String>,
    pub(crate) project_root: Option<String>,
    pub(crate) workspace: String,
    pub(crate) runtime_mode: String,
    pub(crate) allowed_tools: Value,
    pub(crate) handoff: Option<super::team_handoff_authority::ThreadHandoff>,
}

/// The stored profile, room and message are read again at each irreversible boundary.
#[derive(PartialEq, Eq)]
struct Assignment {
    owner: String,
    thread: String,
    room: TeamRoom,
    agent: PersonaAgentProfile,
    profile: Value,
    message: TeamRoomMessage,
    base: Option<String>,
    mode: String,
    node: String,
}

fn current_assignment(db: &Connection, id: &str, recovering: bool) -> Result<Option<Assignment>> {
    let row = db.query_row(
        "SELECT r.user_id, d.session_id, d.room_id, d.agent_id, d.message_id, m.data, p.data,
                t.provider_id, t.model, t.runtime_mode, coalesce(t.execution_node_id, 'gateway')
         FROM team_room_deliveries d
         JOIN team_room_messages m ON m.id = d.message_id AND m.room_id = d.room_id
         JOIN team_rooms r ON r.id = d.room_id
         JOIN agent_threads t ON t.id = d.session_id AND t.user_id = r.user_id AND t.persona_agent_id = d.agent_id
         JOIN persona_agents p ON p.id = d.agent_id AND p.user_id = r.user_id
         WHERE d.id = ?1 AND d.status = 'running' AND t.kind = 'delivery'
           AND ((NOT ?2 AND t.status IN ('idle','completed'))
                OR (?2 AND t.status IN ('blocked','interrupted','running','completed','error')))",
        params![id, recovering], |r| Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,
            r.get::<_,String>(3)?,r.get::<_,String>(4)?,r.get::<_,String>(5)?,r.get::<_,String>(6)?,
            r.get::<_,String>(7)?,r.get::<_,Option<String>>(8)?,r.get::<_,String>(9)?,
            r.get::<_,String>(10)?)),
    ).optional()?;
    let Some((
        owner,
        thread,
        room_id,
        agent_id,
        message_id,
        raw,
        profile,
        provider,
        model,
        mode,
        node,
    )) = row
    else {
        return Ok(None);
    };
    if halted(db, &owner)? {
        return Ok(None);
    }
    let Some((room, agent)) = with_service(db, |service| {
        let room = service.get(&owner, &room_id).ok()?;
        let agent = service
            .room_members(&owner, &room_id)
            .ok()?
            .into_iter()
            .find(|agent| agent.id == agent_id)?;
        Some((room, agent))
    })?
    else {
        return Ok(None);
    };
    let (Ok(message), Ok(profile)) = (
        serde_json::from_str::<TeamRoomMessage>(&raw),
        serde_json::from_str::<Value>(&profile),
    ) else {
        return Ok(None);
    };
    if agent.paused
        || agent.provider_id.trim().is_empty()
        || agent.provider_id != provider
        || agent.model != model
        || !matches!(mode.as_str(), "supervised" | "full-access")
        || room.id != room_id
        || message.id != message_id
        || message.room_id != room_id
        || !message.recipient_ids.contains(&agent_id)
        || message.content.trim().is_empty()
        || (message.sender.kind == "user" && message.sender.id != owner)
        || (message.sender.kind != "user"
            && team_handoff_authority::for_thread(db, &owner, &thread)?.is_none())
    {
        return Ok(None);
    }
    if let Some(tools) = profile.get("allowedTools")
        && !tools
            .as_array()
            .is_some_and(|tools| tools.iter().all(Value::is_string))
    {
        return Ok(None);
    }
    let (Some(project), Some(root)) = (room.project_id.as_deref(), room.project_path.as_deref())
    else {
        return Ok(None);
    };
    let Some(project_row) = ProjectService::new(db).get(project, Some(&owner))? else {
        return Ok(None);
    };
    if project_row.root_path.as_deref() != Some(root)
        || project_row.user_id.as_deref() != Some(&owner)
    {
        return Ok(None);
    }
    let repo = RepositoryService::new(db).find_by_path(root, Some(&owner))?;
    if node == "gateway" {
        if !local_execution_allowed(db, &owner, Some(project))? {
            return Ok(None);
        }
        if repo
            .as_ref()
            .and_then(|repo| repo.device_id.as_deref())
            .is_some_and(|node| node != "gateway")
        {
            return Ok(None);
        }
    } else {
        let project_node = project_row.node_id.as_deref().unwrap_or("gateway");
        let repo_node = repo
            .as_ref()
            .and_then(|repo| repo.device_id.as_deref())
            .unwrap_or("gateway");
        if (project_node != node && repo_node != node)
            || (project_node != "gateway" && project_node != node)
            || (repo_node != "gateway" && repo_node != node)
        {
            return Ok(None);
        }
    }
    Ok(Some(Assignment {
        owner,
        thread,
        room,
        agent,
        profile,
        message,
        mode,
        node,
        base: repo.map(|repo| repo.default_branch),
    }))
}

impl LocalDelivery {
    pub(crate) fn may_recover(&self, db: &Connection, owner: &str, thread: &str) -> Result<bool> {
        // Team metadata limits auto routing to native models. External provider
        // sessions have their own recovery path and cannot use this checkpoint.
        if self.owner != owner || !matches!(self.provider.as_str(), "jait" | "auto") {
            return Ok(false);
        }
        let Some(work) = current_assignment(db, &self.id, true)? else {
            return Ok(false);
        };
        if work.owner != owner
            || work.thread != thread
            || work.node != "gateway"
            || work.room.id != self.room_id
            || work.room.project_id != self.project_id
            || work.room.project_path != self.project_root
            || work.agent.id != self.agent_id
            || work.agent.provider_id != self.provider
            || work.agent.model != self.model
            || work.profile["allowedTools"] != self.allowed_tools
            || work.mode != self.runtime_mode
            || !team_handoff_authority::for_thread(db, owner, thread)
                .is_ok_and(|scope| scope == self.handoff)
        {
            return Ok(false);
        }
        let Some(session) = SessionService::new(db).get(&self.session_id, Some(owner))? else {
            return Ok(false);
        };
        let metadata: Value = session
            .metadata
            .as_deref()
            .and_then(|raw| serde_json::from_str(raw).ok())
            .unwrap_or_default();
        if session.status.as_deref() != Some("active")
            || session.project_id != self.project_id
            || session.project_path.as_deref() != Some(self.workspace.as_str())
            || metadata["teamWork"]["roomId"] != self.room_id
            || metadata["teamWork"]["agentId"] != self.agent_id
            || metadata["teamDelivery"].as_object().is_none()
            || metadata["teamDelivery"]["allowedTools"] != self.allowed_tools
            || !session.allows_local_execution(db, owner)?
            || work.message.id != self.message_id
        {
            return Ok(false);
        }
        db.query_row(
            "SELECT EXISTS(SELECT 1 FROM agent_threads t WHERE t.id = ?1 AND t.user_id = ?2
               AND t.session_id = ?3 AND t.working_directory = ?4 AND t.provider_session_id IS NULL
               AND (t.pr_state IS NULL OR t.pr_state NOT IN ('merged','closed')))",
            params![thread, owner, self.session_id, self.workspace],
            |row| row.get(0),
        )
    }

    pub(super) fn workspace_available(&self, db: &Connection, thread: &str) -> Result<bool> {
        db.query_row(
            "SELECT NOT EXISTS(SELECT 1 FROM agent_threads WHERE working_directory = ?1
                                AND id <> ?2 AND status = 'running')",
            params![self.workspace, thread],
            |row| row.get(0),
        )
    }

    pub(crate) fn release_recovery(
        &self,
        db: &Connection,
        owner: &str,
        thread: &str,
    ) -> Result<()> {
        if self.owner == owner {
            let reason = if halted(db, owner)? {
                "Autonomous work halted by user."
            } else {
                "Automatic continuation ended. Review the work thread before retrying."
            };
            db.execute(
                "UPDATE team_room_deliveries AS d SET status = 'interrupted', error = ?7
                  WHERE d.id = ?1 AND d.session_id = ?2 AND d.room_id = ?3 AND d.agent_id = ?4
                    AND d.message_id = ?5 AND d.status = 'running'
                    AND EXISTS (SELECT 1 FROM team_rooms r WHERE r.id = d.room_id AND r.user_id = ?6)",
                params![self.id, thread, self.room_id, self.agent_id, self.message_id, owner, reason],
            )?;
        }
        Ok(())
    }

    pub(super) fn settle(
        &self,
        db: &Connection,
        owner: &str,
        thread: &str,
        status: &str,
        error: Option<&str>,
        answer: Option<&str>,
    ) -> Result<bool> {
        let same_assignment = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM team_room_deliveries d
             JOIN team_room_messages m ON m.id=d.message_id AND m.room_id=d.room_id
             JOIN agent_threads t ON t.id=d.session_id AND t.user_id=?3
             WHERE d.id=?1 AND d.session_id=?2 AND t.session_id=?4
               AND d.room_id=?5 AND d.agent_id=?6 AND d.message_id=?7)",
            params![
                self.id,
                thread,
                owner,
                self.session_id,
                self.room_id,
                self.agent_id,
                self.message_id
            ],
            |row| row.get::<_, bool>(0),
        )?;
        if !same_assignment {
            return Ok(false);
        }
        settle(db, &self.id, owner, thread, status, error, answer)
    }

    pub(super) fn settle_exhausted(
        &self,
        tx: &Transaction<'_>,
        owner: &str,
        thread: &str,
        guard_reason: &str,
    ) -> Result<()> {
        let settled = self.settle(
            tx,
            owner,
            thread,
            "blocked",
            Some(BLOCKED_ATTEMPTS_EXHAUSTED),
            None,
        )?;
        if settled {
            crate::routes::chat::team_execution::coordination::review_exhausted(
                tx,
                owner,
                self,
                guard_reason,
            )?;
        }
        Ok(())
    }
}

pub(crate) enum LocalRecovery {
    Restart,
    Guard {
        checkpoint_id: String,
        checkpoint: Box<ExecutionCheckpoint>,
        stop_reason: String,
        delivery: Option<Box<LocalDelivery>>,
    },
    Unavailable,
}

enum CheckpointLookup {
    Restart,
    Saved(String, Value),
    Unavailable,
}

fn local_checkpoint(db: &Connection, id: &str, status: &str) -> Result<CheckpointLookup> {
    let activity = db.query_row(
        "SELECT id, kind, CASE WHEN kind = 'message' AND length(CAST(payload AS BLOB)) <= ?2
                               THEN payload END
           FROM agent_thread_activities WHERE thread_id = ?1
             AND (kind = 'execution.checkpoint' OR (kind = 'message' AND CASE WHEN json_valid(payload)
                 THEN json_extract(payload, '$.role') IS NOT 'assistant' ELSE 1 END))
          ORDER BY rowid DESC LIMIT 1",
        params![id, MAX_ACTIVITY_PAYLOAD_BYTES as i64],
        |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, Option<String>>(2)?)),
    ).optional()?;
    let checkpoint_id = match (status, activity) {
        ("blocked", Some((id, kind, _))) if kind == "execution.checkpoint" => id,
        ("interrupted" | "running", Some((_, kind, Some(message)))) if kind == "message" => {
            // A claimed turn records the checkpoint ID on its admission message.
            // A later manual start records a new message without that identity.
            let message: Value = serde_json::from_str(&message).unwrap_or_default();
            match message.get("recoveryCheckpointId") {
                Some(Value::String(id)) => id.to_owned(),
                Some(_) => return Ok(CheckpointLookup::Unavailable),
                None => return Ok(CheckpointLookup::Restart),
            }
        }
        ("interrupted", _) => return Ok(CheckpointLookup::Restart),
        _ => return Ok(CheckpointLookup::Unavailable),
    };
    let raw = db
        .query_row(
            "SELECT payload FROM agent_thread_activities
          WHERE id = ?1 AND thread_id = ?2 AND kind = 'execution.checkpoint'
            AND length(CAST(payload AS BLOB)) <= ?3",
            params![checkpoint_id, id, MAX_ACTIVITY_PAYLOAD_BYTES as i64],
            |row| row.get::<_, String>(0),
        )
        .optional()?;
    let Some(payload) = raw.and_then(|raw| serde_json::from_str::<Value>(&raw).ok()) else {
        return Ok(CheckpointLookup::Unavailable);
    };
    Ok(CheckpointLookup::Saved(checkpoint_id, payload))
}

/// Looks up the exact saved assignment even if its session or room has since
/// changed. Callers must validate the current assignment before using it.
pub(crate) fn saved_local_delivery(
    db: &Connection,
    id: &str,
    owner: &str,
) -> Result<Option<LocalDelivery>> {
    let status: Option<String> = db
        .query_row(
            "SELECT t.status FROM agent_threads t JOIN thread_recovery q ON q.thread_id = t.id
          WHERE t.id = ?1 AND t.user_id = ?2 AND q.stale_provider_session_id IS NULL",
            params![id, owner],
            |row| row.get(0),
        )
        .optional()?;
    let Some(status) = status else {
        return Ok(None);
    };
    let CheckpointLookup::Saved(_, payload) = local_checkpoint(db, id, &status)? else {
        return Ok(None);
    };
    Ok(serde_json::from_value(payload["localDelivery"].clone()).ok())
}

/// Called inside the owned recovery transaction before the saved error is cleared.
pub(crate) fn local_recovery(
    tx: &Transaction<'_>,
    id: &str,
    owner: &str,
    session_id: &str,
) -> Result<LocalRecovery> {
    let (status, error): (String, Option<String>) = tx.query_row(
        "SELECT status, error FROM agent_threads WHERE id = ?1 AND user_id = ?2 AND session_id = ?3",
        params![id, owner, session_id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let (checkpoint_id, payload) = match local_checkpoint(tx, id, &status)? {
        CheckpointLookup::Restart => return Ok(LocalRecovery::Restart),
        CheckpointLookup::Unavailable => return Ok(LocalRecovery::Unavailable),
        CheckpointLookup::Saved(id, payload) => (id, payload),
    };
    if payload["sessionId"].as_str() != Some(session_id) {
        return Ok(LocalRecovery::Unavailable);
    }
    let delivery = if let Some(binding) = payload.get("localDelivery") {
        let Ok(delivery) = serde_json::from_value::<LocalDelivery>(binding.clone()) else {
            return Ok(LocalRecovery::Unavailable);
        };
        if delivery.session_id != session_id || delivery.owner != owner {
            return Ok(LocalRecovery::Unavailable);
        }
        Some(Box::new(delivery))
    } else {
        if !local_guard_authorized(tx, id, owner)? {
            return Ok(LocalRecovery::Unavailable);
        }
        None
    };
    let Ok(checkpoint) = serde_json::from_value::<ExecutionCheckpoint>(payload) else {
        return Ok(LocalRecovery::Unavailable);
    };
    let Some(stop_reason) = checkpoint.stop_reason.clone() else {
        return Ok(LocalRecovery::Unavailable);
    };
    if status == "blocked" && error.as_deref() != Some(stop_reason.as_str()) {
        return Ok(LocalRecovery::Unavailable);
    }
    let Some(checkpoint) = checkpoint.continue_blocked() else {
        return Ok(LocalRecovery::Unavailable);
    };
    Ok(LocalRecovery::Guard {
        checkpoint_id,
        checkpoint: Box::new(checkpoint),
        stop_reason,
        delivery,
    })
}

fn local_guard_authorized(tx: &Transaction<'_>, id: &str, owner: &str) -> Result<bool> {
    // Team handoffs and running deliveries require their own admission grant.
    if !super::team_handoff_authority::for_thread(tx, owner, id).is_ok_and(|scope| scope.is_none())
    {
        return Ok(false);
    }
    tx.query_row(
        "SELECT NOT EXISTS (SELECT 1 FROM team_room_deliveries d
                             JOIN team_rooms r ON r.id = d.room_id AND r.user_id = ?2
                            WHERE d.session_id = ?1 AND d.status = 'running')",
        params![id, owner],
        |row| row.get(0),
    )
}

/// Records an eligible newly committed local block, preserving its previous claims.
pub(crate) fn queue_local_guard_block(
    tx: &Transaction<'_>,
    id: &str,
    owner: &str,
    session_id: &str,
    delivery: Option<&LocalDelivery>,
) -> Result<bool> {
    let Some(session) = SessionService::new(tx)
        .get(session_id, Some(owner))?
        .filter(|session| session.status.as_deref() == Some("active"))
    else {
        return Ok(false);
    };
    let authorized = match delivery {
        Some(delivery) => delivery.may_recover(tx, owner, id)?,
        None => local_guard_authorized(tx, id, owner)?,
    };
    if !session.allows_local_execution(tx, owner)? || !authorized {
        return Ok(false);
    }
    tx.execute(
        "INSERT INTO thread_recovery (thread_id, pending) SELECT t.id, 1 FROM agent_threads t
          WHERE t.id = ?1 AND t.user_id = ?2 AND t.session_id = ?3 AND t.status = 'blocked'
            AND (t.execution_node_id IS NULL OR t.execution_node_id IN ('gateway', ''))
            AND t.provider_session_id IS NULL AND (t.pr_state IS NULL OR t.pr_state NOT IN ('merged','closed'))
         ON CONFLICT(thread_id) DO UPDATE SET pending = 1, stale_provider_session_id = NULL",
        params![id, owner, session_id],
    ).map(|rows| rows == 1)
}

/// Releases revoked local team retries before provider preparation and reports
/// the exact running deliveries startup reconciliation must keep.
pub(crate) fn reconcile_local_deliveries(tx: &Transaction<'_>) -> Result<Vec<String>> {
    let candidates = {
        let mut statement = tx.prepare(
            "SELECT t.id, t.user_id FROM thread_recovery q JOIN agent_threads t ON t.id = q.thread_id
              WHERE q.pending = 1 AND q.stale_provider_session_id IS NULL AND t.user_id IS NOT NULL
                AND (t.kind = 'delivery' OR EXISTS (
                    SELECT 1 FROM team_room_deliveries d WHERE d.session_id = t.id))",
        )?;
        statement
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<Result<Vec<_>>>()?
    };
    let mut retained = Vec::new();
    for (thread, owner) in candidates {
        let Some(delivery) = saved_local_delivery(tx, &thread, &owner)? else {
            continue;
        };
        if pending_owned_recovery(tx, &thread, &owner, &delivery.session_id)?.is_some()
            && delivery.may_recover(tx, &owner, &thread)?
        {
            retained.push(delivery.id);
        } else {
            delivery.release_recovery(tx, &owner, &thread)?;
            clear_recovery(tx, &thread)?;
        }
    }
    Ok(retained)
}

/// The remote node a pending recovery thread is pinned to, if it is a paired thread.
pub(crate) fn pending_recovery_node(
    db: &Connection,
    thread_id: &str,
    owner: &str,
) -> Result<Option<String>> {
    db.query_row(
        "SELECT execution_node_id FROM agent_threads \
          WHERE id = ?1 AND user_id = ?2 AND execution_node_id IS NOT NULL \
            AND execution_node_id <> '' AND execution_node_id <> 'gateway'",
        params![thread_id, owner],
        |row| row.get(0),
    )
    .optional()
}

/// `queueRestartRecovery()` — flag resumable work for the supervisor.
///
/// Returns the queued thread ids in the reference's iteration order so callers
/// and tests can observe the exact set without re-querying.
pub fn queue_restart_recovery(connection: &mut Connection, now: &str) -> Result<Vec<String>> {
    let mut targets: Vec<RecoveryThread> = Vec::new();
    for thread in list_running(connection)? {
        if !targets.iter().any(|seen| seen.id == thread.id) {
            targets.push(thread);
        }
    }
    let mut statement = connection.prepare(SELECT_RECOVERY)?;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        let entry = row_to_entry(row)?;
        if let Some(thread) = get_thread(connection, &entry.thread_id)?
            && thread.status == "interrupted"
            && !targets.iter().any(|seen| seen.id == thread.id)
        {
            targets.push(thread);
        }
    }
    drop(rows);
    drop(statement);

    connection.execute(
        "UPDATE agent_threads SET provider_session_id = NULL
         WHERE status = 'blocked' AND provider_session_id IS NOT NULL
           AND (execution_node_id IS NULL OR execution_node_id = 'gateway')",
        [],
    )?;

    let mut queued = queue_legacy_paired_blocks(connection, now)?;
    queued.reserve(targets.len());
    for thread in targets {
        let transaction = connection.transaction()?;
        match thread.provider_session_id.as_deref() {
            Some(session) => transaction.execute(
                "insert into thread_recovery \
                     (thread_id, attempts, stale_provider_session_id, pending) \
                 values (?1, 0, ?2, 1) \
                 on conflict(thread_id) do update set \
                     stale_provider_session_id = excluded.stale_provider_session_id, \
                     pending = 1",
                params![thread.id, session],
            )?,
            None => transaction.execute(
                "insert into thread_recovery (thread_id, attempts, pending) values (?1, 0, 1) \
                 on conflict(thread_id) do update set pending = 1",
                params![thread.id],
            )?,
        };
        transaction.execute(
            "update agent_threads \
                set status = 'interrupted', \
                    provider_session_id = case \
                        when execution_node_id is not null \
                             and execution_node_id <> '' \
                             and execution_node_id <> 'gateway' \
                        then provider_session_id else null end, \
                    error = ?2, updated_at = ?3 \
              where id = ?1",
            params![thread.id, RESTART_ERROR, now],
        )?;
        transaction.execute(
            "insert into agent_thread_activities (id, thread_id, kind, summary, payload, created_at) \
             values (?1, ?2, ?3, ?4, null, ?5)",
            params![
                crate::db::identifiers::uuidv7().to_string(),
                thread.id,
                RESTART_ACTIVITY_KIND,
                RESTART_ACTIVITY_SUMMARY,
                now
            ],
        )?;
        transaction.commit()?;
        queued.push(thread.id);
    }
    Ok(queued)
}

fn queue_legacy_paired_blocks(connection: &mut Connection, now: &str) -> Result<Vec<String>> {
    let tx = connection.transaction()?;
    let candidates = {
        let mut statement = tx.prepare(
            "SELECT t.id, u.id, t.session_id, t.execution_node_id FROM agent_threads t
             JOIN users u ON u.id = t.user_id
             LEFT JOIN thread_recovery r ON r.thread_id = t.id
             WHERE t.status = 'blocked' AND t.provider_session_id <> ''
               AND t.execution_node_id NOT IN ('', 'gateway') AND t.session_id <> ''
               AND u.id <> '' AND coalesce(r.attempts, 0) < ?1
             ORDER BY t.updated_at DESC, t.id ASC",
        )?;
        statement
            .query_map([MAX_RESTART_ATTEMPTS], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                ))
            })?
            .collect::<Result<Vec<_>>>()?
    };
    let mut queued = Vec::new();
    for (id, owner, chat, node) in candidates {
        let current_chat = SessionService::new(&tx)
            .get(&chat, Some(&owner))?
            .is_some_and(|session| {
                session.status.as_deref() == Some("active")
                    && session.execution_node_id().as_deref() == Some(node.as_str())
            });
        if !current_chat || !queue_paired_block(&tx, &id, &owner, None, now)? {
            continue;
        }
        tx.execute(
            "INSERT INTO agent_thread_activities (id, thread_id, kind, summary, payload, created_at)
             VALUES (?1, ?2, ?3, 'Blocked work queued for automatic continuation', NULL, ?4)",
            params![
                crate::db::identifiers::uuidv7().to_string(),
                id,
                RESTART_ACTIVITY_KIND,
                now,
            ],
        )?;
        queued.push(id);
    }
    tx.commit()?;
    Ok(queued)
}

/// `claimRecovery(threadId)` — compare-and-set so two supervisors never resume
/// the same thread twice.
pub fn claim_recovery(connection: &Connection, thread_id: &str) -> Result<bool> {
    let changed = connection.execute(
        "update thread_recovery set pending = 0, attempts = attempts + 1 \
          where thread_id = ?1 and pending = 1",
        params![thread_id],
    )?;
    Ok(changed > 0)
}

/// `clearRecovery(threadId)`.
pub fn clear_recovery(connection: &Connection, thread_id: &str) -> Result<bool> {
    let changed = connection.execute(
        "delete from thread_recovery where thread_id = ?1",
        params![thread_id],
    )?;
    Ok(changed > 0)
}

/// `markRunning(id, providerSessionId)` — note the reference does *not* clear a
/// recovery row here.
pub fn mark_running(
    connection: &Connection,
    id: &str,
    provider_session_id: &str,
    now: &str,
) -> Result<bool> {
    let changed = connection.execute(
        "update agent_threads \
            set status = 'running', provider_session_id = ?2, error = null, \
                completed_at = null, updated_at = ?3 \
          where id = ?1",
        params![id, provider_session_id, now],
    )?;
    Ok(changed > 0)
}

/// `markCompleted(id)`.
pub fn mark_completed(connection: &Connection, id: &str, now: &str) -> Result<bool> {
    clear_recovery(connection, id)?;
    let changed = connection.execute(
        "update agent_threads \
            set status = 'completed', error = null, completed_at = ?2, updated_at = ?2 \
          where id = ?1",
        params![id, now],
    )?;
    Ok(changed > 0)
}

/// `markCompletedAndClearSession(id)` — same as `mark_completed` plus a dropped
/// provider session id (the reference routes it through the same update helper).
pub fn mark_completed_and_clear_session(
    connection: &Connection,
    id: &str,
    now: &str,
) -> Result<bool> {
    clear_recovery(connection, id)?;
    let changed = connection.execute(
        "update agent_threads \
            set status = 'completed', provider_session_id = null, error = null, \
                completed_at = ?2, updated_at = ?2 \
          where id = ?1",
        params![id, now],
    )?;
    Ok(changed > 0)
}

/// `clearSession(id)`.
pub fn clear_session(connection: &Connection, id: &str, now: &str) -> Result<bool> {
    let changed = connection.execute(
        "update agent_threads set provider_session_id = null, updated_at = ?2 where id = ?1",
        params![id, now],
    )?;
    Ok(changed > 0)
}

/// `markError(id, error)` — `Execution blocked:` messages become `blocked` and
/// keep their provider session; every other error drops it.
pub fn mark_error(connection: &Connection, id: &str, error: &str, now: &str) -> Result<bool> {
    clear_recovery(connection, id)?;
    let blocked = error.starts_with(BLOCKED_ERROR_PREFIX);
    let status = if blocked { "blocked" } else { "error" };
    let changed = connection.execute(
        "update agent_threads \
            set status = ?2, error = ?3, \
                provider_session_id = case when ?4 = 1 then provider_session_id else null end, \
                updated_at = ?5 \
          where id = ?1",
        params![id, status, error, i64::from(blocked), now],
    )?;
    Ok(changed > 0)
}

/// A current authenticated paired turn can retry a guard block on its saved
/// device. The caller has already checked its binding in this transaction.
pub(crate) fn record_paired_error(
    tx: &Transaction<'_>,
    id: &str,
    owner: &str,
    error: &str,
    now: &str,
    may_recover: bool,
) -> Result<&'static str> {
    let blocked = error.starts_with(BLOCKED_ERROR_PREFIX);
    let queued = blocked && may_recover && queue_paired_block(tx, id, owner, Some(error), now)?;
    if !queued {
        mark_error(tx, id, error, now)?;
    }
    Ok(if blocked { "blocked" } else { "error" })
}

/// Retire the paired handle and preserve the attempt count. A new failure
/// starts from a running row. At startup a blocked row keeps its saved error.
fn queue_paired_block(
    tx: &Transaction<'_>,
    id: &str,
    owner: &str,
    new_error: Option<&str>,
    now: &str,
) -> Result<bool> {
    // Team handoffs need their original grant and delivery to resume.
    if !super::team_handoff_authority::for_thread(tx, owner, id).is_ok_and(|scope| scope.is_none())
    {
        return Ok(false);
    }
    let expected_status = if new_error.is_some() {
        "running"
    } else {
        "blocked"
    };
    let queued = tx.execute(
        "INSERT INTO thread_recovery (thread_id, attempts, stale_provider_session_id, pending)
         SELECT t.id, 0, t.provider_session_id, 1 FROM agent_threads t
          WHERE t.id = ?1 AND t.user_id = ?2 AND t.status = ?3
            AND t.execution_node_id NOT IN ('', 'gateway') AND t.provider_session_id <> ''
            AND t.session_id IS NOT NULL AND (t.pr_state IS NULL OR t.pr_state NOT IN ('merged', 'closed'))
            AND NOT EXISTS (SELECT 1 FROM team_room_deliveries d
                             JOIN team_rooms r ON r.id = d.room_id AND r.user_id = t.user_id
                            WHERE d.session_id = t.id AND d.status = 'running')
         ON CONFLICT(thread_id) DO UPDATE SET
             stale_provider_session_id = excluded.stale_provider_session_id,
             pending = 1",
        params![id, owner, expected_status],
    )? == 1;
    if queued {
        tx.execute(
            "UPDATE agent_threads SET status = 'blocked', error = coalesce(?3, error),
                    provider_session_id = NULL, updated_at = ?4
              WHERE id = ?1 AND user_id = ?2",
            params![id, owner, new_error, now],
        )?;
    }
    Ok(queued)
}

/// `markInterrupted(id)` — atomically clears recovery, interrupts the thread,
/// and cancels its queued team deliveries. Leaves the thread error untouched.
/// A savepoint permits callers to include this operation in a larger transaction.
///
/// This is a persistence primitive, not an authorization or cancellation entry
/// point. The session owner must authenticate and authorize the thread, serialize
/// this transition with starts and provider events, and stop the correct active
/// (or stale remote) provider session before using it for a full stop. It must
/// also clean up subscriptions and resume registrations. Otherwise a late event
/// can overwrite this state or an active worker can continue after it is saved.
/// A turn-only interrupt has different semantics and must not call this helper:
/// it retains the provider session and does not cancel queued deliveries.
pub fn mark_interrupted(connection: &Connection, id: &str, owner: &str, now: &str) -> Result<bool> {
    connection.execute_batch("SAVEPOINT mark_interrupted")?;
    let result = (|| {
        let changed = connection.execute(
            "update agent_threads
                set status = 'interrupted', provider_session_id = null, updated_at = ?2
              where id = ?1 and user_id = ?3",
            params![id, now, owner],
        )?;
        if changed == 0 {
            return Ok(false);
        }
        clear_recovery(connection, id)?;
        connection.execute(
            "update team_room_deliveries set status = 'cancelled', error = ?2
              where session_id = ?1 and status = 'queued'
                and room_id in (select id from team_rooms where user_id = ?3)",
            params![id, CANCELLED_DELIVERY_ERROR, owner],
        )?;
        Ok(true)
    })();
    match result {
        Ok(changed) => {
            connection.execute_batch("RELEASE mark_interrupted")?;
            Ok(changed)
        }
        Err(error) => {
            let _ =
                connection.execute_batch("ROLLBACK TO mark_interrupted; RELEASE mark_interrupted");
            Err(error)
        }
    }
}

fn halted(db: &Connection, owner: &str) -> Result<bool> {
    AgentControlService::new(db, &String::new).is_halted(owner)
}

/// The status and room reply commit with the corresponding thread activity.
/// A concurrent stop, deletion or a different owner must win over a late result.
pub(super) fn settle(
    db: &Connection,
    id: &str,
    owner: &str,
    thread: &str,
    status: &str,
    error: Option<&str>,
    answer: Option<&str>,
) -> Result<bool> {
    let Some((room, agent, parent, profile)) = db.query_row(
        "SELECT d.room_id,d.agent_id,d.message_id,p.data FROM team_room_deliveries d
         JOIN team_rooms r ON r.id=d.room_id AND r.user_id=?2
         JOIN agent_threads t ON t.id=d.session_id AND t.user_id=r.user_id AND t.persona_agent_id=d.agent_id
         LEFT JOIN persona_agents p ON p.id=d.agent_id AND p.user_id=r.user_id
         WHERE d.id=?1 AND d.session_id=?3 AND d.status='running'
           AND (?4 <> 'blocked' OR (t.kind='delivery'
             AND (t.status='blocked' OR (t.status='error' AND t.error=?5 AND ?6=?5))
             AND EXISTS (SELECT 1 FROM team_room_messages m WHERE m.room_id=d.room_id AND m.id=d.message_id)))",
        params![id, owner, thread, status, BLOCKED_ATTEMPTS_EXHAUSTED, error],
        |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?, row.get::<_, Option<String>>(3)?)),
    ).optional()? else {
        return Ok(false);
    };
    let reply = answer.map(str::trim).filter(|s| !s.is_empty());
    let posted = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM team_room_messages m
         WHERE m.room_id=?1 AND m.rowid > (SELECT rowid FROM team_room_messages WHERE room_id=?1 AND id=?2)
         AND json_valid(m.data) AND json_extract(m.data,'$.sender.sourceSessionId')=?3
         AND json_extract(m.data,'$.kind') IN ('blocked','result','verification'))",
        params![room, parent, thread],
        |row| row.get::<_, bool>(0),
    )?;
    let (state, detail) = match status {
        "completed" if posted || reply.is_some() => ("completed", None),
        "completed" => (
            "failed",
            Some("The provider ended the turn without an answer."),
        ),
        "interrupted" => ("cancelled", error),
        "blocked" if halted(db, owner)? => ("interrupted", Some("Autonomous work halted by user.")),
        "blocked" => ("blocked", error),
        _ => ("failed", error),
    };
    let changed = db.execute(
        "UPDATE team_room_deliveries SET status=?2,error=?3 WHERE id=?1 AND status='running'",
        params![id, state, detail],
    )?;
    if changed != 1 {
        return Ok(false);
    }
    let (kind, content) = match (state, posted, reply) {
        ("blocked", false, _) => (
            "blocked",
            "An execution guard stopped this work. See the task thread for details.",
        ),
        ("completed", false, Some(reply)) => {
            let content = if reply.encode_utf16().count() > 600
                || reply.split('\n').count() > 4
                || reply.lines().any(|line| {
                    let count = line.bytes().take_while(|b| *b == b'#').count();
                    (1..=6).contains(&count) && line[count..].starts_with(char::is_whitespace)
                }) {
                "I've left a detailed update in my task thread. Please check it for the outcome and next steps."
            } else {
                reply
            };
            ("result", content)
        }
        // A guard block goes to the room for visibility without queuing a manager turn.
        _ if status == "blocked" => return Ok(true),
        _ => {
            crate::routes::chat::team_execution::coordination::review(db, owner, id)?;
            return Ok(true);
        }
    };
    let Some(profile) = profile.and_then(|data| serde_json::from_str::<Value>(&data).ok()) else {
        return Ok(true);
    };
    let Some(name) = profile["name"].as_str() else {
        return Ok(true);
    };
    if !with_service(db, |service| {
        service
            .room_members(owner, &room)
            .is_ok_and(|members| members.iter().any(|a| a.id == agent && !a.paused))
    })? {
        return Ok(true);
    }
    let message = crate::db::identifiers::uuidv7().to_string();
    let mut data = json!({"id":message,"roomId":room,"sender":{"kind":"agent","id":agent,"name":name,"avatar":profile["avatar"],"sourceSessionId":thread},
        "content":content,"kind":kind,"recipientIds":[],"parentMessageId":parent,"depth":0,
        "createdAt":chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis,true)});
    if kind == "blocked" {
        data["workSessionId"] = json!(thread);
        data["workThreadId"] = json!(thread);
    }
    db.execute(
        "INSERT INTO team_room_messages(id,room_id,client_key,data) VALUES (?1,?2,?3,?4)
                ON CONFLICT(room_id,client_key) DO NOTHING",
        params![message, room, format!("{id}:{kind}"), data.to_string()],
    )?;
    if kind == "result" {
        crate::routes::chat::team_execution::coordination::review(db, owner, id)?;
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::open_database;
    use std::path::Path;

    fn database() -> Connection {
        let connection = open_database(Path::new(":memory:")).expect("open in-memory database");
        crate::db::migrate_database(&connection).expect("migrate");
        connection
    }

    fn insert_thread(connection: &Connection, id: &str, status: &str, session: Option<&str>) {
        connection
            .execute(
                "insert into agent_threads \
                     (id, title, provider_id, status, provider_session_id, created_at, updated_at) \
                 values (?1, ?1, 'jait', ?2, ?3, 't0', 't0')",
                params![id, status, session],
            )
            .expect("insert thread");
    }

    #[test]
    fn paired_recovery_keeps_provider_session_and_pinned_node() {
        let mut connection = database();
        insert_thread(&connection, "paired", "running", Some("provider-a"));
        connection
            .execute(
                "insert into users (id, username, password_hash, created_at, updated_at) \
                 values ('owner-a', 'owner-a', 'hash', 't0', 't0')",
                [],
            )
            .expect("insert owner");
        let pinned = connection
            .execute(
                "update agent_threads set execution_node_id = 'node-a', user_id = 'owner-a', session_id = 'paired' where id = 'paired'",
                [],
            )
            .expect("pin paired thread");
        assert_eq!(pinned, 1, "pin paired thread rows");
        let owner_after_pin: String = connection
            .query_row(
                "select user_id from agent_threads where id = 'paired'",
                [],
                |row| row.get(0),
            )
            .expect("owner after pin");
        assert_eq!(owner_after_pin, "owner-a");
        let queued = queue_restart_recovery(&mut connection, "t1").expect("queue");
        assert!(queued.contains(&"paired".to_string()));
        let (status, session, recovery_session): (String, Option<String>, Option<String>) =
            connection
                .query_row(
                    "select t.status, t.provider_session_id, r.stale_provider_session_id \
                   from agent_threads t join thread_recovery r on r.thread_id = t.id \
                  where t.id = 'paired'",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .expect("paired recovery row");
        assert_eq!(status, "interrupted");
        assert_eq!(session.as_deref(), Some("provider-a"));
        assert_eq!(recovery_session.as_deref(), Some("provider-a"));
        let owner: String = connection
            .query_row(
                "select user_id from agent_threads where id = 'paired'",
                [],
                |row| row.get(0),
            )
            .expect("owner");
        let candidates = list_restart_candidates(&connection, None).expect("candidates");
        assert!(
            candidates
                .iter()
                .any(|candidate| candidate.thread_id == "paired")
        );
        assert!(
            pending_owned_recovery(&connection, "paired", "someone-else", "paired")
                .expect("ownership")
                .is_none()
        );
        assert_eq!(
            pending_recovery_node(&connection, "paired", &owner)
                .expect("pinned node")
                .as_deref(),
            Some("node-a")
        );
        let entry = pending_owned_recovery(&connection, "paired", &owner, "paired")
            .expect("owned recovery")
            .expect("recovery entry");
        assert_eq!(
            entry.stale_provider_session_id.as_deref(),
            Some("provider-a")
        );
    }

    #[test]
    fn restarted_threads_are_queued_at_most_once() {
        let mut connection = database();
        insert_thread(&connection, "a", "running", Some("sess-a"));
        insert_thread(&connection, "b", "interrupted", None);
        insert_thread(&connection, "c", "completed", Some("sess-c"));
        insert_thread(
            &connection,
            "local-blocked",
            "blocked",
            Some("dead-session"),
        );
        insert_thread(
            &connection,
            "paired-blocked",
            "blocked",
            Some("paired-session"),
        );
        connection
            .execute(
                "UPDATE agent_threads SET execution_node_id='paired' WHERE id='paired-blocked'",
                [],
            )
            .unwrap();
        connection
            .execute(
                "insert into thread_recovery (thread_id, attempts, pending) values ('b', 2, 0)",
                [],
            )
            .expect("seed recovery");

        let queued = queue_restart_recovery(&mut connection, "t1").expect("queue");
        assert_eq!(queued, vec!["a".to_string(), "b".to_string()]);

        let recovery = get_recovery(&connection, "a").expect("read").expect("row");
        assert!(recovery.pending);
        assert_eq!(
            recovery.stale_provider_session_id.as_deref(),
            Some("sess-a")
        );

        // `b` keeps its attempt count and has no session to record.
        let recovery = get_recovery(&connection, "b").expect("read").expect("row");
        assert!(recovery.pending);
        assert_eq!(recovery.attempts, 2);
        assert_eq!(recovery.stale_provider_session_id, None);

        // `c` never had resumable work.
        assert!(get_recovery(&connection, "c").expect("read").is_none());
        for (id, session) in [
            ("local-blocked", None),
            ("paired-blocked", Some("paired-session")),
        ] {
            let blocked = get_thread(&connection, id).unwrap().unwrap();
            assert_eq!(blocked.status, "blocked");
            assert_eq!(blocked.provider_session_id.as_deref(), session);
            assert!(get_recovery(&connection, id).unwrap().is_none());
        }
    }

    #[test]
    fn startup_retires_only_eligible_legacy_paired_blocks() {
        let mut connection = database();
        connection
            .execute_batch(
                r#"INSERT INTO users (id, username, password_hash, created_at, updated_at) VALUES
                    ('owner-a', 'owner-a', 'hash', 't0', 't0'),
                    ('owner-b', 'owner-b', 'hash', 't0', 't0');
                INSERT INTO sessions (id, user_id, status, metadata, created_at, last_active_at) VALUES
                    ('paired-chat', 'owner-a', 'active', '{"chat":{"nodeId":"node-a"}}', 't0', 't0'),
                    ('foreign-chat', 'owner-b', 'active', '{"chat":{"nodeId":"node-a"}}', 't0', 't0'),
                    ('archived-chat', 'owner-a', 'archived', '{"chat":{"nodeId":"node-a"}}', 't0', 't0');
                INSERT INTO team_rooms (id, user_id, root_agent_id, data)
                    VALUES ('room', 'owner-a', 'agent', '{}');
                INSERT INTO team_room_messages (id, room_id, client_key, data) VALUES
                    ('message', 'room', 'key',
                     '{"handoffAuthority":{"runtimeMode":"supervised","consentSessionId":"origin","allowedTools":[]}}'),
                    ('legacy-message', 'room', 'legacy-key', '{"sender":{"kind":"user"}}');
                INSERT INTO team_room_deliveries (id, room_id, message_id, agent_id, session_id, status) VALUES
                    ('scoped', 'room', 'message', 'agent', 'scoped', 'blocked'),
                    ('active', 'room', 'legacy-message', 'agent', 'active-delivery', 'running');"#,
            )
            .unwrap();
        let blocker = "Execution blocked: quota";
        for (id, owner, chat, node) in [
            ("eligible", Some("owner-a"), "paired-chat", "node-a"),
            ("ownerless", None, "paired-chat", "node-a"),
            ("foreign", Some("owner-a"), "foreign-chat", "node-a"),
            ("archived", Some("owner-a"), "archived-chat", "node-a"),
            ("moved", Some("owner-a"), "paired-chat", "node-b"),
            ("gateway-local", Some("owner-a"), "paired-chat", "gateway"),
            ("scoped", Some("owner-a"), "paired-chat", "node-a"),
            ("active-delivery", Some("owner-a"), "paired-chat", "node-a"),
            ("exhausted", Some("owner-a"), "paired-chat", "node-a"),
            ("retired", Some("owner-a"), "paired-chat", "node-a"),
            ("stopped", Some("owner-a"), "paired-chat", "node-a"),
        ] {
            insert_thread(&connection, id, "blocked", Some(&format!("{id}-handle")));
            connection
                .execute(
                    "UPDATE agent_threads SET user_id = ?2, session_id = ?3,
                         execution_node_id = ?4, error = ?5 WHERE id = ?1",
                    params![id, owner, chat, node, blocker],
                )
                .unwrap();
        }
        connection
            .execute_batch(
                "UPDATE agent_threads SET provider_session_id = NULL WHERE id = 'retired';
                 UPDATE agent_threads SET status = 'interrupted', provider_session_id = NULL
                  WHERE id = 'stopped';",
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO thread_recovery (thread_id, attempts, stale_provider_session_id, pending) VALUES
                    ('eligible', 2, 'older-handle', 0),
                    ('retired', 1, 'retired-handle', 1),
                    ('exhausted', ?1, NULL, 0)",
                [MAX_RESTART_ATTEMPTS],
            )
            .unwrap();

        let queued = queue_restart_recovery(&mut connection, "t1").unwrap();
        assert_eq!(queued, ["eligible"]);
        let thread = get_thread(&connection, "eligible").unwrap().unwrap();
        assert_eq!(thread.status, "blocked");
        assert_eq!(thread.provider_session_id, None);
        let error: String = connection
            .query_row(
                "SELECT error FROM agent_threads WHERE id = 'eligible'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(error, blocker);
        let recovery = pending_owned_recovery(&connection, "eligible", "owner-a", "paired-chat")
            .unwrap()
            .unwrap();
        assert_eq!(recovery.attempts, 2);
        assert_eq!(
            recovery.stale_provider_session_id.as_deref(),
            Some("eligible-handle")
        );
        assert_eq!(
            pending_recovery_node(&connection, "eligible", "owner-a")
                .unwrap()
                .as_deref(),
            Some("node-a")
        );
        for id in [
            "ownerless",
            "foreign",
            "archived",
            "moved",
            "scoped",
            "active-delivery",
        ] {
            let thread = get_thread(&connection, id).unwrap().unwrap();
            assert_eq!(thread.provider_session_id, Some(format!("{id}-handle")));
            assert!(get_recovery(&connection, id).unwrap().is_none(), "{id}");
        }
        assert!(
            get_recovery(&connection, "gateway-local")
                .unwrap()
                .is_none()
        );
        assert!(get_recovery(&connection, "stopped").unwrap().is_none());
        let exhausted = get_recovery(&connection, "exhausted").unwrap().unwrap();
        assert_eq!(exhausted.attempts, MAX_RESTART_ATTEMPTS);
        assert!(!exhausted.pending);
        assert_eq!(
            get_thread(&connection, "exhausted")
                .unwrap()
                .unwrap()
                .provider_session_id
                .as_deref(),
            Some("exhausted-handle")
        );
        let retired = get_recovery(&connection, "retired").unwrap().unwrap();
        assert!(retired.pending);
        assert_eq!(retired.attempts, 1);
        assert_eq!(
            retired.stale_provider_session_id.as_deref(),
            Some("retired-handle")
        );

        assert!(
            queue_restart_recovery(&mut connection, "t2")
                .unwrap()
                .is_empty()
        );
        let activity_count: i64 = connection
            .query_row(
                "SELECT count(*) FROM agent_thread_activities WHERE thread_id = 'eligible'
                   AND summary = 'Blocked work queued for automatic continuation'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(activity_count, 1);
    }

    #[test]
    fn claim_is_compare_and_set() {
        let mut connection = database();
        insert_thread(&connection, "a", "running", Some("sess-a"));
        queue_restart_recovery(&mut connection, "t1").expect("queue");

        assert!(claim_recovery(&connection, "a").expect("claim"));
        assert!(!claim_recovery(&connection, "a").expect("second claim"));
        let recovery = get_recovery(&connection, "a").expect("read").expect("row");
        assert_eq!(recovery.attempts, 1);
        assert!(!recovery.pending);
        assert_eq!(list_pending_recovery(&connection).expect("list").len(), 0);
    }

    #[test]
    fn blocked_errors_keep_their_session() {
        let connection = database();
        insert_thread(&connection, "a", "running", Some("sess-a"));
        mark_error(&connection, "a", "Execution blocked: quota", "t2").expect("mark");
        let thread = get_thread(&connection, "a").expect("read").expect("row");
        assert_eq!(thread.status, "blocked");
        assert_eq!(thread.provider_session_id.as_deref(), Some("sess-a"));

        mark_error(&connection, "a", "boom", "t3").expect("mark");
        let thread = get_thread(&connection, "a").expect("read").expect("row");
        assert_eq!(thread.status, "error");
        assert_eq!(thread.provider_session_id, None);
    }
    #[test]
    fn interruption_cancels_only_queued_deliveries_for_the_thread() {
        let connection = database();
        connection
            .execute_batch(
                "insert into users (id, username, password_hash, created_at, updated_at)
                values ('owner', 'owner', 'hash', 't0', 't0');
             insert into team_rooms (id, user_id, root_agent_id, data)
                values ('r', 'owner', 'agent', '{}'), ('foreign', 'other', 'agent', '{}');",
            )
            .unwrap();
        insert_thread(&connection, "a", "running", Some("sess-a"));
        connection
            .execute(
                "update agent_threads set user_id = 'owner' where id = 'a'",
                [],
            )
            .unwrap();
        insert_thread(&connection, "b", "running", Some("sess-b"));
        connection
            .execute(
                "update agent_threads set error = 'previous' where id = 'a'",
                [],
            )
            .unwrap();
        connection
            .execute(
                "insert into thread_recovery (thread_id, pending) values ('a', 1)",
                [],
            )
            .unwrap();
        for (id, session, status) in [
            ("one", "a", "queued"),
            ("two", "a", "running"),
            ("three", "b", "queued"),
        ] {
            connection.execute("insert into team_room_deliveries (id, room_id, message_id, agent_id, session_id, status, error) values (?1, 'r', 'm', 'agent', ?2, ?3, 'old')", params![id, session, status]).unwrap();
        }
        connection.execute(
            "insert into team_room_deliveries (id, room_id, message_id, agent_id, session_id, status, error)
                values ('foreign', 'foreign', 'm', 'agent', 'a', 'queued', 'old')",
            [],
        ).unwrap();
        assert!(!mark_interrupted(&connection, "a", "other", "t1").unwrap());
        assert!(get_recovery(&connection, "a").unwrap().unwrap().pending);
        assert!(mark_interrupted(&connection, "a", "owner", "t1").unwrap());
        assert!(get_recovery(&connection, "a").unwrap().is_none());
        let thread: (String, Option<String>, String) = connection
            .query_row(
                "select status, provider_session_id, error from agent_threads where id = 'a'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(thread, ("interrupted".into(), None, "previous".into()));
        let mut stmt = connection
            .prepare("select id, status, error from team_room_deliveries order by id")
            .unwrap();
        let rows: Vec<(String, String, String)> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .map(|r| r.unwrap())
            .collect();
        assert_eq!(
            rows,
            vec![
                ("foreign".into(), "queued".into(), "old".into()),
                (
                    "one".into(),
                    "cancelled".into(),
                    CANCELLED_DELIVERY_ERROR.into()
                ),
                ("three".into(), "queued".into(), "old".into()),
                ("two".into(), "running".into(), "old".into())
            ]
        );
    }

    #[test]
    fn interruption_rolls_back_on_delivery_failure_and_nests() {
        let connection = database();
        connection
            .execute_batch(
                "insert into users (id, username, password_hash, created_at, updated_at)
                values ('owner', 'owner', 'hash', 't0', 't0');
             insert into team_rooms (id, user_id, root_agent_id, data)
                values ('r', 'owner', 'agent', '{}'), ('foreign', 'other', 'agent', '{}');",
            )
            .unwrap();
        insert_thread(&connection, "a", "running", Some("sess-a"));
        connection
            .execute(
                "update agent_threads set user_id = 'owner' where id = 'a'",
                [],
            )
            .unwrap();
        connection
            .execute(
                "insert into thread_recovery (thread_id, pending) values ('a', 1)",
                [],
            )
            .unwrap();
        connection.execute_batch("create trigger reject_cancel before update on team_room_deliveries begin select raise(abort, 'reject'); end; insert into team_room_deliveries values ('d', 'r', 'm', 'agent', 'a', 'queued', null);").unwrap();
        assert!(mark_interrupted(&connection, "a", "owner", "t1").is_err());
        assert_eq!(
            get_thread(&connection, "a").unwrap().unwrap().status,
            "running"
        );
        assert!(get_recovery(&connection, "a").unwrap().unwrap().pending);
        connection
            .execute_batch("drop trigger reject_cancel; begin")
            .unwrap();
        assert!(mark_interrupted(&connection, "a", "owner", "t2").unwrap());
        connection.execute_batch("rollback").unwrap();
        assert_eq!(
            get_thread(&connection, "a").unwrap().unwrap().status,
            "running"
        );
        assert!(get_recovery(&connection, "a").unwrap().unwrap().pending);
        let status: String = connection
            .query_row(
                "select status from team_room_deliveries where id = 'd'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(status, "queued");
    }
}
