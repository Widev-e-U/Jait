//! Stage an owner-reviewed UTCP manual. The writer must repeat the storage
//! check under its commit lock and supervise cancellation before mounting.
use super::super::{plain_get, read, valid_loader};
use crate::{
    security::{
        consent_executor::{ExecutionOrigin, RuntimeMode, ToolExecutionContext},
        consent_manager::{
            ApprovalScope, ConsentDecision, ConsentHandle, ConsentManager, ConsentRequestPolicy,
            DecisionVia, RequestConsent,
        },
        contracts::Risk,
        tool_permissions::{ConsentLevel, PolicySource},
    },
    services::{sessions::SessionService, users::UserService},
};
use rusqlite::Connection;
use serde_json::{Value, json};
#[cfg(all(test, unix))]
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
#[cfg(test)]
use uuid::Uuid;

const ADD_MANUAL: &str = "utcp.add_manual";

pub(super) struct PendingAdd<'a> {
    dir: &'a Path,
    caller: &'a ToolExecutionContext,
    proposal: Value,
    before: Value,
    consent: ConsentHandle,
}

pub(super) fn begin_add<'a>(
    db: &Connection,
    manager: &ConsentManager,
    dir: &'a Path,
    caller: &'a ToolExecutionContext,
    id: &str,
    url: &str,
) -> Option<PendingAdd<'a>> {
    if !authorized_owner(db, caller) {
        return None;
    }
    let proposal = proposed_row(&caller.user_id, id, url)?;
    let before = snapshot(dir, id, &caller.user_id)?;
    let consent = manager
        .request_owner_consent_once(
            RequestConsent {
                action_id: caller.action_id.clone(),
                tool_name: ADD_MANUAL.into(),
                summary: format!("Add or replace UTCP manual {id}"),
                preview: [
                    ("replace".into(), Value::Bool(!before.is_null())),
                    ("manual".into(), proposal.clone()),
                ]
                .into_iter()
                .collect(),
                risk: Risk::High,
                policy: ConsentRequestPolicy {
                    consent_level: ConsentLevel::Dangerous,
                    description: "Save this exact UTCP manual once.".into(),
                    known_tool: true,
                    source: PolicySource::Profile,
                },
                session_id: caller.session_id.clone(),
                timeout_ms: None,
            },
            caller.user_id.clone(),
        )
        .ok()?;
    Some(PendingAdd {
        dir,
        caller,
        proposal,
        before,
        consent,
    })
}

impl PendingAdd<'_> {
    fn finish(self, db: &Connection) -> Option<Value> {
        let answer = self.consent.outcome()?.ok()?;
        if !approved_once(&answer, &self.consent.id, &self.caller.action_id)
            || !authorized_owner(db, self.caller)
            || snapshot(
                self.dir,
                self.proposal["id"].as_str()?,
                &self.caller.user_id,
            )? != self.before
        {
            return None;
        }
        Some(self.proposal)
    }
}

fn authorized_owner(db: &Connection, caller: &ToolExecutionContext) -> bool {
    if caller.user_id.trim().is_empty()
        || caller.session_id.trim().is_empty()
        || caller.action_id.trim().is_empty()
        || caller.cancellation.is_cancelled()
        || !matches!(
            caller.origin,
            ExecutionOrigin::Agent | ExecutionOrigin::User
        )
        || caller.runtime_mode == RuntimeMode::Supervised
        || !UserService::new(db)
            .is_owner(&caller.user_id)
            .unwrap_or(false)
    {
        return false;
    }
    SessionService::new(db)
        .get(&caller.session_id, Some(&caller.user_id))
        .ok()
        .flatten()
        .is_some_and(|session| {
            session.status.as_deref() == Some("active")
                && session
                    .allows_local_execution(db, &caller.user_id)
                    .unwrap_or(false)
        })
}

fn proposed_row(owner: &str, id: &str, url: &str) -> Option<Value> {
    let proposal = json!({
        "id": id, "name": id, "ownerId": owner, "vaultVariables": {},
        "callTemplate": {
            "name": id, "call_template_type": "http", "http_method": "GET", "url": url,
        },
    });
    (valid_loader(&proposal) && plain_get(&proposal)).then_some(proposal)
}

fn approved_once(answer: &ConsentDecision, request: &str, action: &str) -> bool {
    answer.approved
        && answer.request_id == request
        && answer.action_id == action
        && matches!(answer.decided_via, DecisionVia::Click | DecisionVia::Voice)
        && answer.approval_scope == Some(ApprovalScope::Once)
}

#[cfg(test)]
struct Caller<'a> {
    user: &'a str,
    owner: &'a str,
    session: &'a str,
    origin: &'a str,
}

