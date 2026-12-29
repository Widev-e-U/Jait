//! Consent routes over the queue the settings chat's executor waits on.
//!
//! A user may only see and decide consents for sessions they own, and every decision is
//! written to the log. A failed ownership lookup denies access.
use crate::{
    routes::{
        auth::AuthState,
        consent::{
            ConsentAudit, ConsentBatchClaim, ConsentClaim, ConsentOriginWorkflows,
            ConsentOwnership, ConsentRoutes, ConsentScopedClaim, ReviewedSelectionClaim,
            ToolApprovalOption,
        },
    },
    runtime::blocking::BlockingLane,
    security::{
        consent_manager::{
            ConsentManager, DecisionVia, ReviewedSelectionStatus, finalize_decision_batch,
        },
        control_access::{
            REPOSITORY_GENERATION_CONSENT_PREFIX, SqliteConsentOwnership,
            claim_owned_consent_batch, claim_owned_consent_with_scope,
            claim_owned_reviewed_selection, owns_workflow_consent_session,
            repository_generation_consent_owner,
        },
    },
    services::sessions::SessionService,
};
use std::{num::NonZeroU16, sync::Arc};

/// Requests claimed per lease; the manager caps a leased batch at 128.
const BATCH: usize = 128;

pub fn composed_consent_routes(auth: &AuthState, manager: ConsentManager) -> ConsentRoutes {
    let worker = auth.worker();
    let runtime = tokio::runtime::Handle::current();
    let claim_runtime = runtime.clone();
    let batch_runtime = runtime.clone();
    // Runs on the blocking lane, so waiting on the database worker cannot stall the runtime.
    let owns_session: ConsentOwnership = Arc::new(move |session, user| {
        // Network Git prompts live in a per-user session that has no stored session row.
        if super::git_network::owns_consent_session(session, user) {
            return Ok(true);
        }
        if session.starts_with("workflow:") {
            return Ok(false);
        }
        let (session, user) = (session.to_owned(), user.to_owned());
        let worker = worker.clone();
        runtime
            .block_on(async move {
                worker
                    .run(move |db| {
                        if session.starts_with(REPOSITORY_GENERATION_CONSENT_PREFIX) {
                            return Ok(repository_generation_consent_owner(db, &session)?
                                .as_deref()
                                == Some(user.as_str()));
                        }
                        Ok(SessionService::new(db)
                            .get(&session, Some(&user))?
                            .is_some())
                    })
                    .await
            })
            .map_err(|e| e.to_string())
    });
    let owns_workflow_session: ConsentOwnership = {
        let worker = auth.worker();
        let runtime = tokio::runtime::Handle::current();
        Arc::new(move |session, user| {
            let (session, user) = (session.to_owned(), user.to_owned());
            runtime
                .block_on(
                    worker.run(move |db| Ok(owns_workflow_consent_session(db, &session, &user)?)),
                )
                .map_err(|e| e.to_string())
        })
    };
    let origin_workflows: ConsentOriginWorkflows = {
        let worker = auth.worker();
        let runtime = tokio::runtime::Handle::current();
        Arc::new(move |origin, user| {
            let (origin, user) = (origin.to_owned(), user.to_owned());
            runtime
                .block_on(worker.run(move |db| {
                    let mut query = db.prepare(
                        "SELECT 'workflow:' || r.id FROM orchestration_runs r
                         WHERE r.user_id = ?1
                         AND EXISTS (SELECT 1 FROM sessions s WHERE s.id = ?2 AND s.user_id = ?1)
                         AND CASE WHEN json_valid(r.definition)
                             THEN json_extract(r.definition, '$.originSessionId') = ?2 END",
                    )?;
                    let workflows = query
                        .query_map(rusqlite::params![user, origin], |row| row.get(0))?
                        .collect::<rusqlite::Result<Vec<String>>>()?;
                    let mut visible = Vec::new();
                    for session in workflows {
                        if owns_workflow_consent_session(db, &session, &user)? {
                            visible.push(session);
                        }
                    }
                    Ok(visible)
                }))
                .map_err(|error| error.to_string())
        })
    };
    let audit: ConsentAudit = Arc::new(|event| {
        eprintln!("consent audit: {event}");
        Ok(())
    });
    let scoped_claim: ConsentScopedClaim = {
        let (worker, runtime, manager) = (auth.worker(), claim_runtime, manager.clone());
        Arc::new(move |user, id, approve, reason, scope| {
            let Some(session) = manager.get_request(id).map(|r| r.snapshot().session_id) else {
                return Ok(false);
            };
            let claim = if super::git_network::owns_consent_session(&session, user) {
                // Per-user prompt session with no stored row to lease.
                manager.claim_for_session_with_scope(
                    id,
                    (&session, None),
                    (approve, scope),
                    DecisionVia::Click,
                    reason,
                    manager.prepare_decision_time()?,
                )?
            } else {
                let (manager, id, user) = (manager.clone(), id.to_owned(), user.to_owned());
                let worker = worker.clone();
                runtime
                    .block_on(async move {
                        worker
                            .run(move |db| {
                                claim_owned_consent_with_scope(
                                    &SqliteConsentOwnership {
                                        db,
                                        allow_workflows: true,
                                    },
                                    &manager,
                                    &user,
                                    &id,
                                    approve,
                                    reason,
                                    scope,
                                )
                                .map_err(Into::into)
                            })
                            .await
                    })
                    .map_err(|e| e.to_string())?
            };
            // Finalize only after the ownership lease is released.
            claim.map_or(Ok(false), |claim| claim.finalize().map(|_| true))
        })
    };
    let claim: ConsentClaim = {
        let scoped = scoped_claim.clone();
        Arc::new(move |user, id, approve, reason| scoped(user, id, approve, reason, None))
    };
    let batch_claim: ConsentBatchClaim = {
        let (worker, runtime, manager) = (auth.worker(), batch_runtime, manager.clone());
        Arc::new(move |user, session, reason| {
            let mut approved = Vec::new();
            loop {
                let claims = if super::git_network::owns_consent_session(session, user) {
                    // Per-user prompt session with no stored row to lease.
                    manager
                        .claim_batch_for_session(
                            session,
                            BATCH,
                            reason.clone(),
                            manager.prepare_decision_time()?,
                        )
                        .map(Some)?
                } else {
                    let (manager, session, user, reason) = (
                        manager.clone(),
                        session.to_owned(),
                        user.to_owned(),
                        reason.clone(),
                    );
                    let worker = worker.clone();
                    runtime
                        .block_on(async move {
                            worker
                                .run(move |db| {
                                    claim_owned_consent_batch(
                                        &SqliteConsentOwnership {
                                            db,
                                            allow_workflows: false,
                                        },
                                        &manager,
                                        &user,
                                        &session,
                                        BATCH,
                                        reason,
                                    )
                                    .map_err(Into::into)
                                })
                                .await
                        })
                        .map_err(|e| e.to_string())?
                };
                // Not owned (or revoked mid-way): nothing further is approved.
                let Some(claims) = claims else { break };
                let done = claims.len() < BATCH;
                let ids: Vec<String> = claims.iter().map(|(id, _)| id.clone()).collect();
                // Finalize only after the ownership lease is released.
                let failed = finalize_decision_batch(claims);
                approved.extend(
                    ids.into_iter()
                        .filter(|id| !failed.iter().any(|(bad, _)| bad == id)),
                );
                if let Some((_, error)) = failed.into_iter().next() {
                    return Err(error);
                }
                if done {
                    break;
                }
            }
            Ok(approved)
        })
    };
    let reviewed_selection: ReviewedSelectionClaim = {
        let (worker, runtime, manager) = (
            auth.worker(),
            tokio::runtime::Handle::current(),
            manager.clone(),
        );
        Arc::new(move |user, session, items| {
            let (manager, user, session) = (manager.clone(), user.to_owned(), session.to_owned());
            let Some((mut outcomes, claims)) = runtime
                .block_on(worker.run(move |db| {
                    claim_owned_reviewed_selection(
                        &SqliteConsentOwnership {
                            db,
                            allow_workflows: false,
                        },
                        &manager,
                        &user,
                        &session,
                        items,
                    )
                    .map_err(Into::into)
                }))
                .map_err(|error| error.to_string())?
            else {
                return Ok(None);
            };
            for (id, _) in finalize_decision_batch(claims) {
                if let Some(outcome) = outcomes.iter_mut().find(|outcome| outcome.request_id == id)
                {
                    outcome.status = ReviewedSelectionStatus::FinalizationFailed;
                }
            }
            Ok(Some(outcomes))
        })
    };
    let permissions = super::chat_tools::default_project_permissions();
    let available_tools = auth
        .tools
        .as_ref()
        .map(|tools| {
            tools
                .iter()
                .map(|tool| ToolApprovalOption {
                    name: tool.name.clone(),
                    display_name: tool.display_name.clone(),
                })
                .collect()
        })
        .unwrap_or_default();
    ConsentRoutes {
        auth: auth.clone(),
        manager,
        owns_session,
        owns_workflow_session: Some(owns_workflow_session),
        origin_workflows: Some(origin_workflows),
        audit,
        claim: Some(claim),
        scoped_claim: Some(scoped_claim),
        batch_claim: Some(batch_claim),
        reviewed_selection: Some(reviewed_selection),
        on_switch_to_full_access: None,
        lane: BlockingLane::new(NonZeroU16::new(4).unwrap()),
        active_profile_name: None,
        permissions,
        available_tools,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        db::worker::DatabaseWorker,
        security::{
            consent_manager::{ConsentRequestPolicy, RequestConsent},
            contracts::Risk,
            tool_permissions::{ConsentLevel, PolicySource},
        },
    };
    use rusqlite::Connection;

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn reviewed_consent_selection_is_bounded_owned_and_once() {
        use crate::{
            db::migrate_database,
            execution::process_runner::ProcessCancellation,
            security::{
                consent_manager::{ApprovalScope, ConsentQueueEvent},
                http_auth::{AuthUser, sign_auth_token},
            },
            services::users::UserService,
        };
        use axum::{
            body::{Body, to_bytes},
            http::{Request, StatusCode},
        };
        use serde_json::{Value, json};
        use tower::ServiceExt;

        const PATH: &str = "/api/consent/reviewed-batch";
        let db = Connection::open_in_memory().unwrap();
        migrate_database(&db).unwrap();
        let users = UserService::new(&db);
        let owner = users.create_user("owner", "owner-password").unwrap();
        let other = users.create_user("other", "other-password").unwrap();
        for (session, user) in [("selected", &owner), ("foreign", &other)] {
            db.execute(
                "INSERT INTO sessions (id, user_id, created_at, last_active_at, status)
                 VALUES (?1, ?2, '2026-01-01', '2026-01-01', 'active')",
                rusqlite::params![session, user.id],
            )
            .unwrap();
        }
        let secret = "reviewed-consent-test";
        let token = |user: &crate::services::users::UserRecord| {
            sign_auth_token(
                &AuthUser {
                    id: user.id.clone(),
                    username: user.username.clone(),
                },
                secret,
            )
            .unwrap()
        };
        let owner_token = token(&owner);
        let other_token = token(&other);
        let auth = AuthState::new(db, secret.into()).unwrap();
        let manager = ConsentManager::default();
        let audits = Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut routes = composed_consent_routes(&auth, manager.clone());
        routes.audit = Arc::new({
            let audits = audits.clone();
            move |event| {
                audits.lock().unwrap().push(event);
                Ok(())
            }
        });
        let http = routes.router();
        let call = |method: &str, path: &str, token: Option<&str>, body: Value| {
            let mut request = Request::builder().method(method).uri(path);
            if let Some(token) = token {
                request = request.header("authorization", format!("Bearer {token}"));
            }
            let request = request
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap();
            let http = http.clone();
            async move {
                let response = http.oneshot(request).await.unwrap();
                let status = response.status();
                let body = to_bytes(response.into_body(), 65_536).await.unwrap();
                (status, serde_json::from_slice::<Value>(&body).unwrap())
            }
        };

        let request = |session: &str, action: &str| RequestConsent {
            action_id: action.into(),
            tool_name: "messenger.status".into(),
            summary: "Check cached Messenger connection".into(),
            preview: Default::default(),
            risk: Risk::Low,
            policy: ConsentRequestPolicy {
                consent_level: ConsentLevel::Once,
                description: "Cached status".into(),
                known_tool: true,
                source: PolicySource::Profile,
            },
            session_id: session.into(),
            timeout_ms: Some(20_000.0),
        };
        let cached = |action, cancellation| {
            manager
                .request_reviewed_cached_status(
                    request("selected", action),
                    owner.id.clone(),
                    cancellation,
                    None,
                )
                .unwrap()
        };
        let mut first = cached("first", ProcessCancellation::default());
        let mut second = cached("second", ProcessCancellation::default());
        let unselected = cached("unselected", ProcessCancellation::default());
        let duplicate_one = cached("shared-action", ProcessCancellation::default());
        let duplicate_two = cached("shared-action", ProcessCancellation::default());
        let cancellation = ProcessCancellation::default();
        let cancelled = cached("cancelled", cancellation.clone());
        cancellation.cancel();
        let mut expired_request = request("selected", "expired");
        expired_request.timeout_ms = Some(0.0);
        let mut expired = manager
            .request_reviewed_cached_status(
                expired_request,
                owner.id.clone(),
                ProcessCancellation::default(),
                None,
            )
            .unwrap();
        assert_eq!(
            expired.wait().await.unwrap().decided_via,
            DecisionVia::Timeout
        );
        let foreign = manager
            .request_reviewed_cached_status(
                request("foreign", "foreign"),
                other.id.clone(),
                ProcessCancellation::default(),
                None,
            )
            .unwrap();
        let uncached = manager
            .request_consent(request("selected", "uncached"))
            .unwrap();
        let mut private_messages = request("selected", "private-messages");
        private_messages.tool_name = "messenger.messages".into();
        private_messages.risk = Risk::High;
        let private_messages = manager
            .request_individual_consent(private_messages)
            .unwrap();

        let (_, pending) = call(
            "GET",
            "/api/consent/pending/selected",
            Some(&owner_token),
            Value::Null,
        )
        .await;
        let visible = pending["requests"].as_array().unwrap();
        let prompt = |id: &str| visible.iter().find(|r| r["id"] == id).unwrap();
        assert_eq!(prompt(&first.id)["reviewedRevision"], first.id);
        assert_eq!(prompt(&first.id)["batchEligible"], true);
        assert!(prompt(&uncached.id).get("reviewedRevision").is_none());
        assert!(visible.iter().all(|r| r["id"] != foreign.id));

        let entry = |id: &str| json!({"requestId":id, "revision":id});
        let body = |items| json!({"sessionId":"selected", "items":items});
        let single = body(vec![entry(&first.id)]);
        assert_eq!(
            call("GET", PATH, Some(&owner_token), Value::Null).await.0,
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            call("POST", PATH, None, single.clone()).await.0,
            StatusCode::UNAUTHORIZED
        );
        let not_found = call("POST", PATH, Some(&other_token), single.clone()).await;
        assert_eq!(
            not_found,
            (StatusCode::NOT_FOUND, json!({"error":"NOT_FOUND"}))
        );
        let mut standing = single.clone();
        standing["scope"] = json!("forever");
        assert_eq!(
            call("POST", PATH, Some(&owner_token), standing).await.0,
            StatusCode::BAD_REQUEST
        );
        let duplicate = body(vec![entry(&first.id), entry(&first.id)]);
        assert_eq!(
            call("POST", PATH, Some(&owner_token), duplicate).await.0,
            StatusCode::BAD_REQUEST
        );
        let oversized = body(
            std::iter::once(entry(&first.id))
                .chain((0..BATCH).map(|id| entry(&id.to_string())))
                .collect(),
        );
        let (status, limit) = call("POST", PATH, Some(&owner_token), oversized).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(limit["maxItems"], BATCH);
        assert!(first.outcome().is_none());

        let mixed = body(vec![
            entry(&first.id),
            json!({"requestId":unselected.id, "revision":"stale"}),
            entry(&uncached.id),
            entry(&private_messages.id),
            entry(&foreign.id),
            entry(&cancelled.id),
            entry(&expired.id),
            entry("missing"),
            entry(&duplicate_one.id),
            entry(&duplicate_two.id),
            entry(&second.id),
        ]);
        let (_, mut events) = manager.try_subscribe_pending_changes().unwrap();
        let (status, mixed) = call("POST", PATH, Some(&owner_token), mixed).await;
        assert_eq!(status, StatusCode::OK);
        let statuses: Vec<_> = mixed["outcomes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|o| o["status"].as_str().unwrap())
            .collect();
        assert_eq!(
            statuses,
            [
                "approved",
                "unavailable",
                "individualReviewRequired",
                "individualReviewRequired",
                "unavailable",
                "unavailable",
                "unavailable",
                "unavailable",
                "duplicateAction",
                "duplicateAction",
                "approved",
            ]
        );
        assert_eq!(
            mixed["outcomes"][4],
            json!({"requestId":foreign.id,"status":"unavailable"})
        );
        for handle in [&mut first, &mut second] {
            let decision = handle.wait().await.unwrap();
            assert!(decision.approved);
            assert_eq!(decision.approval_scope, Some(ApprovalScope::Once));
            let ConsentQueueEvent::Resolved { decision, .. } = events.try_recv().unwrap() else {
                panic!("expected ordinary consent resolution");
            };
            assert_eq!(decision.request_id, handle.id);
        }
        assert!(unselected.outcome().is_none());
        assert!(uncached.outcome().is_none());
        assert!(private_messages.outcome().is_none());
        assert!(foreign.outcome().is_none());
        let (_, pending) = call(
            "GET",
            "/api/consent/pending/selected",
            Some(&owner_token),
            Value::Null,
        )
        .await;
        let ids = pending["requests"].as_array().unwrap();
        assert!(ids.iter().any(|r| r["id"] == unselected.id));
        assert!(
            ids.iter()
                .all(|r| r["id"] != first.id && r["id"] != second.id)
        );

        let concurrent = body(vec![entry(&unselected.id)]);
        let (left, right) = tokio::join!(
            call("POST", PATH, Some(&owner_token), concurrent.clone()),
            call("POST", PATH, Some(&owner_token), concurrent),
        );
        let mut outcomes = [
            left.1["outcomes"][0]["status"].as_str().unwrap(),
            right.1["outcomes"][0]["status"].as_str().unwrap(),
        ];
        outcomes.sort_unstable();
        assert_eq!(outcomes, ["approved", "unavailable"]);
        assert_eq!(audits.lock().unwrap().len(), 3);
        assert!(!manager.is_approve_all_enabled_for_session("selected"));
        assert!(manager.list_tool_approvals(&owner.id).unwrap().is_empty());
        let later = cached("later", ProcessCancellation::default());
        assert!(later.outcome().is_none());
        auth.worker()
            .run(move |db| {
                db.execute(
                    "UPDATE sessions SET user_id=?1 WHERE id='selected'",
                    [&other.id],
                )?;
                Ok(())
            })
            .await
            .unwrap();
        let later = body(vec![entry(&later.id)]);
        assert_eq!(
            call("POST", PATH, Some(&owner_token), later.clone()).await,
            not_found
        );
        let (status, denied) = call("POST", PATH, Some(&other_token), later).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(denied["outcomes"][0]["status"], "unavailable");
        assert_eq!(audits.lock().unwrap().len(), 3);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn composed_claim_only_lets_the_session_owner_decide() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE sessions(id TEXT PRIMARY KEY, user_id TEXT); CREATE TABLE agent_threads(id TEXT PRIMARY KEY, user_id TEXT); INSERT INTO sessions VALUES('session','owner');").unwrap();
        let worker = DatabaseWorker::new(db, NonZeroU16::new(2).unwrap()).unwrap();
        let auth = AuthState::from_worker(worker, "test-secret".into()).unwrap();
        let manager = ConsentManager::default();
        let pending = manager
            .request_consent(RequestConsent {
                action_id: "action".into(),
                tool_name: "tool".into(),
                summary: "test".into(),
                preview: Default::default(),
                risk: Risk::High,
                policy: ConsentRequestPolicy {
                    consent_level: ConsentLevel::Always,
                    description: "test".into(),
                    known_tool: true,
                    source: PolicySource::Profile,
                },
                session_id: "session".into(),
                timeout_ms: Some(10_000.0),
            })
            .unwrap();
        let claim = composed_consent_routes(&auth, manager.clone())
            .claim
            .unwrap();
        let id = pending.id.clone();
        let decide = |user: &'static str, approve: bool| {
            let (claim, id) = (claim.clone(), id.clone());
            async move {
                tokio::task::spawn_blocking(move || claim(user, &id, approve, None))
                    .await
                    .unwrap()
                    .unwrap()
            }
        };
        assert!(!decide("intruder", true).await);
        assert!(!decide("intruder", false).await);
        assert_eq!(manager.pending_count(), 1);
        assert!(decide("owner", false).await);
        assert_eq!(manager.pending_count(), 0);
        assert!(!decide("owner", true).await);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn workflow_consent_is_visible_and_individually_decidable_only_by_its_owner() {
        use crate::{
            db::migrate_database,
            security::http_auth::{AuthUser, sign_auth_token},
            services::users::UserService,
            ws::WsConsentControl,
        };
        use axum::{
            body::{Body, to_bytes},
            http::{Request, StatusCode},
        };
        use serde_json::{Value, json};
        use tower::ServiceExt;

        let db = Connection::open_in_memory().unwrap();
        migrate_database(&db).unwrap();
        let users = UserService::new(&db);
        let owner = users.create_user("owner", "owner-password").unwrap();
        let other = users.create_user("other", "other-password").unwrap();
        db.execute(
            "INSERT INTO sessions (id, user_id, created_at, last_active_at, status)
             VALUES ('origin', ?1, '2026-01-01', '2026-01-01', 'active'),
                    ('other-chat', ?1, '2026-01-01', '2026-01-01', 'active')",
            [&owner.id],
        )
        .unwrap();
        db.execute(
            "INSERT INTO orchestration_runs (id, user_id, title, status, max_workers, definition, created_at, updated_at)
             VALUES ('run', ?1, 'Run', 'running', 1, ?2, '2026-01-01', '2026-01-01')",
            rusqlite::params![owner.id, json!({"originSessionId": "origin"}).to_string()],
        ).unwrap();
        let secret = "consent-workflow-test";
        let token = |user: &crate::services::users::UserRecord| {
            sign_auth_token(
                &AuthUser {
                    id: user.id.clone(),
                    username: user.username.clone(),
                },
                secret,
            )
            .unwrap()
        };
        let owner_token = token(&owner);
        let other_token = token(&other);
        let auth = AuthState::new(db, secret.into()).unwrap();
        let manager = ConsentManager::default();
        let mut pending = manager
            .request_consent(RequestConsent {
                action_id: "attempt".into(),
                tool_name: "terminal.run".into(),
                summary: "Verify workspace".into(),
                preview: Default::default(),
                risk: Risk::High,
                policy: ConsentRequestPolicy {
                    consent_level: ConsentLevel::Always,
                    description: "test".into(),
                    known_tool: true,
                    source: PolicySource::Profile,
                },
                session_id: "workflow:run".into(),
                timeout_ms: Some(10_000.0),
            })
            .unwrap();
        let id = pending.id.clone();
        let routes = composed_consent_routes(&auth, manager.clone());
        let http = routes.clone().router();
        let call = |method: &str, path: &str, token: Option<&str>| {
            let mut request = Request::builder().method(method).uri(path);
            if let Some(token) = token {
                request = request.header("authorization", format!("Bearer {token}"));
            }
            let request = request.body(Body::empty()).unwrap();
            let http = http.clone();
            async move {
                let response = http.oneshot(request).await.unwrap();
                let status = response.status();
                let body = to_bytes(response.into_body(), 65_536).await.unwrap();
                (status, serde_json::from_slice::<Value>(&body).unwrap())
            }
        };

        let request_path = format!("/api/consent/{id}");
        let approve_path = format!("{request_path}/approve");
        assert_eq!(
            call("GET", &request_path, None).await.0,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            call("GET", &request_path, Some(&other_token)).await.0,
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            call("POST", &approve_path, Some(&other_token)).await.0,
            StatusCode::NOT_FOUND
        );
        let (status, pending_body) = call("GET", "/api/consent/pending", Some(&owner_token)).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(pending_body["requests"][0]["id"], id);
        let origin_path = "/api/consent/pending/origin";
        let (status, body) = call("GET", origin_path, Some(&owner_token)).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["requests"][0]["id"], id);
        assert_eq!(body["requests"][0]["sessionId"], "workflow:run");
        assert_eq!(body["requests"][0]["originSessionId"], "origin");
        assert_eq!(
            call("GET", origin_path, Some(&other_token)).await.0,
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            call("GET", "/api/consent/pending/other-chat", Some(&owner_token))
                .await
                .1,
            json!({"requests": []})
        );
        assert_eq!(
            call("GET", "/api/consent/count", Some(&other_token))
                .await
                .1,
            json!({"count":0})
        );
        assert_eq!(
            call("GET", &request_path, Some(&owner_token)).await.0,
            StatusCode::OK
        );
        for (method, path) in [
            ("GET", "/api/consent/pending/workflow:run".to_owned()),
            (
                "POST",
                "/api/consent/pending/workflow:run/approve-all".to_owned(),
            ),
            ("POST", format!("{request_path}/approve-all")),
        ] {
            assert_eq!(
                call(method, &path, Some(&owner_token)).await.0,
                StatusCode::NOT_FOUND,
                "{path}"
            );
        }
        let request_id = id.clone();
        assert!(
            !tokio::task::spawn_blocking(move || {
                routes.decide(&owner.id, &request_id, true, None).unwrap()
            })
            .await
            .unwrap()
        );
        assert_eq!(manager.pending_count(), 1);
        let (status, body) = call("POST", &approve_path, Some(&owner_token)).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body, json!({"ok":true,"decision":"approved"}));
        assert!(pending.wait().await.unwrap().approved);
        assert_eq!(manager.pending_count(), 0);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn composed_batch_claim_only_approves_for_the_session_owner() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE sessions(id TEXT PRIMARY KEY, user_id TEXT); CREATE TABLE agent_threads(id TEXT PRIMARY KEY, user_id TEXT); INSERT INTO sessions VALUES('session','owner');").unwrap();
        let worker = DatabaseWorker::new(db, NonZeroU16::new(2).unwrap()).unwrap();
        let auth = AuthState::from_worker(worker, "test-secret".into()).unwrap();
        let manager = ConsentManager::default();
        let handles: Vec<_> = (0..3)
            .map(|n| {
                manager
                    .request_consent(RequestConsent {
                        action_id: format!("action-{n}"),
                        tool_name: "tool".into(),
                        summary: "test".into(),
                        preview: Default::default(),
                        risk: Risk::High,
                        policy: ConsentRequestPolicy {
                            consent_level: ConsentLevel::Always,
                            description: "test".into(),
                            known_tool: true,
                            source: PolicySource::Profile,
                        },
                        session_id: "session".into(),
                        timeout_ms: Some(10_000.0),
                    })
                    .unwrap()
            })
            .collect();
        let batch = composed_consent_routes(&auth, manager.clone())
            .batch_claim
            .unwrap();
        let run = |user: &'static str| {
            let batch = batch.clone();
            async move {
                tokio::task::spawn_blocking(move || batch(user, "session", None))
                    .await
                    .unwrap()
                    .unwrap()
            }
        };
        assert!(run("intruder").await.is_empty());
        assert_eq!(manager.pending_count(), 3);
        let mut ids = run("owner").await;
        ids.sort();
        let mut expected: Vec<_> = handles.iter().map(|h| h.id.clone()).collect();
        expected.sort();
        assert_eq!(ids, expected);
        assert_eq!(manager.pending_count(), 0);
        assert!(run("owner").await.is_empty());
    }
}
