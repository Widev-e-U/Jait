//! Stage an owner-reviewed UTCP manual and guard the scoped commit candidate.
#[cfg(test)]
use super::super::read;
use super::super::{plain_get, read_scoped, valid_loader};
use crate::{
    security::{
        consent_executor::{ExecutionOrigin, RuntimeMode, ToolExecutionContext},
        consent_manager::{
            ApprovalScope, ConsentDecision, ConsentHandle, ConsentManager, ConsentRequestPolicy,
            DecisionVia, RequestConsent,
        },
        contracts::Risk,
        scoped_file::ScopedFileRoot,
        tool_permissions::{ConsentLevel, PolicySource},
    },
    services::{sessions::SessionService, users::UserService},
};
use rusqlite::Connection;
use serde_json::{Value, json};
#[cfg(all(test, unix))]
use std::os::unix::fs::OpenOptionsExt;
use std::{
    path::Path,
    sync::{Arc, Mutex as StdMutex, Weak},
};
use tokio::sync::{Mutex, OwnedMutexGuard};
#[cfg(test)]
use uuid::Uuid;

const ADD_MANUAL: &str = "utcp.add_manual";

struct CommitDocument {
    scope: ScopedFileRoot,
    lock: Arc<Mutex<()>>,
}

impl CommitDocument {
    fn open(dir: &Path) -> Option<Arc<Self>> {
        static DOCUMENTS: StdMutex<Vec<Weak<CommitDocument>>> = StdMutex::new(Vec::new());
        let scope = ScopedFileRoot::open(dir).ok()?;
        let mut documents = DOCUMENTS.lock().ok()?;
        documents.retain(|document| document.strong_count() > 0);
        for document in documents.iter().filter_map(Weak::upgrade) {
            if scope.same_directory(&document.scope).ok()? {
                return Some(document);
            }
        }
        let document = Arc::new(Self {
            scope,
            lock: Arc::new(Mutex::new(())),
        });
        documents.push(Arc::downgrade(&document));
        Some(document)
    }
}

pub(super) struct PendingAdd<'a> {
    dir: &'a Path,
    document: Arc<CommitDocument>,
    caller: &'a ToolExecutionContext,
    proposal: Value,
    before: Value,
    consent: ConsentHandle,
    manager: ConsentManager,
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
    let document = CommitDocument::open(dir)?;
    let before = snapshot(&document.scope, id, &caller.user_id)?;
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
        document,
        caller,
        proposal,
        before,
        consent,
        manager: manager.clone(),
    })
}

impl<'a> PendingAdd<'a> {
    async fn wait(mut self) -> Option<Self> {
        let decision = tokio::select! {
            biased;
            _ = self.caller.cancellation.wait_cancelled() => return None,
            decision = self.consent.wait() => decision,
        };
        decision.ok()?;
        Some(self)
    }

    async fn lock_for_commit(self) -> Option<LockedAdd<'a>> {
        let answer = self.consent.outcome()?.ok()?;
        if !approved_once(&answer, &self.consent.id, &self.caller.action_id) {
            return None;
        }
        let guard = tokio::select! {
            biased;
            _ = self.caller.cancellation.wait_cancelled() => return None,
            guard = self.document.lock.clone().lock_owned() => guard,
        };
        Some(LockedAdd { stage: self, guard })
    }

    #[cfg(test)]
    async fn finish(self, db: &Connection) -> Option<Value> {
        let candidate = self.lock_for_commit().await?.validate(db)?;
        Some(candidate.stage.proposal.clone())
    }
}

struct LockedAdd<'a> {
    stage: PendingAdd<'a>,
    guard: OwnedMutexGuard<()>,
}

struct CommitCandidate<'a> {
    stage: PendingAdd<'a>,
    _guard: OwnedMutexGuard<()>,
}

impl<'a> LockedAdd<'a> {
    fn validate(self, db: &Connection) -> Option<CommitCandidate<'a>> {
        let stage = &self.stage;
        if !authorized_owner(db, stage.caller)
            || !stage
                .document
                .scope
                .same_directory(&ScopedFileRoot::open(stage.dir).ok()?)
                .ok()?
            || snapshot(
                &stage.document.scope,
                stage.proposal["id"].as_str()?,
                &stage.caller.user_id,
            )? != stage.before
            || stage.caller.cancellation.is_cancelled()
        {
            return None;
        }
        Some(CommitCandidate {
            stage: self.stage,
            _guard: self.guard,
        })
    }
}

impl Drop for PendingAdd<'_> {
    fn drop(&mut self) {
        let Some(claim) = self.manager.claim_cancelled(&self.consent.id) else {
            return;
        };
        let manager = self.manager.clone();
        tokio::task::spawn_blocking(move || {
            let _ = manager.finalize_cancelled(claim);
        });
    }
}

fn authorized_owner(db: &Connection, caller: &ToolExecutionContext) -> bool {
    if caller.user_id.trim().is_empty()
        || caller.session_id.trim().is_empty()
        // Workers have active, owner-scoped session rows but cannot host an approval.
        || caller.session_id.starts_with("thread-run-")
        || caller.action_id.trim().is_empty()
        || caller.cancellation.is_cancelled()
        || !matches!(
            caller.origin,
            ExecutionOrigin::Agent | ExecutionOrigin::User
        )
        || caller.runtime_mode == RuntimeMode::Supervised
    {
        return false;
    }

    // The document lock cannot refresh a caller's SQLite snapshot. Even in
    // autocommit mode an unfinished SELECT can still see the previous owner.
    if !db.is_autocommit()
        || !matches!(
            db.transaction_state::<&str>(None),
            Ok(rusqlite::TransactionState::None)
        )
    {
        return false;
    }
    let Ok(view) = db.unchecked_transaction() else {
        return false;
    };
    let eligible = UserService::new(&view)
        .is_owner(&caller.user_id)
        .unwrap_or(false)
        && SessionService::new(&view)
            .get(&caller.session_id, Some(&caller.user_id))
            .ok()
            .flatten()
            .is_some_and(|session| {
                session.status.as_deref() == Some("active")
                    // A later duplicate key must not hide an earlier remote location.
                    && session.metadata.as_deref().is_none_or(|raw| {
                        super::super::config_json::parse(raw.as_bytes()).is_ok()
                    })
                    && session
                        .allows_local_execution(&view, &caller.user_id)
                        .unwrap_or(false)
            });
    view.commit().is_ok() && eligible && !caller.cancellation.is_cancelled()
}

