//! Consent routes over the queue the settings chat's executor waits on.
//!
//! A user may only see and decide consents for sessions they own, and every decision is
//! written to the log. A failed ownership lookup denies access.
use crate::{
    routes::{
        auth::AuthState,
        consent::{
            ConsentAudit, ConsentBatchClaim, ConsentClaim, ConsentOriginWorkflows,
            ConsentOwnership, ConsentRoutes, ConsentScopedClaim, ToolApprovalOption,
        },
    },
    runtime::blocking::BlockingLane,
    security::{
        consent_manager::{ConsentManager, DecisionVia, finalize_decision_batch},
        control_access::{
            REPOSITORY_GENERATION_CONSENT_PREFIX, SqliteConsentOwnership,
            claim_owned_consent_batch, claim_owned_consent_with_scope,
            owns_workflow_consent_session, repository_generation_consent_owner,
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
