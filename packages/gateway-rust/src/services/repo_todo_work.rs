//! Repository Todo assignment and leased work attempts. Callers authorize the repository.
use super::{
    repo_proposals::{ProposalPatch, ProposalRecord, RepoProposalService},
    repositories::RepositoryService,
};
use rusqlite::{Connection, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TodoWork {
    pub assignee_id: String,
    pub attempt_id: Option<String>,
    pub lease_expires_at: Option<String>,
    pub thread_id: Option<String>,
    pub review_state: Option<String>,
    pub revision: i64,
}

impl TodoWork {
    pub(crate) fn leased_at(&self, now: &str) -> bool {
        self.lease_expires_at
            .as_deref()
            .is_some_and(|end| end > now)
    }

    pub fn blocks_manual_move(&self, now: chrono::DateTime<chrono::Utc>) -> bool {
        self.leased_at(&now.to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
            || self.review_state.as_deref() == Some("pending")
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkRequest {
    pub revision: i64,
    #[serde(flatten)]
    pub action: WorkAction,
}

#[derive(Debug, Deserialize)]
#[serde(
    tag = "action",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum WorkAction {
    Assign {
        agent_id: String,
    },
    Claim,
    Renew {
        attempt_id: String,
    },
    Handoff {
        attempt_id: String,
        agent_id: String,
    },
    RequestReview {
        attempt_id: String,
        thread_id: String,
    },
    Review {
        approve: bool,
    },
}

#[derive(Debug)]
pub enum WorkResult {
    Updated(Box<ProposalRecord>),
    Conflict,
    MissingTodo,
    MissingAgent,
    MissingThread,
}

fn agent_owned(db: &Connection, agent_id: &str, owner: &str) -> rusqlite::Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM persona_agents WHERE id=?1 AND user_id=?2)",
        params![agent_id, owner],
        |row| row.get(0),
    )
}

pub fn transition(
    db: &Connection,
    todo_id: &str,
    owner: &str,
    request: WorkRequest,
) -> rusqlite::Result<WorkResult> {
    transition_at(db, todo_id, owner, request, chrono::Utc::now())
}

fn transition_at(
    db: &Connection,
    todo_id: &str,
    owner: &str,
    request: WorkRequest,
    now: chrono::DateTime<chrono::Utc>,
) -> rusqlite::Result<WorkResult> {
    let tx = Transaction::new_unchecked(db, TransactionBehavior::Immediate)?;
    let now_text = now.to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let proposals = RepoProposalService::with_time(&tx, &now_text);
    let Some(todo) = proposals
        .get(todo_id)?
        .filter(|todo| todo.user_id.as_deref() == Some(owner))
    else {
        return Ok(WorkResult::MissingTodo);
    };
    let Some(repo) = RepositoryService::new(&tx)
        .get(&todo.repo_id)?
        .filter(|repo| repo.user_id.as_deref() == Some(owner))
    else {
        return Ok(WorkResult::MissingTodo);
    };
    let mut work = todo.work.unwrap_or_default();
    if work.revision != request.revision || todo.status == "done" {
        return Ok(WorkResult::Conflict);
    }
    let leased = work.leased_at(&now_text);
    let pending_review = work.review_state.as_deref() == Some("pending");
    let bound_thread = work
        .thread_id
        .as_deref()
        .filter(|id| work.attempt_id.as_deref() == Some(*id));
    let running = match bound_thread {
        Some(id) => tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM agent_threads WHERE id=?1 AND user_id=?2 AND status='running')",
            params![id, owner], |row| row.get::<_, bool>(0),
        )?,
        None => false,
    };
    let matches_attempt = |id: &str| leased && work.attempt_id.as_deref() == Some(id);
    let lease = || {
        (now + chrono::TimeDelta::minutes(15)).to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
    };
    let status = match request.action {
        WorkAction::Assign { agent_id } if !leased && !pending_review && !running => {
            if !agent_owned(&tx, &agent_id, owner)? {
                return Ok(WorkResult::MissingAgent);
            }
            work = TodoWork {
                assignee_id: agent_id,
                revision: work.revision,
                ..TodoWork::default()
            };
            None
        }
        WorkAction::Claim if work.revision > 0 && !leased && !pending_review => {
            if !agent_owned(&tx, &work.assignee_id, owner)? {
                return Ok(WorkResult::MissingAgent);
            }
            if bound_thread.is_none() || work.review_state.is_some() {
                work.attempt_id = Some(crate::db::identifiers::uuidv7().to_string());
                work.thread_id = None;
                work.review_state = None;
            }
            work.lease_expires_at = Some(lease());
            Some("in_progress")
        }
        WorkAction::Renew { attempt_id } if matches_attempt(&attempt_id) => {
            work.lease_expires_at = Some(lease());
            None
        }
        WorkAction::Handoff {
            attempt_id,
            agent_id,
        } if matches_attempt(&attempt_id) && !running => {
            if !agent_owned(&tx, &agent_id, owner)? {
                return Ok(WorkResult::MissingAgent);
            }
            work.assignee_id = agent_id;
            work.attempt_id = None;
            work.lease_expires_at = None;
            work.thread_id = None;
            Some("open")
        }
        WorkAction::RequestReview {
            attempt_id,
            thread_id,
        } if matches_attempt(&attempt_id) && !running => {
            let thread_owned = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM agent_threads WHERE id=?1 AND user_id=?2
                   AND persona_agent_id=?3 AND (working_directory=?4 OR id=?5)
                   AND (id IS NOT ?5 OR status IN ('completed','error','interrupted')))",
                params![
                    thread_id,
                    owner,
                    work.assignee_id,
                    repo.local_path,
                    bound_thread
                ],
                |row| row.get::<_, bool>(0),
            )?;
            if !thread_owned {
                return Ok(WorkResult::MissingThread);
            }
            work.thread_id = Some(thread_id);
            work.lease_expires_at = None;
            work.review_state = Some("pending".into());
            None
        }
        WorkAction::Review { approve } if pending_review => {
            work.review_state = Some(
                if approve {
                    "approved"
                } else {
                    "changes_requested"
                }
                .into(),
            );
            Some(if approve { "done" } else { "open" })
        }
        _ => return Ok(WorkResult::Conflict),
    };
    work.revision += 1;
    tx.execute(
        "INSERT INTO repo_todo_work(todo_id,assignee_id,attempt_id,lease_expires_at,thread_id,review_state,revision)
         VALUES (?1,?2,?3,?4,?5,?6,?7)
         ON CONFLICT(todo_id) DO UPDATE SET assignee_id=excluded.assignee_id,
           attempt_id=excluded.attempt_id, lease_expires_at=excluded.lease_expires_at,
           thread_id=excluded.thread_id, review_state=excluded.review_state, revision=excluded.revision",
        params![todo_id, work.assignee_id, work.attempt_id, work.lease_expires_at,
            work.thread_id, work.review_state, work.revision],
    )?;
    let todo = proposals
        .update(
            todo_id,
            ProposalPatch {
                status: status.map(str::to_owned),
                ..ProposalPatch::default()
            },
        )?
        .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    tx.commit()?;
    Ok(WorkResult::Updated(Box::new(todo)))
}