fn snapshot(dir: &Path, id: &str, owner: &str) -> Option<Value> {
    let doc = read(dir).ok()?.unwrap_or_else(|| json!({"manuals":[]}));
    let mut target = Value::Null;
    for row in doc["manuals"].as_array()? {
        if row["id"].as_str()? == id {
            if !target.is_null() || row["ownerId"] != owner {
                return None;
            }
            target = row.clone();
        }
    }
    Some(target)
}

#[cfg(test)]
fn stage(
    dir: &Path,
    caller: Caller<'_>,
    id: &str,
    url: &str,
    prompt: impl FnOnce(&Value) -> ConsentDecision,
) -> Option<Value> {
    if caller.user != caller.owner || caller.origin != "chat" || caller.session.trim().is_empty() {
        return None;
    }
    let proposal = proposed_row(caller.user, id, url)?;
    let before = snapshot(dir, id, caller.user)?;
    let request = Uuid::new_v4().to_string();
    let action = Uuid::new_v4().to_string();
    let answer = prompt(
        &json!({"requestId":request,"actionId":action,"sessionId":caller.session,
        "toolName":"utcp.add_manual","replace":!before.is_null(),"manual":proposal}),
    );
    if !approved_once(&answer, &request, &action) || snapshot(dir, id, caller.user)? != before {
        return None;
    }
    Some(proposal)
}

