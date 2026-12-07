//! Supervised delivery thread startup for an assigned Todo.
use super::{ChatRoutes, ThreadAction, admit_thread_turn, auth, body, check_thread_halt, response};
use crate::services::{
    agent_control::AgentControlService,
    projects::{ProjectService, local_execution_allowed},
    repo_proposals::{ProposalRecord, RepoProposalService},
    repo_todo_work::{self, WorkAction, WorkRequest, WorkResult},
    repositories::{RepositoryRecord, RepositoryService},
    sessions::{CreateSession, SessionService},
};
use axum::{
    extract::{Path as RoutePath, Request, State},
    response::Response,
};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{path::Path, time::Duration};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct StartRequest {
    revision: i64,
}

fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

fn owned_todo(
    db: &Connection,
    id: &str,
    owner: &str,
) -> rusqlite::Result<Option<(ProposalRecord, RepositoryRecord)>> {
    let Some(todo) = RepoProposalService::new(db)
        .get(id)?
        .filter(|todo| todo.user_id.as_deref() == Some(owner))
    else {
        return Ok(None);
    };
    Ok(RepositoryService::new(db)
        .get(&todo.repo_id)?
        .filter(|repo| repo.user_id.as_deref() == Some(owner))
        .map(|repo| (todo, repo)))
}

fn project_id(
    db: &Connection,
    repo: &RepositoryRecord,
    owner: &str,
) -> rusqlite::Result<Option<String>> {
    Ok(ProjectService::new(db)
        .find_by_root(&repo.local_path, "gateway", Some(owner))?
        .map(|project| project.id))
}

fn can_execute(db: &Connection, repo: &RepositoryRecord, owner: &str) -> rusqlite::Result<bool> {
    let project = project_id(db, repo, owner)?;
    Ok(repo.device_id.as_deref().is_none_or(|id| id == "gateway")
        && local_execution_allowed(db, owner, project.as_deref())?
        && !AgentControlService::new(db, &String::new)
            .get_state(owner)?
            .halted)
}

fn eligible_profile(
    db: &Connection,
    agent: &str,
    owner: &str,
    repo: &str,
) -> rusqlite::Result<Option<Value>> {
    let profile = db
        .query_row(
            "SELECT data FROM persona_agents WHERE id=?1 AND user_id=?2",
            params![agent, owner],
            |row| row.get::<_, String>(0),
        )
        .optional()?;
    Ok(profile
        .and_then(|data| serde_json::from_str::<Value>(&data).ok())
        .filter(|profile| {
            profile["paused"].as_bool() != Some(true)
                && profile["providerId"]
                    .as_str()
                    .is_none_or(|provider| provider == "jait")
                && profile["repositoryIds"]
                    .as_array()
                    .is_none_or(|ids| ids.is_empty() || ids.iter().any(|id| id == repo))
        }))
}

fn thread_state(
    db: &Connection,
    id: &str,
    owner: &str,
) -> rusqlite::Result<Option<(String, bool)>> {
    db.query_row(
        "SELECT status, EXISTS(SELECT 1 FROM agent_thread_activities WHERE thread_id=?1 AND kind='message')
         FROM agent_threads WHERE id=?1 AND user_id=?2",
        params![id, owner], |r| Ok((r.get(0)?, r.get(1)?)),
    ).optional()
}

// Runs in the same transaction that persists the first task message and sets the thread running.
pub(super) fn may_admit(
    db: &Connection,
    todo_id: &str,
    thread: &str,
    owner: &str,
) -> rusqlite::Result<bool> {
    let Some((todo, repo)) = owned_todo(db, todo_id, owner)? else {
        return Ok(false);
    };
    Ok(todo.status == "in_progress"
        && todo.work.is_some_and(|work| {
            work.attempt_id.as_deref() == Some(thread)
                && work.thread_id.as_deref() == Some(thread)
                && work.review_state.is_none()
                && work.leased_at(&now())
        })
        && can_execute(db, &repo, owner)?
        && thread_state(db, thread, owner)?
            .is_some_and(|(status, has_message)| status == "idle" && !has_message))
}

async fn git(cwd: &Path, args: &[&str]) -> Option<String> {
    let mut command = tokio::process::Command::new("git");
    command
        .current_dir(cwd)
        .args([
            "-c",
            if cfg!(windows) {
                "core.hooksPath=NUL"
            } else {
                "core.hooksPath=/dev/null"
            },
        ])
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .kill_on_drop(true);
    for key in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_COMMON_DIR",
        "GIT_INDEX_FILE",
    ] {
        command.env_remove(key);
    }
    let output = tokio::time::timeout(Duration::from_secs(30), command.output())
        .await
        .ok()?
        .ok()?;
    output.status.success().then(|| {
        String::from_utf8_lossy(&output.stdout)
            .trim_end_matches(['\n', '\r'])
            .to_owned()
    })
}