fn proposed_row(owner: &str, id: &str, url: &str) -> Option<Value> {
    // The reference tool truncates IDs at 64. Never ask to replace a shared prefix.
    // valid_loader admits only ASCII identifiers, so bytes and characters agree.
    const MAX_ID_BYTES: usize = 64;
    if id.len() > MAX_ID_BYTES {
        return None;
    }
    // Reject ambiguous characters before parsing or showing the address for approval.
    static AMBIGUOUS: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"[\s\p{Cc}\p{Cf}\\]").unwrap());
    if url.len() > super::super::MAX_URL_BYTES || AMBIGUOUS.is_match(url) {
        return None;
    }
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

// A plain replacement cannot show or preserve extensions to UtcpManualConfig.
// Approval metadata is recognized here, but never copied into the new proposal.
fn known_manual_field(key: &str) -> bool {
    matches!(
        key,
        "id" | "name"
            | "ownerId"
            | "callTemplate"
            | "vaultVariables"
            | "applyApiKeyToTools"
            | "allowPrivateNetwork"
            | "enabled"
            | "approvedToolDigest"
    )
}

fn snapshot(scope: &ScopedFileRoot, id: &str, owner: &str) -> Option<Value> {
    let doc = read_scoped(scope)
        .ok()?
        .unwrap_or_else(|| json!({"manuals":[]}));
    let mut target = Value::Null;
    for row in doc["manuals"].as_array()? {
        if row["id"].as_str()? == id {
            if !target.is_null() || row["ownerId"] != owner {
                return None;
            }
            // A plain replacement must not reactivate a manual or discard saved
            // discovery data, vault bindings or custom request settings.
            // The plain proposal uses the ID as its display name.
            if row["name"] != id
                || !row.as_object()?.keys().all(|key| known_manual_field(key))
                || !valid_loader(row)
                || !plain_get(row)
                || row.get("applyApiKeyToTools").is_some_and(|v| v != false)
                || row.get("allowPrivateNetwork").is_some_and(|v| v != false)
            {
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
    let scope = ScopedFileRoot::open(dir).ok()?;
    let before = snapshot(&scope, id, caller.user)?;
    let request = Uuid::new_v4().to_string();
    let action = Uuid::new_v4().to_string();
    let answer = prompt(
        &json!({"requestId":request,"actionId":action,"sessionId":caller.session,
        "toolName":"utcp.add_manual","replace":!before.is_null(),"manual":proposal}),
    );
    if !approved_once(&answer, &request, &action) || snapshot(&scope, id, caller.user)? != before {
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
        assert_eq!(
            pending.finish(&db).await,
            Some(request.preview["manual"].clone())
        );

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
        assert_eq!(next.finish(&db).await, None);
        assert_eq!(manager.pending_count(), 0);
        assert!(!dir.join("utcp-manuals.json").exists());
    }

    #[tokio::test]
    async fn utcp_add_rejects_long_ids_without_prompting_for_the_shared_prefix() {
        let dir = fixture();
        let db = database();
        let (caller, other) = owner_chat(&db, &dir);
        let manager = ConsentManager::default();
        let (_, mut events) = manager.try_subscribe_pending_changes().unwrap();
        let id = "b".repeat(64);
        let original = proposed_row(&caller.user_id, &id, URL).unwrap();
        let saved = save_fixture(&dir, vec![original]);
        let path = dir.join("utcp-manuals.json");
        let replacement = "http://127.0.0.1:19876/replacement";

        for longer in [format!("{id}a"), format!("{id}b")] {
            assert!(begin_add(&db, &manager, &dir, &caller, &longer, replacement).is_none());
            assert_eq!(manager.pending_count(), 0);
        }
        assert!(matches!(
            events.try_recv(),
            Err(tokio::sync::broadcast::error::TryRecvError::Empty)
        ));
        assert_eq!(std::fs::read(&path).unwrap(), saved);

        let pending = begin_add(&db, &manager, &dir, &caller, &id, replacement).unwrap();
        let req = &pending.consent.id;
        let request = manager.get_request(req).unwrap().snapshot();
        let manual = &request.preview["manual"];
        assert_eq!(request.preview["replace"], true);
        assert_eq!(request.individual_approval, Some(true));
        assert_eq!(manual["ownerId"], caller.user_id);
        assert_eq!(manual["id"], id);
        assert_eq!(manual["name"], id);
        assert_eq!(manual["callTemplate"]["name"], id);
        assert_eq!(manual["callTemplate"]["url"], replacement);
        let once = Some(ApprovalScope::Once);
        assert!(!decide(&db, &manager, &other, req, true, once));
        assert!(decide(&db, &manager, &caller.user_id, req, true, once));
        assert!(!decide(&db, &manager, &caller.user_id, req, true, once));
        assert_eq!(pending.finish(&db).await.as_ref(), Some(manual));
        assert_eq!(manager.pending_count(), 0);
        assert_eq!(std::fs::read(&path).unwrap(), saved);
    }

    #[tokio::test]
    async fn utcp_add_rejects_ambiguous_addresses_before_requesting_consent() {
        let dir = fixture();
        let db = database();
        let (caller, _) = owner_chat(&db, &dir);
        let manager = ConsentManager::default();
        let (_, mut events) = manager.try_subscribe_pending_changes().unwrap();
        for address in [
            "http://127.0.0.1:19876/a b",
            "http://127.0.0.1:19876/a\\b",
            " http://127.0.0.1:19876/manual",
            "http://127.0.0.1:19876/manual ",
            "http://127.0.0.1:19876/a\tb",
            "http://127.0.0.1:19876/a\u{1f}b",
            "http://127.0.0.1:19876/a\u{202e}b",
            "http://127.0.0.1:19876/a\u{200b}b",
            "http://127.0.0.1:19876/a\u{a0}b",
            "http://127.0.0.1:19876/a\u{2028}b",
        ] {
            assert!(
                begin_add(&db, &manager, &dir, &caller, "target", address).is_none(),
                "unexpected consent for {address:?}"
            );
            assert_eq!(manager.pending_count(), 0);
        }
        assert!(matches!(
            events.try_recv(),
            Err(tokio::sync::broadcast::error::TryRecvError::Empty)
        ));
        for address in [URL, "http://127.0.0.1:19876/a%20b"] {
            let pending = begin_add(&db, &manager, &dir, &caller, "target", address).unwrap();
            let id = &pending.consent.id;
            let request = manager.get_request(id).unwrap().snapshot();
            assert_eq!(request.preview["manual"]["callTemplate"]["url"], address);
            assert_eq!(request.individual_approval, Some(true));
            let once = Some(ApprovalScope::Once);
            assert!(decide(&db, &manager, &caller.user_id, id, true, once));
            assert!(!decide(&db, &manager, &caller.user_id, id, true, once));
            assert_eq!(
                pending.finish(&db).await,
                Some(request.preview["manual"].clone())
            );
            assert_eq!(manager.pending_count(), 0);
        }
        assert!(!dir.join("utcp-manuals.json").exists());
    }

    #[tokio::test]
    async fn utcp_add_requires_a_chat_even_for_an_active_owner_worker() {
        let dir = fixture();
        let db = database();
        let (caller, _) = owner_chat(&db, &dir);
        let worker = SessionService::new(&db)
            .create_thread_execution(
                CreateSession {
                    user_id: Some(caller.user_id.clone()),
                    ..Default::default()
                },
                Some("full-access"),
            )
            .unwrap();
        assert_eq!(worker.status.as_deref(), Some("active"));
        assert!(worker.allows_local_execution(&db, &caller.user_id).unwrap());
        assert!(owns_sqlite_consent_session(&db, &worker.id, &caller.user_id, false).unwrap());
        let manager = ConsentManager::default();
        let (_, mut events) = manager.try_subscribe_pending_changes().unwrap();
        let original = proposed_row(&caller.user_id, "target", URL).unwrap();
        let saved = save_fixture(&dir, vec![original]);
        let replacement = "http://127.0.0.1:19876/replacement";

        for origin in [ExecutionOrigin::Agent, ExecutionOrigin::User] {
            for runtime_mode in [RuntimeMode::Guarded, RuntimeMode::FullAccess] {
                let context = ToolExecutionContext {
                    session_id: worker.id.clone(),
                    origin,
                    runtime_mode,
                    ..caller.clone()
                };
                assert!(begin_add(&db, &manager, &dir, &context, "target", replacement).is_none());
            }
        }
        assert_eq!(manager.pending_count(), 0);
        assert!(matches!(
            events.try_recv(),
            Err(tokio::sync::broadcast::error::TryRecvError::Empty)
        ));
        assert_eq!(std::fs::read(dir.join("utcp-manuals.json")).unwrap(), saved);

        let pending = begin_add(&db, &manager, &dir, &caller, "target", replacement).unwrap();
        let id = &pending.consent.id;
        let request = manager.get_request(id).unwrap().snapshot();
        assert_eq!(request.session_id, caller.session_id);
        assert_eq!(request.preview["replace"], true);
        assert_eq!(
            request.preview["manual"]["callTemplate"]["url"],
            replacement
        );
        assert_eq!(request.individual_approval, Some(true));
        let once = Some(ApprovalScope::Once);
        assert!(decide(&db, &manager, &caller.user_id, id, true, once));
        assert!(!decide(&db, &manager, &caller.user_id, id, true, once));
        assert_eq!(
            pending.finish(&db).await,
            Some(request.preview["manual"].clone())
        );
        assert_eq!(manager.pending_count(), 0);
        assert_eq!(std::fs::read(dir.join("utcp-manuals.json")).unwrap(), saved);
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
        assert_eq!(pending.finish(&db).await, None);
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
        assert_eq!(pending.finish(&db).await, None);
        assert_eq!(read(&dir).unwrap(), Some(saved));
    }

    #[tokio::test]
    async fn utcp_add_cancellation_clears_the_stage_without_saving() {
        use crate::security::consent_manager::{ConsentQueueEvent, ReconciledConsent};

        let dir = fixture();
        let db = database();
        let (caller, _) = owner_chat(&db, &dir);
        let manager = ConsentManager::default();
        let context = |action_id: &str| ToolExecutionContext {
            action_id: action_id.into(),
            cancellation: Default::default(),
            ..caller.clone()
        };
        let path = dir.join("utcp-manuals.json");
        let saved = json!({"manuals": [proposed_row(&caller.user_id, "existing", URL).unwrap()]});
        let original = serde_json::to_vec_pretty(&saved).unwrap();
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        options.mode(0o600);
        std::io::Write::write_all(&mut options.open(&path).unwrap(), &original).unwrap();

        let before = context("cancel-before");
        before.cancellation.cancel();
        assert!(begin_add(&db, &manager, &dir, &before, "manual_0", URL).is_none());
        assert_eq!(manager.pending_count(), 0);

        let during = context("cancel-during");
        let active = context("keep-active");
        let pending = begin_add(&db, &manager, &dir, &during, "manual_0", URL).unwrap();
        let control = begin_add(&db, &manager, &dir, &active, "manual_1", URL).unwrap();
        let pending_id = pending.consent.id.clone();
        let (_, mut changes) = manager.try_subscribe_pending_changes().unwrap();
        let mut waiting = std::pin::pin!(pending.wait());
        // Poll the wait once while the request is still open, without a timing dependency.
        tokio::select! {
            biased;
            _ = &mut waiting => panic!("a pending request settled before cancellation"),
            _ = std::future::ready(()) => {}
        }
        during.cancellation.cancel();
        let deadline = Duration::from_secs(3);
        assert!(
            tokio::time::timeout(deadline, waiting)
                .await
                .unwrap()
                .is_none()
        );
        assert_eq!(manager.pending_count(), 1);
        assert!(manager.get_request(&control.consent.id).is_some());
        let once = Some(ApprovalScope::Once);
        assert!(!decide(
            &db,
            &manager,
            &caller.user_id,
            &pending_id,
            true,
            once
        ));

        let ConsentQueueEvent::Resolved {
            session_id,
            decision,
        } = tokio::time::timeout(deadline, changes.recv())
            .await
            .unwrap()
            .unwrap()
        else {
            panic!("cancellation did not resolve the waiting request");
        };
        assert_eq!(session_id, caller.session_id);
        assert_eq!(decision.request_id, pending_id);
        assert_eq!(decision.action_id, during.action_id);
        assert!(!decision.approved);
        assert_eq!(decision.reason.as_deref(), Some("Cancelled"));
        assert!(matches!(
            tokio::time::timeout(deadline, changes.recv())
                .await
                .unwrap()
                .unwrap(),
            ConsentQueueEvent::FinalizationComplete
        ));

        let after = context("cancel-after");
        let approved = begin_add(&db, &manager, &dir, &after, "manual_0", URL).unwrap();
        let approved_id = approved.consent.id.clone();
        assert!(decide(
            &db,
            &manager,
            &caller.user_id,
            &approved_id,
            true,
            once
        ));
        let settled = tokio::time::timeout(deadline, approved.wait())
            .await
            .unwrap()
            .unwrap();
        after.cancellation.cancel();
        assert_eq!(settled.finish(&db).await, None);
        let decisions = manager.reconcile_observed(&[approved_id]).unwrap();
        assert!(matches!(
            decisions.as_slice(),
            [ReconciledConsent::Resolved { decision, .. }] if decision.approved
        ));

        assert!(decide(
            &db,
            &manager,
            &caller.user_id,
            &control.consent.id,
            true,
            once
        ));
        assert_eq!(
            tokio::time::timeout(deadline, control.wait())
                .await
                .unwrap()
                .unwrap()
                .finish(&db)
                .await,
            proposed_row(&caller.user_id, "manual_1", URL)
        );
        assert_eq!(manager.pending_count(), 0);
        assert_eq!(std::fs::read(path).unwrap(), original);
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
        assert_eq!(pending.finish(&db).await, None);
        assert_eq!(manager.pending_count(), 0);
        assert!(!dir.join("utcp-manuals.json").exists());
    }

    fn save_fixture(dir: &Path, rows: Vec<Value>) -> Vec<u8> {
        let bytes = serde_json::to_vec_pretty(&json!({"manuals": rows})).unwrap();
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        options.mode(0o600);
        let mut file = options.open(dir.join("utcp-manuals.json")).unwrap();
        std::io::Write::write_all(&mut file, &bytes).unwrap();
        bytes
    }

    #[tokio::test]
    async fn utcp_add_preserves_unrelated_extensions_without_reusing_a_saved_approval() {
        let dir = fixture();
        let db = database();
        let (caller, other) = owner_chat(&db, &dir);
        let manager = ConsentManager::default();
        let mut target = proposed_row(&caller.user_id, "target", URL).unwrap();
        target["approvedToolDigest"] = json!("c".repeat(64));
        let mut neighbor = proposed_row(&other, "other_manual", URL).unwrap();
        neighbor["extension"] = json!({"preserve":true});
        let saved = save_fixture(&dir, vec![target, neighbor]);
        let replacement = "http://127.0.0.1:19876/replacement";
        let pending = begin_add(&db, &manager, &dir, &caller, "target", replacement).unwrap();
        let id = &pending.consent.id;
        let request = manager.get_request(id).unwrap().snapshot();
        let expected = proposed_row(&caller.user_id, "target", replacement).unwrap();
        assert_eq!(request.preview["replace"], true);
        assert_eq!(request.preview["manual"], expected);
        assert!(expected.get("approvedToolDigest").is_none());
        let once = Some(ApprovalScope::Once);
        assert!(decide(&db, &manager, &caller.user_id, id, true, once));
        assert!(!decide(&db, &manager, &caller.user_id, id, true, once));
        assert_eq!(pending.finish(&db).await, Some(expected));
        assert_eq!(manager.pending_count(), 0);
        assert_eq!(std::fs::read(dir.join("utcp-manuals.json")).unwrap(), saved);
    }

    #[tokio::test]
    async fn utcp_add_revalidates_current_owner_and_snapshot_after_lock_wait() {
        let dir = fixture();
        let db = database();
        let (caller, other) = owner_chat(&db, &dir);
        let manager = ConsentManager::default();
        let original = proposed_row(&caller.user_id, "target", URL).unwrap();
        let mut unrelated = proposed_row(&other, "other_manual", URL).unwrap();
        unrelated["vaultVariables"] = json!({"TOKEN": "other-key"});
        let headers = json!({"X-Mode": "saved"});
        unrelated["callTemplate"]["headers"] = headers.clone();
        let mut custom = original.clone();
        custom["callTemplate"]["headers"] = headers;
        let mut post = original.clone();
        post["callTemplate"]["http_method"] = json!("POST");
        let mut malformed = original.clone();
        malformed["callTemplate"] = Value::Null;
        unrelated["callTemplate"]["name"] = json!("different");
        let mut invalid_rows = Vec::new();
        unrelated["name"] = json!("Another manual");
        for name in [
            json!("Target"),
            json!("target "),
            json!(""),
            Value::Null,
            json!(7),
        ] {
            let mut row = original.clone();
            row["name"] = name;
            invalid_rows.push(row);
        }
        let mut missing_name = original.clone();
        missing_name.as_object_mut().unwrap().remove("name");
        invalid_rows.push(missing_name);
        unrelated["applyApiKeyToTools"] = json!(true);
        unrelated["allowPrivateNetwork"] = json!(true);
        let mut public_only = original.clone();
        public_only["allowPrivateNetwork"] = json!(false);
        for flag in [
            json!(true),
            Value::Null,
            json!("false"),
            json!(0),
            json!([]),
            json!({}),
        ] {
            let mut row = original.clone();
            row["allowPrivateNetwork"] = flag;
            invalid_rows.push(row);
        }
        let mut no_key = original.clone();
        no_key["applyApiKeyToTools"] = json!(false);
        for flag in [json!(true), Value::Null, json!("false"), json!(0)] {
            let mut row = original.clone();
            row["applyApiKeyToTools"] = flag;
            invalid_rows.push(row);
        }
        for name in [json!("other"), json!(""), Value::Null, json!(7)] {
            let mut row = original.clone();
            row["callTemplate"]["name"] = name;
            invalid_rows.push(row);
        }
        let mut unnamed = original.clone();
        unnamed["callTemplate"]
            .as_object_mut()
            .unwrap()
            .remove("name");
        invalid_rows.push(unnamed);
        for (field, value) in [
            ("tools", json!([{"name":"sample"}])),
            ("manual", json!({"name":"sample"})),
            ("pendingToolDigest", json!("a".repeat(64))),
            ("digest", json!("b".repeat(64))),
            ("extension", json!({"preserve":true})),
            ("customLabel", json!("Example")),
            ("futureOption", json!(5)),
            ("", json!(false)),
        ] {
            unrelated[field] = value.clone();
            for saved in [value, Value::Null] {
                let mut row = original.clone();
                row[field] = saved;
                invalid_rows.push(row);
            }
        }
        let (_, mut events) = manager.try_subscribe_pending_changes().unwrap();
        for blocked in [&custom, &post, &malformed]
            .into_iter()
            .chain(&invalid_rows)
        {
            let saved = save_fixture(&dir, vec![blocked.clone(), unrelated.clone()]);
            assert!(begin_add(&db, &manager, &dir, &caller, "target", URL).is_none());
            assert_eq!(manager.pending_count(), 0);
            assert_eq!(std::fs::read(dir.join("utcp-manuals.json")).unwrap(), saved);
        }
        assert!(matches!(
            events.try_recv(),
            Err(tokio::sync::broadcast::error::TryRecvError::Empty)
        ));
        let mut bound = original.clone();
        bound["vaultVariables"] = json!({"TOKEN": "service-key"});
        for mapping in [
            None,
            Some(Value::Null),
            Some(json!([])),
            Some(bound["vaultVariables"].clone()),
        ] {
            let mut blocked = original.clone();
            if let Some(value) = mapping {
                blocked["vaultVariables"] = value;
            } else {
                blocked.as_object_mut().unwrap().remove("vaultVariables");
            }
            let saved = save_fixture(&dir, vec![blocked, unrelated.clone()]);
            assert!(begin_add(&db, &manager, &dir, &caller, "target", URL).is_none());
            assert_eq!(manager.pending_count(), 0);
            assert_eq!(std::fs::read(dir.join("utcp-manuals.json")).unwrap(), saved);
        }
        let mut edited = original.clone();
        edited["name"] = json!("Edited while waiting");
        let transferred = proposed_row(&other, "target", URL).unwrap();

        let mut enabled = original.clone();
        enabled["enabled"] = json!(true);
        let mut disabled = original.clone();
        disabled["enabled"] = json!(false);
        for flag in [json!(false), Value::Null, json!("true"), json!(1)] {
            let mut blocked = original.clone();
            blocked["enabled"] = flag;
            let saved = save_fixture(&dir, vec![blocked, unrelated.clone()]);
            assert!(begin_add(&db, &manager, &dir, &caller, "target", URL).is_none());
            assert_eq!(manager.pending_count(), 0);
            assert_eq!(std::fs::read(dir.join("utcp-manuals.json")).unwrap(), saved);
        }

        let mut missing = original.clone();
        missing.as_object_mut().unwrap().remove("ownerId");
        let mut null = original.clone();
        null["ownerId"] = Value::Null;
        let mut blank = original.clone();
        blank["ownerId"] = json!(" \t");
        let mut numeric = original.clone();
        numeric["ownerId"] = json!(7);

        for (initial, current, active_chat, eligible) in [
            // Approval binds create versus update even when the owner and proposal match.
            (None, vec![], true, true),
            (None, vec![&original], true, false),
            (Some(&original), vec![], true, false),
            (Some(&original), vec![&original, &original], true, false),
            (None, vec![&missing], true, false),
            (None, vec![&null], true, false),
            (None, vec![&blank], true, false),
            (None, vec![&numeric], true, false),
            (Some(&original), vec![&missing], true, false),
            (Some(&original), vec![&null], true, false),
            (Some(&original), vec![&blank], true, false),
            (Some(&original), vec![&numeric], true, false),
            (Some(&original), vec![&transferred], true, false),
            (Some(&enabled), vec![&disabled], true, false),
            (Some(&enabled), vec![&enabled], true, true),
            (Some(&no_key), vec![&no_key], true, true),
            (Some(&original), vec![&no_key], true, false),
            (Some(&no_key), vec![&original], true, false),
            (Some(&public_only), vec![&public_only], true, true),
            (Some(&original), vec![&public_only], true, false),
            (Some(&public_only), vec![&original], true, false),
            (Some(&original), vec![&custom], true, false),
            (Some(&original), vec![&post], true, false),
            (Some(&original), vec![&malformed], true, false),
            (Some(&original), vec![&bound], true, false),
            (Some(&original), vec![&edited], true, false),
            (None, vec![&transferred], true, false),
            (Some(&original), vec![&original, &transferred], true, false),
            (Some(&original), vec![&transferred, &original], true, false),
            (Some(&original), vec![&original], false, false),
            (Some(&original), vec![&original], true, true),
        ]
        .into_iter()
        .chain(
            invalid_rows
                .iter()
                .map(|row| (Some(&original), vec![row], true, false)),
        ) {
            save_fixture(&dir, initial.into_iter().cloned().collect());
            let pending = begin_add(&db, &manager, &dir, &caller, "target", URL).unwrap();
            assert!(decide(
                &db,
                &manager,
                &caller.user_id,
                &pending.consent.id,
                true,
                Some(ApprovalScope::Once)
            ));
            let lock = CommitDocument::open(&dir.join(".")).unwrap().lock.clone();
            let held = lock.clone().lock_owned().await;
            let mut waiting = std::pin::pin!(pending.lock_for_commit());
            tokio::select! {
                biased;
                _ = &mut waiting => panic!("candidate bypassed the state document lock"),
                _ = std::future::ready(()) => {}
            }
            db.execute(
                "UPDATE sessions SET user_id=?1 WHERE id=?2",
                [
                    if active_chat { &caller.user_id } else { &other },
                    &caller.session_id,
                ],
            )
            .unwrap();
            let saved = save_fixture(
                &dir,
                current
                    .into_iter()
                    .cloned()
                    .chain([unrelated.clone()])
                    .collect(),
            );
            drop(held);

            let locked = tokio::time::timeout(Duration::from_secs(3), waiting)
                .await
                .unwrap()
                .unwrap();
            let candidate = locked.validate(&db);
            assert_eq!(candidate.is_some(), eligible);
            if let Some(candidate) = candidate {
                assert_eq!(candidate.stage.proposal, original);
                assert!(lock.try_lock().is_err());
                drop(candidate);
            }
            assert!(lock.try_lock().is_ok());
            assert_eq!(std::fs::read(dir.join("utcp-manuals.json")).unwrap(), saved);
            db.execute(
                "UPDATE sessions SET user_id=?1 WHERE id=?2",
                [&caller.user_id, &caller.session_id],
            )
            .unwrap();
        }
    }

    #[tokio::test]
    async fn utcp_add_rejects_repeated_owner_key_after_lock_wait() {
        let dir = fixture();
        let db = database();
        let (caller, other) = owner_chat(&db, &dir);
        let manager = ConsentManager::default();
        let row = proposed_row(&caller.user_id, "target", URL).unwrap();
        let original = save_fixture(&dir, vec![row]);
        let pending = begin_add(&db, &manager, &dir, &caller, "target", URL).unwrap();
        assert!(decide(
            &db,
            &manager,
            &caller.user_id,
            &pending.consent.id,
            true,
            Some(ApprovalScope::Once)
        ));

        let document = pending.document.clone();
        let held = document.lock.clone().lock_owned().await;
        let mut waiting = std::pin::pin!(pending.lock_for_commit());
        tokio::select! {
            biased;
            _ = &mut waiting => panic!("candidate bypassed the state document lock"),
            _ = std::future::ready(()) => {}
        }

        // A last-key-wins decoder would see exactly the approved target.
        let original = String::from_utf8(original).unwrap();
        let conflict = format!(r#""ownerId":{},"owner\u0049d":"#, json!(other));
        let saved = original.replacen(r#""ownerId":"#, &conflict, 1);
        assert_ne!(saved, original);
        assert_eq!(
            serde_json::from_str::<Value>(&saved).unwrap(),
            serde_json::from_str::<Value>(&original).unwrap()
        );
        let path = dir.join("utcp-manuals.json");
        std::fs::write(&path, saved.as_bytes()).unwrap();
        drop(held);

        let locked = tokio::time::timeout(Duration::from_secs(3), waiting)
            .await
            .unwrap()
            .unwrap();
        assert!(locked.validate(&db).is_none());
        assert!(document.lock.try_lock().is_ok());
        assert_eq!(std::fs::read(path).unwrap(), saved.as_bytes());
    }

    #[tokio::test]
    async fn utcp_add_rejects_stale_owner_reads_before_consent_and_under_lock() {
        for explicit in [true, false] {
            let dir = fixture();
            let path = dir.join("owner.sqlite");
            let db = Connection::open(&path).unwrap();
            let mode: String = db
                .query_row("PRAGMA journal_mode=WAL", [], |row| row.get(0))
                .unwrap();
            assert_eq!(mode, "wal");
            crate::db::migrate_database(&db).unwrap();
            let writer = Connection::open(path).unwrap();
            let (caller, other) = owner_chat(&db, &dir);
            let manager = ConsentManager::default();
            let row = proposed_row(&caller.user_id, "target", URL).unwrap();
            let saved = save_fixture(&dir, vec![row]);
            let approve = || {
                let pending = begin_add(&db, &manager, &dir, &caller, "target", URL).unwrap();
                assert!(decide(
                    &db,
                    &manager,
                    &caller.user_id,
                    &pending.consent.id,
                    true,
                    Some(ApprovalScope::Once)
                ));
                pending
            };
            // A clean connection accepts the original owner without persisting the proposal.
            assert!(approve().finish(&db).await.is_some());
            assert!(db.is_autocommit());
            let pending = approve();
            let document = pending.document.clone();
            let held = document.lock.clone().lock_owned().await;
            let mut waiting = std::pin::pin!(pending.lock_for_commit());
            tokio::select! {
                biased;
                _ = &mut waiting => panic!("candidate bypassed the state document lock"),
                _ = std::future::ready(()) => {}
            }

            // Even without BEGIN an unfinished SELECT pins the earlier owner.
            if explicit {
                db.execute_batch("BEGIN").unwrap();
            }
            let mut stmt = db
                .prepare("SELECT id FROM users ORDER BY created_at,id")
                .unwrap();
            let mut rows = stmt.query([]).unwrap();
            assert_eq!(
                rows.next().unwrap().unwrap().get::<_, String>(0).unwrap(),
                caller.user_id
            );
            assert_eq!(db.is_autocommit(), !explicit);
            writer
                .execute(
                    "UPDATE users SET created_at=?1 WHERE id=?2",
                    ["2025-12-31T00:00:00Z", &other],
                )
                .unwrap();
            assert!(UserService::new(&writer).is_owner(&other).unwrap());
            assert!(UserService::new(&db).is_owner(&caller.user_id).unwrap());
            drop(held);

            let locked = tokio::time::timeout(Duration::from_secs(3), waiting)
                .await
                .unwrap()
                .unwrap();
            assert!(
                locked.validate(&db).is_none(),
                "accepted an old owner after waiting, explicit={explicit}"
            );
            assert!(document.lock.try_lock().is_ok());
            assert!(begin_add(&db, &manager, &dir, &caller, "target", URL).is_none());
            assert_eq!(manager.pending_count(), 0);
            // Rejection must not end somebody else's transaction or consume their cursor.
            assert_eq!(db.is_autocommit(), !explicit);
            assert_eq!(
                rows.next().unwrap().unwrap().get::<_, String>(0).unwrap(),
                other
            );
            drop(rows);
            drop(stmt);
            if explicit {
                assert!(UserService::new(&db).is_owner(&caller.user_id).unwrap());
                db.execute_batch("ROLLBACK").unwrap();
            }
            assert!(UserService::new(&db).is_owner(&other).unwrap());
            assert!(begin_add(&db, &manager, &dir, &caller, "target", URL).is_none());
            assert_eq!(std::fs::read(dir.join("utcp-manuals.json")).unwrap(), saved);
        }
    }

    #[tokio::test]
    async fn utcp_add_rejects_gateway_owner_change_after_lock_wait() {
        let dir = fixture();
        let db = database();
        let (caller, other) = owner_chat(&db, &dir);
        let manager = ConsentManager::default();
        let row = proposed_row(&caller.user_id, "target", URL).unwrap();
        let saved = save_fixture(&dir, vec![row]);
        let pending = begin_add(&db, &manager, &dir, &caller, "target", URL).unwrap();
        assert!(decide(
            &db,
            &manager,
            &caller.user_id,
            &pending.consent.id,
            true,
            Some(ApprovalScope::Once)
        ));

        let document = pending.document.clone();
        let held = document.lock.clone().lock_owned().await;
        let mut waiting = std::pin::pin!(pending.lock_for_commit());
        tokio::select! {
            biased;
            _ = &mut waiting => panic!("candidate bypassed the state document lock"),
            _ = std::future::ready(()) => {}
        }

        // Change only which user the gateway recognizes as its owner.
        db.execute(
            "UPDATE users SET created_at=?1 WHERE id=?2",
            ["2025-12-31T00:00:00Z", &other],
        )
        .unwrap();
        assert!(UserService::new(&db).is_owner(&other).unwrap());
        drop(held);

        let locked = tokio::time::timeout(Duration::from_secs(3), waiting)
            .await
            .unwrap()
            .unwrap();
        assert!(locked.validate(&db).is_none());
        assert!(document.lock.try_lock().is_ok());
        assert_eq!(std::fs::read(dir.join("utcp-manuals.json")).unwrap(), saved);
    }

    #[tokio::test]
    async fn utcp_add_rejects_archived_chat_after_lock_wait() {
        let dir = fixture();
        let db = database();
        let (caller, _other) = owner_chat(&db, &dir);
        let manager = ConsentManager::default();
        let row = proposed_row(&caller.user_id, "target", URL).unwrap();
        let saved = save_fixture(&dir, vec![row]);
        let pending = begin_add(&db, &manager, &dir, &caller, "target", URL).unwrap();
        assert!(decide(
            &db,
            &manager,
            &caller.user_id,
            &pending.consent.id,
            true,
            Some(ApprovalScope::Once)
        ));

        let document = pending.document.clone();
        let held = document.lock.clone().lock_owned().await;
        let mut waiting = std::pin::pin!(pending.lock_for_commit());
        tokio::select! {
            biased;
            _ = &mut waiting => panic!("candidate bypassed the state document lock"),
            _ = std::future::ready(()) => {}
        }

        // Keep the gateway owner, chat owner and approved manual unchanged.
        let changed = db
            .execute(
                "UPDATE sessions SET status='archived' WHERE id=?1 AND user_id=?2 AND status='active'",
                [&caller.session_id, &caller.user_id],
            )
            .unwrap();
        assert_eq!(changed, 1);
        assert!(UserService::new(&db).is_owner(&caller.user_id).unwrap());
        drop(held);

        let locked = tokio::time::timeout(Duration::from_secs(3), waiting)
            .await
            .unwrap()
            .unwrap();
        assert!(locked.validate(&db).is_none());
        assert!(document.lock.try_lock().is_ok());
        assert_eq!(std::fs::read(dir.join("utcp-manuals.json")).unwrap(), saved);
    }

    #[tokio::test]
    async fn utcp_add_rejects_ambiguous_chat_location_before_and_after_consent() {
        let dir = fixture();
        let db = database();
        let (caller, _) = owner_chat(&db, &dir);
        let row = proposed_row(&caller.user_id, "target", URL).unwrap();
        let saved = save_fixture(&dir, vec![row]);
        // Store the original bytes. Serializing a JSON value first would drop duplicates.
        let set_metadata = |raw: &str| {
            assert_eq!(
                db.execute(
                    "UPDATE sessions SET metadata=?3 WHERE id=?1 AND user_id=?2 AND status='active'",
                    [caller.session_id.as_str(), caller.user_id.as_str(), raw],
                )
                .unwrap(),
                1
            );
        };
        let local = r#"{"nodeId":"gateway","chat":{"nodeId":"gateway"},"extra":[{"k":1},{"k":2}]}"#;
        for raw in [
            r#"{"nodeId":"remote","nodeId":"gateway"}"#,
            r#"{"nodeId":"remote","node\u0049d":null}"#,
            r#"{"chat":{"nodeId":"remote"},"chat":{"nodeId":"gateway"}}"#,
            r#"{"chat":{"nodeId":"remote"},"ch\u0061t":null}"#,
            r#"{"chat":{"nodeId":"remote","nodeId":"gateway"}}"#,
            r#"{"chat":{"nodeId":"remote","node\u0049d":null}}"#,
            r#"{"nodeId":"gateway","nodeId":"gateway"}"#,
            r#"{"nodeId":"gateway","extra":[{"k":1,"\u006b":2}]}"#,
            r#"{"chat":{"nodeId":"remote"}}"#,
            r#"{"chat":{"nodeId":"gateway","nodeId":"remote"}}"#,
        ] {
            let manager = ConsentManager::default();
            let (_, mut events) = manager.try_subscribe_pending_changes().unwrap();
            set_metadata(raw);
            assert!(
                begin_add(&db, &manager, &dir, &caller, "target", URL).is_none(),
                "{raw}"
            );
            assert_eq!(manager.pending_count(), 0);
            assert!(matches!(
                events.try_recv(),
                Err(tokio::sync::broadcast::error::TryRecvError::Empty)
            ));

            // The very same chat can request consent with unique local metadata.
            set_metadata(local);
            let pending = begin_add(&db, &manager, &dir, &caller, "target", URL).unwrap();
            assert!(decide(
                &db,
                &manager,
                &caller.user_id,
                &pending.consent.id,
                true,
                Some(ApprovalScope::Once)
            ));
            let document = pending.document.clone();
            let held = document.lock.clone().lock_owned().await;
            let mut waiting = std::pin::pin!(pending.lock_for_commit());
            tokio::select! {
                biased;
                _ = &mut waiting => panic!("candidate bypassed the state document lock"),
                _ = std::future::ready(()) => {}
            }
            set_metadata(raw);
            drop(held);
            let locked = tokio::time::timeout(Duration::from_secs(3), waiting)
                .await
                .unwrap()
                .unwrap();
            assert!(locked.validate(&db).is_none(), "{raw}");
            assert!(document.lock.try_lock().is_ok());
            assert_eq!(manager.pending_count(), 0);
            assert_eq!(std::fs::read(dir.join("utcp-manuals.json")).unwrap(), saved);
        }

        // Reusing the same key in separate objects is unambiguous.
        set_metadata(local);
        let manager = ConsentManager::default();
        let pending = begin_add(&db, &manager, &dir, &caller, "target", URL).unwrap();
        let id = &pending.consent.id;
        let once = Some(ApprovalScope::Once);
        assert!(decide(&db, &manager, &caller.user_id, id, true, once));
        assert!(!decide(&db, &manager, &caller.user_id, id, true, once));
        assert_eq!(
            pending.finish(&db).await,
            proposed_row(&caller.user_id, "target", URL)
        );
        assert_eq!(manager.pending_count(), 0);
        assert_eq!(std::fs::read(dir.join("utcp-manuals.json")).unwrap(), saved);
    }

    #[tokio::test]
    async fn utcp_add_rechecks_node_after_lock_wait() {
        for (metadata, local) in [
            (
                json!({"nodeId":"gateway","chat":{"nodeId":"gateway"}}),
                true,
            ),
            (
                json!({"nodeId":"remote","chat":{"nodeId":"gateway"}}),
                false,
            ),
            (
                json!({"nodeId":"gateway","chat":{"nodeId":"remote"}}),
                false,
            ),
        ] {
            let dir = fixture();
            let db = database();
            let (caller, _) = owner_chat(&db, &dir);
            let manager = ConsentManager::default();
            let row = proposed_row(&caller.user_id, "target", URL).unwrap();
            let saved = save_fixture(&dir, vec![row]);
            let pending = begin_add(&db, &manager, &dir, &caller, "target", URL).unwrap();
            assert!(decide(
                &db,
                &manager,
                &caller.user_id,
                &pending.consent.id,
                true,
                Some(ApprovalScope::Once)
            ));

            let document = pending.document.clone();
            let held = document.lock.clone().lock_owned().await;
            let mut waiting = std::pin::pin!(pending.lock_for_commit());
            tokio::select! {
                biased;
                _ = &mut waiting => panic!("candidate bypassed the state document lock"),
                _ = std::future::ready(()) => {}
            }
            let changed = db
                .execute(
                    "UPDATE sessions SET metadata=?3 WHERE id=?1 AND user_id=?2 AND status='active'",
                    [&caller.session_id, &caller.user_id, &metadata.to_string()],
                )
                .unwrap();
            assert_eq!(changed, 1);
            drop(held);

            let locked = tokio::time::timeout(Duration::from_secs(3), waiting)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(locked.validate(&db).is_some(), local, "{metadata}");
            assert!(document.lock.try_lock().is_ok());
            assert_eq!(manager.pending_count(), 0);
            assert_eq!(std::fs::read(dir.join("utcp-manuals.json")).unwrap(), saved);
        }
    }

    #[tokio::test]
    async fn utcp_add_rejects_transferred_chat_after_lock_wait() {
        let dir = fixture();
        let db = database();
        let (caller, other) = owner_chat(&db, &dir);
        let manager = ConsentManager::default();
        let row = proposed_row(&caller.user_id, "target", URL).unwrap();
        let saved = save_fixture(&dir, vec![row]);
        let pending = begin_add(&db, &manager, &dir, &caller, "target", URL).unwrap();
        assert!(decide(
            &db,
            &manager,
            &caller.user_id,
            &pending.consent.id,
            true,
            Some(ApprovalScope::Once)
        ));

        let document = pending.document.clone();
        let held = document.lock.clone().lock_owned().await;
        let mut waiting = std::pin::pin!(pending.lock_for_commit());
        tokio::select! {
            biased;
            _ = &mut waiting => panic!("candidate bypassed the state document lock"),
            _ = std::future::ready(()) => {}
        }

        // Transfer only the chat after the original owner approved this request.
        let changed = db
            .execute(
                "UPDATE sessions SET user_id=?3 WHERE id=?1 AND user_id=?2 AND status='active'",
                [&caller.session_id, &caller.user_id, &other],
            )
            .unwrap();
        assert_eq!(changed, 1);
        assert!(UserService::new(&db).is_owner(&caller.user_id).unwrap());
        let chat = SessionService::new(&db)
            .get(&caller.session_id, Some(&other))
            .unwrap()
            .unwrap();
        assert_eq!(chat.status.as_deref(), Some("active"));
        assert_eq!(manager.pending_count(), 0);
        drop(held);

        let locked = tokio::time::timeout(Duration::from_secs(3), waiting)
            .await
            .unwrap()
            .unwrap();
        assert!(locked.validate(&db).is_none());
        assert!(document.lock.try_lock().is_ok());
        assert_eq!(std::fs::read(dir.join("utcp-manuals.json")).unwrap(), saved);
    }

    #[tokio::test]
    async fn utcp_add_rejects_replaced_state_directory_after_lock_wait() {
        let root = fixture();
        let dir = root.join("state");
        let retired = root.join("retired");
        std::fs::create_dir(&dir).unwrap();
        let db = database();
        let (caller, _) = owner_chat(&db, &dir);
        let manager = ConsentManager::default();
        let row = proposed_row(&caller.user_id, "target", URL).unwrap();
        let saved = save_fixture(&dir, vec![row.clone()]);
        let pending = begin_add(&db, &manager, &dir, &caller, "target", URL).unwrap();
        assert!(decide(
            &db,
            &manager,
            &caller.user_id,
            &pending.consent.id,
            true,
            Some(ApprovalScope::Once)
        ));

        let document = pending.document.clone();
        let held = document.lock.clone().lock_owned().await;
        let mut waiting = std::pin::pin!(pending.lock_for_commit());
        tokio::select! {
            biased;
            _ = &mut waiting => panic!("candidate bypassed the state document lock"),
            _ = std::future::ready(()) => {}
        }
        std::fs::rename(&dir, &retired).unwrap();
        std::fs::create_dir(&dir).unwrap();
        assert_eq!(save_fixture(&dir, vec![row]), saved);
        drop(held);

        let locked = tokio::time::timeout(Duration::from_secs(3), waiting)
            .await
            .unwrap()
            .unwrap();
        assert!(locked.validate(&db).is_none());
        assert!(document.lock.try_lock().is_ok());
        for path in [&dir, &retired] {
            assert_eq!(
                std::fs::read(path.join("utcp-manuals.json")).unwrap(),
                saved
            );
        }
    }

    #[tokio::test]
    async fn utcp_add_cancels_during_lock_wait_and_checks_again_after_admission() {
        let dir = fixture();
        let db = database();
        let (caller, _) = owner_chat(&db, &dir);
        let manager = ConsentManager::default();
        let saved = save_fixture(&dir, vec![]);
        let lock = CommitDocument::open(&dir).unwrap();
        let held = lock.lock.clone().lock_owned().await;
        let pending = begin_add(&db, &manager, &dir, &caller, "target", URL).unwrap();
        let cancelled_id = pending.consent.id.clone();
        assert!(decide(
            &db,
            &manager,
            &caller.user_id,
            &pending.consent.id,
            true,
            Some(ApprovalScope::Once)
        ));
        let mut waiting = std::pin::pin!(pending.lock_for_commit());
        tokio::select! {
            biased;
            _ = &mut waiting => panic!("candidate settled while the lock was held"),
            _ = std::future::ready(()) => {}
        }
        caller.cancellation.cancel();
        assert!(
            tokio::time::timeout(Duration::from_secs(3), waiting)
                .await
                .unwrap()
                .is_none()
        );
        assert!(lock.lock.try_lock().is_err());
        drop(held);

        let caller = ToolExecutionContext {
            cancellation: Default::default(),
            ..caller.clone()
        };
        let pending = begin_add(&db, &manager, &dir, &caller, "target", URL).unwrap();
        assert_ne!(pending.consent.id, cancelled_id);
        assert!(!decide(
            &db,
            &manager,
            &caller.user_id,
            &cancelled_id,
            true,
            Some(ApprovalScope::Once)
        ));
        assert!(pending.consent.outcome().is_none());
        assert_eq!(manager.pending_count(), 1);
        assert!(decide(
            &db,
            &manager,
            &caller.user_id,
            &pending.consent.id,
            true,
            Some(ApprovalScope::Once)
        ));
        let locked = pending.lock_for_commit().await.unwrap();
        caller.cancellation.cancel();
        assert!(locked.validate(&db).is_none());
        assert!(lock.lock.try_lock().is_ok());
        assert_eq!(std::fs::read(dir.join("utcp-manuals.json")).unwrap(), saved);
        assert_eq!(manager.pending_count(), 0);
    }
}