#[cfg(test)]
fn caller() -> Caller<'static> {
    Caller {
        user: "owner",
        owner: "owner",
        session: "fixture",
        origin: "chat",
    }
}
#[cfg(test)]
const URL: &str = "http://127.0.0.1:19876/manual";
#[cfg(test)]
fn approve(p: &Value) -> ConsentDecision {
    assert_eq!(p["manual"]["ownerId"], "owner");
    assert_eq!(p["manual"]["callTemplate"]["url"], URL);
    assert_eq!(p["sessionId"], "fixture");
    ConsentDecision {
        request_id: p["requestId"].as_str().unwrap().into(),
        action_id: p["actionId"].as_str().unwrap().into(),
        approved: true,
        decided_at: "2026-01-01T00:00:00Z".into(),
        decided_via: DecisionVia::Click,
        approval_scope: Some(ApprovalScope::Once),
        reason: None,
    }
}
#[cfg(test)]
fn fixture() -> std::path::PathBuf {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../.jait/artifacts/disposable")
        .join(format!("stage-add-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn rejects_stale_owner_before_and_during_consent() {
    let dir = fixture();
    let path = dir.join("utcp-manuals.json");
    let row = stage(&dir, caller(), "manual_0", URL, approve).unwrap();
    assert!(!path.exists());
    assert!(row.get("approvedToolDigest").is_none());
    let mut other = row.clone();
    other["ownerId"] = json!("other");
    let mut edited = row.clone();
    edited["name"] = json!("changed");
    let save = |rows: &Value| {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        options.mode(0o600);
        let file = options.open(&path).unwrap();
        serde_json::to_writer(file, &json!({"manuals": rows})).unwrap();
    };
    for rows in [
        json!([other]),
        json!([row, row]),
        json!([]),
        json!([edited]),
    ] {
        save(&json!([row]));
        let mut prompted = false;
        let result = stage(&dir, caller(), "manual_0", URL, |p| {
            assert_eq!(p["replace"], true);
            let approval = approve(p);
            prompted = true;
            save(&rows);
            approval
        });
        assert!(prompted, "a valid replacement must reach consent");
        assert!(result.is_none());
        assert_eq!(read(&dir).unwrap().unwrap()["manuals"], rows);
    }
    save(&json!([other]));
    assert!(
        stage(&dir, caller(), "manual_0", URL, |_| panic!(
            "foreign target"
        ))
        .is_none()
    );
    save(&json!([row]));
    assert_eq!(
        stage(&dir, caller(), "manual_0", URL, |p| {
            save(&json!([row,{"id":"elsewhere","ownerId":"other"}]));
            approve(p)
        }),
        Some(row)
    );
}

#[test]
fn rejects_unrelated_or_implicit_consent() {
    let dir = fixture();
    for who in [
        Caller {
            user: "other",
            ..caller()
        },
        Caller {
            origin: "scheduler",
            ..caller()
        },
        Caller {
            session: "",
            ..caller()
        },
    ] {
        assert!(
            stage(&dir, who, "manual_0", URL, |_| panic!(
                "unauthorized prompt"
            ))
            .is_none()
        );
    }
    let edits: [fn(&mut ConsentDecision); 6] = [
        |d| d.approved = false,
        |d| d.request_id.clear(),
        |d| d.action_id.clear(),
        |d| d.decided_via = DecisionVia::Auto,
        |d| d.decided_via = DecisionVia::Timeout,
        |d| d.approval_scope = Some(ApprovalScope::Forever),
    ];
    for edit in edits {
        let mut prompted = false;
        let result = stage(&dir, caller(), "manual_0", URL, |p| {
            let mut answer = approve(p);
            prompted = true;
            edit(&mut answer);
            answer
        });
        assert!(prompted, "a valid new manual must reach consent");
        assert!(result.is_none());
    }
    assert!(!dir.join("utcp-manuals.json").exists());
}

#[cfg(test)]
mod owner_consent {
    use super::*;
    use crate::{
        security::{
            consent_manager::{ApproveForeverOutcome, ConsentManagerOptions, SqliteConsentStore},
            control_access::{
                SqliteConsentOwnership, claim_owned_consent_batch, claim_owned_consent_with_scope,
                owns_sqlite_consent_session,
            },
        },
        services::sessions::CreateSession,
    };
    use std::{
        sync::{Arc, Mutex},
        time::Duration,
    };

    const EARLIER: &str = "2026-01-01T00:00:00Z";
    const LATER: &str = "2026-01-02T00:00:00Z";

    fn database() -> Connection {
        let db = Connection::open_in_memory().unwrap();
        crate::db::migrate_database(&db).unwrap();
        db
    }

    fn owner_chat(db: &Connection, dir: &Path) -> (ToolExecutionContext, String) {
        let owner = UserService::with_time(db, EARLIER)
            .create_user_with_hash("owner", "fixture")
            .unwrap()
            .id;
        let other = UserService::with_time(db, LATER)
            .create_user_with_hash("other", "fixture")
            .unwrap()
            .id;
        let chat = SessionService::new(db)
            .create(CreateSession {
                user_id: Some(owner.clone()),
                ..Default::default()
            })
            .unwrap();
        let context = ToolExecutionContext {
            user_id: owner,
            session_id: chat.id,
            action_id: "one-add".into(),
            project_root: dir.to_owned(),
            origin: ExecutionOrigin::Agent,
            runtime_mode: RuntimeMode::Guarded,
            cancellation: Default::default(),
            on_output: None,
            on_nested_event: None,
        };
        (context, other)
    }

    fn decide(
        db: &Connection,
        manager: &ConsentManager,
        user: &str,
        request: &str,
        approved: bool,
        scope: Option<ApprovalScope>,
    ) -> bool {
        claim_owned_consent_with_scope(
            &SqliteConsentOwnership {
                db,
                allow_workflows: false,
            },
            manager,
            user,
            request,
            approved,
            None,
            scope,
        )
        .unwrap()
        .is_some_and(|claim| {
            claim.finalize().unwrap();
            true
        })
    }

    #[tokio::test]
    async fn utcp_add_requires_an_individual_decision_by_the_original_owner() {
        let dir = fixture();
        let db_path = dir.join("consent.sqlite");
        let db = Connection::open(&db_path).unwrap();
        crate::db::migrate_database(&db).unwrap();
        let (caller, other) = owner_chat(&db, &dir);
        let manager = ConsentManager::new(ConsentManagerOptions {
            store: Some(Arc::new(SqliteConsentStore {
                db: Arc::new(Mutex::new(Connection::open(&db_path).unwrap())),
            })),
            ..Default::default()
        });
        assert!(
            manager
                .save_tool_approval(&caller.user_id, ADD_MANUAL)
                .unwrap()
        );
        manager
            .enable_approve_all_for_session(&caller.session_id)
            .unwrap();
        let pending = begin_add(&db, &manager, &dir, &caller, "manual_0", URL).unwrap();
        let id = pending.consent.id.clone();
        let request = manager.get_request(&id).unwrap().snapshot();
        assert_eq!(request.tool_name, ADD_MANUAL);
        assert_eq!(request.session_id, caller.session_id);
        assert_eq!(request.action_id, caller.action_id);
        assert_eq!(request.preview["replace"], false);
        assert_eq!(
            request.preview["manual"],
            proposed_row(&caller.user_id, "manual_0", URL).unwrap()
        );
        assert_eq!(request.individual_approval, Some(true));
        assert_eq!(request.can_approve_forever, None);
        assert_eq!(
            manager.approve_forever(&id, &caller.user_id, None).unwrap(),
            ApproveForeverOutcome::Unavailable
        );

        assert!(
            claim_owned_consent_batch(
                &SqliteConsentOwnership {
                    db: &db,
                    allow_workflows: false
                },
                &manager,
                &caller.user_id,
                &caller.session_id,
                10,
                None,
            )
            .unwrap()
            .unwrap()
            .is_empty()
        );
        let once = Some(ApprovalScope::Once);
        assert!(
            !manager
                .approve_with_scope(&id, Some(DecisionVia::Auto), None, once)
                .unwrap()
        );
        assert!(
            !manager
                .approve_with_scope(&id, Some(DecisionVia::Click), None, once)
                .unwrap()
        );
        assert!(!decide(&db, &manager, &caller.user_id, &id, true, None));
        assert!(!decide(
            &db,
            &manager,
            &caller.user_id,
            &id,
            true,
            Some(ApprovalScope::Forever)
        ));

        let change_chat_owner = |user: &str| {
            db.execute(
                "UPDATE sessions SET user_id=?1 WHERE id=?2",
                [user, &caller.session_id],
            )
            .unwrap();
        };
        change_chat_owner(&other);
        assert!(owns_sqlite_consent_session(&db, &caller.session_id, &other, false).unwrap());
        assert!(!decide(&db, &manager, &other, &id, true, once));
        assert!(!decide(&db, &manager, &caller.user_id, &id, true, once));
        assert!(pending.consent.outcome().is_none());

        change_chat_owner(&caller.user_id);
        assert!(decide(&db, &manager, &caller.user_id, &id, true, once));
        assert_eq!(pending.finish(&db), Some(request.preview["manual"].clone()));

        let next = begin_add(&db, &manager, &dir, &caller, "manual_1", URL).unwrap();
        assert_ne!(next.consent.id, id);
        assert!(!decide(&db, &manager, &caller.user_id, &id, true, once));
        assert!(next.consent.outcome().is_none());
        assert!(decide(
            &db,
            &manager,
            &caller.user_id,
            &next.consent.id,
            false,
            None
        ));
        assert_eq!(next.finish(&db), None);
        assert_eq!(manager.pending_count(), 0);
        assert!(!dir.join("utcp-manuals.json").exists());
    }

    #[tokio::test]
    async fn utcp_add_checks_chat_and_storage_at_staging() {
        let dir = fixture();
        let db = database();
        let (caller, other) = owner_chat(&db, &dir);
        let manager = ConsentManager::default();
        for denied in [
            ToolExecutionContext {
                user_id: other.clone(),
                ..caller.clone()
            },
            ToolExecutionContext {
                session_id: "missing".into(),
                ..caller.clone()
            },
            ToolExecutionContext {
                origin: ExecutionOrigin::Scheduler,
                ..caller.clone()
            },
            ToolExecutionContext {
                origin: ExecutionOrigin::Workflow,
                ..caller.clone()
            },
            ToolExecutionContext {
                origin: ExecutionOrigin::McpAccount,
                ..caller.clone()
            },
            ToolExecutionContext {
                runtime_mode: RuntimeMode::Supervised,
                ..caller.clone()
            },
        ] {
            assert!(begin_add(&db, &manager, &dir, &denied, "manual_0", URL).is_none());
        }
        assert_eq!(manager.pending_count(), 0);

        let pending = begin_add(&db, &manager, &dir, &caller, "manual_0", URL).unwrap();
        let once = Some(ApprovalScope::Once);
        assert!(decide(
            &db,
            &manager,
            &caller.user_id,
            &pending.consent.id,
            true,
            once
        ));
        db.execute(
            "UPDATE sessions SET status='archived' WHERE id=?1",
            [&caller.session_id],
        )
        .unwrap();
        assert_eq!(pending.finish(&db), None);
        assert!(!dir.join("utcp-manuals.json").exists());
        db.execute(
            "UPDATE sessions SET status='active' WHERE id=?1",
            [&caller.session_id],
        )
        .unwrap();

        let pending = begin_add(&db, &manager, &dir, &caller, "manual_0", URL).unwrap();
        assert!(decide(
            &db,
            &manager,
            &caller.user_id,
            &pending.consent.id,
            true,
            once
        ));
        let path = dir.join("utcp-manuals.json");
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        options.mode(0o600);
        let file = options.open(&path).unwrap();
        let saved = json!({"manuals": [proposed_row(&other, "manual_0", URL).unwrap()]});
        serde_json::to_writer(file, &saved).unwrap();
        assert_eq!(pending.finish(&db), None);
        assert_eq!(read(&dir).unwrap(), Some(saved));
    }

    #[tokio::test]
    async fn utcp_add_rejects_an_expired_individual_request() {
        let dir = fixture();
        let db = database();
        let (caller, _) = owner_chat(&db, &dir);
        let manager = ConsentManager::new(ConsentManagerOptions {
            default_timeout_ms: 10.0,
            ..Default::default()
        });
        let mut pending = begin_add(&db, &manager, &dir, &caller, "manual_0", URL).unwrap();
        let decision = tokio::time::timeout(Duration::from_secs(3), pending.consent.wait())
            .await
            .unwrap()
            .unwrap();
        assert!(!decision.approved);
        assert_eq!(decision.decided_via, DecisionVia::Timeout);
        assert!(!decide(
            &db,
            &manager,
            &caller.user_id,
            &pending.consent.id,
            true,
            Some(ApprovalScope::Once)
        ));
        assert_eq!(pending.finish(&db), None);
        assert_eq!(manager.pending_count(), 0);
        assert!(!dir.join("utcp-manuals.json").exists());
    }
}