async fn worktree(repo: &RepositoryRecord, attempt: &str) -> Option<(String, String)> {
    let attempt = uuid::Uuid::parse_str(attempt).ok()?.to_string();
    let source = Path::new(&repo.local_path);
    if !source.is_absolute() {
        return None;
    }
    let root = tokio::fs::canonicalize(source).await.ok()?;
    if tokio::fs::canonicalize(git(&root, &["rev-parse", "--show-toplevel"]).await?)
        .await
        .ok()?
        != root
    {
        return None;
    }
    let repo_dir = git(
        &root,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )
    .await?;
    let common = tokio::fs::canonicalize(repo_dir).await.ok()?;
    let branch = format!("jait/todo-{attempt}");
    let target = root.parent()?.join(format!(
        "{}-jait-todo-{attempt}",
        root.file_name()?.to_str()?
    ));
    let target_str = target.to_str()?;
    if tokio::fs::symlink_metadata(&target)
        .await
        .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
    {
        let base = format!("refs/heads/{}^{{commit}}", repo.default_branch);
        let commit = git(&root, &["rev-parse", "--verify", "--end-of-options", &base]).await?;
        let _ = git(
            &root,
            &["worktree", "add", "-b", &branch, target_str, &commit],
        )
        .await;
    }
    if tokio::fs::canonicalize(&target).await.ok()? != target
        || tokio::fs::canonicalize(git(&target, &["rev-parse", "--show-toplevel"]).await?)
            .await
            .ok()?
            != target
        || git(&target, &["symbolic-ref", "HEAD"]).await? != format!("refs/heads/{branch}")
    {
        return None;
    }
    let target_dir = git(
        &target,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )
    .await?;
    if tokio::fs::canonicalize(target_dir).await.ok()? != common {
        return None;
    }
    Some((target_str.to_owned(), branch))
}

fn reserve(
    db: &Connection,
    id: &str,
    owner: &str,
    revision: i64,
) -> rusqlite::Result<Result<(ProposalRecord, RepositoryRecord), u16>> {
    let Some((mut todo, repo)) = owned_todo(db, id, owner)? else {
        return Ok(Err(404));
    };
    let Some(work) = &todo.work else {
        return Ok(Err(409));
    };
    if todo.status == "done"
        || work.review_state.as_deref() == Some("pending")
        || work.revision != revision
        || todo.message.trim().is_empty()
        || todo.message.len() > 19 * 1024
    {
        return Ok(Err(409));
    }
    if !can_execute(db, &repo, owner)? {
        return Ok(Err(403));
    }
    if eligible_profile(db, &work.assignee_id, owner, &repo.id)?.is_none() {
        return Ok(Err(422));
    }
    if !work.leased_at(&now()) {
        todo = match repo_todo_work::transition(
            db,
            id,
            owner,
            WorkRequest {
                revision,
                action: WorkAction::Claim,
            },
        )? {
            WorkResult::Updated(todo) => *todo,
            _ => return Ok(Err(409)),
        };
    }
    Ok(Ok((todo, repo)))
}

struct BoundThread {
    todo: ProposalRecord,
    instructions: Option<String>,
    created: Option<Value>,
    admitted: bool,
}

fn bind(
    db: &Connection,
    id: &str,
    owner: &str,
    attempt: &str,
    repo: RepositoryRecord,
    path: String,
    branch: String,
) -> rusqlite::Result<Option<BoundThread>> {
    let tx = Transaction::new_unchecked(db, TransactionBehavior::Immediate)?;
    let Some((todo, current_repo)) = owned_todo(&tx, id, owner)? else {
        return Ok(None);
    };
    let Some(work) = &todo.work else {
        return Ok(None);
    };
    if repo.id != current_repo.id
        || repo.local_path != current_repo.local_path
        || todo.status != "in_progress"
        || work.attempt_id.as_deref() != Some(attempt)
        || !work.leased_at(&now())
        || work.review_state.is_some()
        || !can_execute(&tx, &current_repo, owner)?
    {
        return Ok(None);
    }
    let Some(profile) = eligible_profile(&tx, &work.assignee_id, owner, &repo.id)? else {
        return Ok(None);
    };
    let model = profile["model"]
        .as_str()
        .filter(|model| !model.trim().is_empty());
    let mut created = None;
    let admitted = if work.thread_id.as_deref() == Some(attempt) {
        let Some((status, has_message)) = thread_state(&tx, attempt, owner)? else {
            return Ok(None);
        };
        if status == "idle" && !has_message {
            tx.execute(
                "UPDATE agent_threads SET provider_id=?2, model=?3 WHERE id=?1",
                params![attempt, "jait", model],
            )?;
            false
        } else {
            true
        }
    } else {
        if work.thread_id.is_some() {
            return Ok(None);
        }
        let title = format!(
            "[{}] {}",
            repo.name,
            todo.message.chars().take(100).collect::<String>()
        );
        let session = SessionService::new(&tx).create(CreateSession {
            user_id: Some(owner.into()),
            project_id: project_id(&tx, &repo, owner)?,
            project_path: Some(path.clone()),
            name: Some(title.clone()),
            metadata: json!({"todoDelivery": {"allowedTools": profile["allowedTools"] }})
                .as_object()
                .cloned(),
        })?;
        tx.execute("INSERT INTO agent_threads (id,user_id,session_id,persona_agent_id,title,provider_id,model,
            runtime_mode,kind,working_directory,branch,pr_base_branch,status,created_at,updated_at)
            VALUES (?1,?2,?3,?4,?5,?6,?7,'supervised','delivery',?8,?9,?10,'idle',?11,?11)",
            params![attempt,owner,session.id,work.assignee_id,title,"jait",model,path,branch,repo.default_branch,now()])?;
        tx.execute(
            "UPDATE repo_todo_work SET thread_id=?2, revision=revision+1 WHERE todo_id=?1",
            params![id, attempt],
        )?;
        created = super::super::threads::select_thread(&tx, attempt)?;
        false
    };
    let todo = RepoProposalService::new(&tx)
        .get(id)?
        .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    tx.commit()?;
    Ok(Some(BoundThread {
        todo,
        instructions: profile["persona"].as_str().map(str::to_owned),
        created,
        admitted,
    }))
}

pub(super) async fn start(
    State(state): State<ChatRoutes>,
    RoutePath(id): RoutePath<String>,
    request: Request,
) -> Response {
    let user = match auth::require_user(&state.auth, request.headers()).await {
        Ok(user) => user,
        Err(error) => return *error,
    };
    if let Err(error) = check_thread_halt(&state, &user.id, ThreadAction::Start).await {
        return *error;
    }
    let selection: StartRequest = match body(&state, request).await {
        Ok(value) => match serde_json::from_value::<StartRequest>(value) {
            Ok(value) => value,
            _ => {
                return response(400, json!({"error":"A Todo revision is required"}));
            }
        },
        Err(error) => return *error,
    };
    let owner = user.id.clone();
    let todo_id = id.clone();
    let revision = selection.revision;
    let todo = state
        .auth
        .with_database(move |db| Ok(reserve(db, &todo_id, &owner, revision)?))
        .await;
    let (todo, repo) = match todo {
        Ok(Ok(result)) => result,
        Ok(Err(404)) => return response(404, json!({"error":"Todo not found"})),
        Ok(Err(403)) => {
            return response(
                403,
                json!({"error":"Assigned execution requires an eligible local repository"}),
            );
        }
        Ok(Err(422)) => {
            return response(
                422,
                json!({"error":"Choose an active Jait agent with access to this repository"}),
            );
        }
        Ok(Err(_)) => return response(409, json!({"error":"Todo work changed or cannot start"})),
        Err(_) => return auth::internal_error(),
    };
    let Some(attempt) = todo.work.as_ref().and_then(|work| work.attempt_id.clone()) else {
        return response(409, json!({"error":"Todo has no active attempt"}));
    };
    if todo
        .work
        .as_ref()
        .and_then(|work| work.thread_id.as_deref())
        == Some(&attempt)
    {
        let owner = user.id.clone();
        let thread = attempt.clone();
        match state
            .auth
            .with_database(move |db| Ok(thread_state(db, &thread, &owner)?))
            .await
        {
            Ok(Some((_, true))) => return response(200, json!({"todo":todo})),
            Ok(Some(_)) => {}
            Ok(None) => {
                return response(
                    409,
                    json!({"error":"Linked thread is missing. Hand off the ticket to start a new attempt"}),
                );
            }
            Err(_) => return auth::internal_error(),
        }
    }
    let Some((path, branch)) = worktree(&repo, &attempt).await else {
        return response(
            409,
            json!({"error":"Could not prepare or verify the Todo worktree"}),
        );
    };
    let lookup = id.clone();
    let thread_id = attempt.clone();
    let owner = user.id.clone();
    let bound = state
        .auth
        .with_database(move |db| Ok(bind(db, &lookup, &owner, &thread_id, repo, path, branch)?))
        .await;
    let BoundThread {
        todo,
        instructions,
        created,
        admitted,
    } = match bound {
        Ok(Some(result)) => result,
        Ok(None) => return response(409, json!({"error":"Todo work changed during startup"})),
        Err(_) => return auth::internal_error(),
    };
    if let (Some(events), Some(thread)) = (&state.user_events, created) {
        events(
            &user.id,
            "thread.created",
            json!({"threadId":attempt,"thread":thread}),
        );
    }
    if !admitted {
        let message = match instructions.filter(|text| !text.trim().is_empty()) {
            Some(instructions) => format!(
                "Assigned agent instructions:\n{}\n\nTicket:\n{}",
                instructions.chars().take(3000).collect::<String>(),
                todo.message
            ),
            None => todo.message.clone(),
        };
        let start = admit_thread_turn(
            state,
            user,
            attempt,
            ThreadAction::Start,
            json!({"message":message,"displayContent":todo.message}),
            None,
            Some(id),
        )
        .await;
        if !start.status().is_success() {
            return start;
        }
    }
    response(200, json!({"todo":todo}))
}
