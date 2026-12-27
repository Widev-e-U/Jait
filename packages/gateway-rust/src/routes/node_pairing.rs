//! Terminal device approval. The browser authorizes the request and only the
//! terminal's polling secret can retrieve the resulting credentials.
use aws_lc_rs::hmac;
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Path, State},
    http::{HeaderMap, header},
    response::Response,
    routing::{get, post},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde::Deserialize;
use serde_json::{Value, json};
use subtle::ConstantTimeEq;

use crate::{
    routes::auth::{self, AuthState, Error},
    security::http_auth::extract_bearer_token,
    services::{
        node_credentials::{NodeCredentialsService, digest, ensure_terminal_chat_schema},
        node_permissions::{
            NodeCapability, NodeHello, PairedNodeReservation, approve_terminal_node,
            is_allowed_device_name, normalize_device_name,
        },
        node_state_manager::NodePlatform,
    },
};

const REQUEST_SECONDS: i64 = 10 * 60;
const MAX_REQUESTS: u32 = 2048;
const MAX_CONFIRMATION_ATTEMPTS: u32 = 5;
const SUPPORTED_CAPABILITIES: [NodeCapability; 2] =
    [NodeCapability::Filesystem, NodeCapability::Terminal];

pub(crate) fn router(auth: AuthState) -> Router {
    Router::new()
        .route("/api/nodes/pairing", post(start))
        .route("/api/nodes/pairing/{id}", get(details).post(decide))
        .route("/api/nodes/pairing/{id}/poll", post(poll))
        .layer(DefaultBodyLimit::max(16 * 1024))
        .with_state(auth)
}

pub(crate) fn ensure_schema(db: &Connection) -> rusqlite::Result<()> {
    ensure_terminal_chat_schema(db)?;
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS rust_terminal_node_pairings (
            request_id TEXT PRIMARY KEY,
            node_id TEXT NOT NULL,
            name TEXT NOT NULL,
            platform TEXT NOT NULL,
            project_path TEXT,
            capabilities TEXT NOT NULL,
            expires_at INTEGER NOT NULL,
            poll_hash TEXT NOT NULL,
            code_hash TEXT NOT NULL,
            node_hash TEXT NOT NULL,
            chat_hash TEXT NOT NULL,
            status TEXT NOT NULL DEFAULT 'pending',
            owner_id TEXT,
            attempts INTEGER NOT NULL DEFAULT 0
        );
        CREATE INDEX IF NOT EXISTS rust_terminal_node_pairings_expiry
            ON rust_terminal_node_pairings(expires_at)",
    )
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct StartRequest {
    id: String,
    name: String,
    platform: NodePlatform,
    #[serde(default)]
    project_path: Option<String>,
    capabilities: Vec<NodeCapability>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Decision {
    approve: bool,
    confirmation_code: String,
    #[serde(default)]
    permissions: Vec<NodeCapability>,
}

struct Credentials {
    node: String,
    chat: String,
}

fn derive_credentials(poll_token: &str) -> Credentials {
    let key = hmac::Key::new(hmac::HMAC_SHA256, poll_token.as_bytes());
    let derive = |label: &[u8]| URL_SAFE_NO_PAD.encode(hmac::sign(&key, label).as_ref());
    Credentials {
        node: format!("jait-node-{}", derive(b"jait:terminal-node:registration")),
        chat: format!("jait-terminal-chat-{}", derive(b"jait:terminal-node:chat")),
    }
}

fn confirmation_hash(key: &str, request_id: &str, code: &str) -> String {
    let key = hmac::Key::new(hmac::HMAC_SHA256, key.as_bytes());
    let message = format!("jait:terminal-node:confirm:{request_id}:{code}");
    hex::encode(hmac::sign(&key, message.as_bytes()).as_ref())
}

fn reply(status: u16, body: Value) -> Response {
    let mut response = auth::response(status, body);
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
    response
}

fn fail(status: u16, error: &'static str) -> Response {
    reply(status, json!({ "error": error }))
}

fn not_found() -> Response {
    fail(404, "PAIRING_REQUEST_NOT_FOUND")
}

fn internal(error: Error) -> Response {
    eprintln!("[terminal-node-pairing] {error}");
    fail(500, "PAIRING_FAILED")
}

async fn start(
    State(auth): State<AuthState>,
    headers: HeaderMap,
    Json(mut request): Json<StartRequest>,
) -> Response {
    if !auth.origin_allowed(&headers) {
        return fail(403, "ORIGIN_FORBIDDEN");
    }
    request.name = normalize_device_name(&request.name);
    if request.id.is_empty()
        || request.id.len() > 128
        || request.id == crate::runtime::node_ws::GATEWAY_NODE_ID
        || !request
            .id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
        || !is_allowed_device_name(&request.name)
        || request.project_path.as_ref().is_some_and(|path| {
            path.trim().is_empty() || path.len() > 4096 || path.chars().any(char::is_control)
        })
        || request.capabilities.len() > SUPPORTED_CAPABILITIES.len()
        || request
            .capabilities
            .iter()
            .any(|grant| !SUPPORTED_CAPABILITIES.contains(grant))
    {
        return fail(400, "INVALID_DEVICE");
    }
    request.capabilities.sort_unstable();
    request.capabilities.dedup();

    let mut random = [0; 36];
    if let Err(error) = getrandom::fill(&mut random) {
        return internal(error.into());
    }
    let poll_token = format!("jait-pair-{}", URL_SAFE_NO_PAD.encode(&random[..32]));
    let code =
        u32::from_be_bytes(random[32..].try_into().expect("four random bytes")) % 100_000_000;
    let code = format!("{code:08}");
    let request_id = uuid::Uuid::new_v4().to_string();
    let poll_hash = digest(&poll_token);
    let code_hash = confirmation_hash(&auth.signing_secret(), &request_id, &code);
    let creds = derive_credentials(&poll_token);
    let store_id = request_id.clone();
    let result = auth
        .with_database(move |db| {
            let tx = Transaction::new_unchecked(db, TransactionBehavior::Immediate)?;
            let now = chrono::Utc::now().timestamp();
            let expires_at = now + REQUEST_SECONDS;
            tx.execute(
                "DELETE FROM rust_terminal_node_pairings WHERE expires_at <= ?",
                [now],
            )?;
            let count = tx.query_row(
                "SELECT COUNT(*) FROM rust_terminal_node_pairings",
                [],
                |row| row.get::<_, u32>(0),
            )?;
            if count >= MAX_REQUESTS {
                tx.commit()?;
                return Ok(None);
            }
            let platform = serde_json::to_value(request.platform)?;
            tx.execute(
                "INSERT INTO rust_terminal_node_pairings
             (request_id, node_id, name, platform, project_path, capabilities, expires_at,
              poll_hash, code_hash, node_hash, chat_hash)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                params![
                    store_id,
                    request.id,
                    request.name,
                    platform.as_str(),
                    request.project_path,
                    serde_json::to_string(&request.capabilities)?,
                    expires_at,
                    poll_hash,
                    code_hash,
                    digest(&creds.node),
                    digest(&creds.chat)
                ],
            )?;
            tx.commit()?;
            Ok(Some(expires_at))
        })
        .await;
    match result {
        Ok(Some(expires_at)) => reply(
            201,
            json!({
                "requestId": request_id,
                "pollToken": poll_token,
                "confirmationCode": code,
                "expiresAt": expires_at,
            }),
        ),
        Ok(None) => fail(429, "PAIRING_QUEUE_FULL"),
        Err(error) => internal(error),
    }
}

async fn details(
    State(auth): State<AuthState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match auth::require_user(&auth, &headers).await {
        Ok(user) => user,
        Err(response) => return *response,
    };
    let result = auth
        .with_read_database(move |db| {
            let record = db
                .query_row(
                    "SELECT node_id, name, platform, project_path, capabilities, status, expires_at
             FROM rust_terminal_node_pairings
             WHERE request_id = ? AND expires_at > ? AND (owner_id IS NULL OR owner_id = ?)",
                    params![id, chrono::Utc::now().timestamp(), user.id],
                    |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, String>(2)?,
                            row.get::<_, Option<String>>(3)?,
                            row.get::<_, String>(4)?,
                            row.get::<_, String>(5)?,
                            row.get::<_, i64>(6)?,
                        ))
                    },
                )
                .optional()?;
            let Some((node_id, name, platform, project_path, capabilities, status, expires_at)) =
                record
            else {
                return Ok(None);
            };
            Ok(Some(json!({
                "requestId": id,
                "id": node_id,
                "name": name,
                "platform": platform,
                "projectPath": project_path,
                "capabilities": serde_json::from_str::<Vec<NodeCapability>>(&capabilities)?,
                "status": status,
                "expiresAt": expires_at,
            })))
        })
        .await;
    match result {
        Ok(Some(record)) => reply(200, record),
        Ok(None) => not_found(),
        Err(error) => internal(error),
    }
}

enum DecisionResult {
    Missing,
    AlreadyDecided,
    BadCode,
    InvalidPermissions,
    UnavailableIdentity,
    DuplicateName,
    Approved,
    Denied,
}

fn apply_decision(
    db: &Connection,
    id: &str,
    user_id: &str,
    code_hash: &str,
    decision: Decision,
) -> Result<DecisionResult, Error> {
    let tx = Transaction::new_unchecked(db, TransactionBehavior::Immediate)?;
    let record = tx
        .query_row(
            "SELECT node_id, name, platform, capabilities, status, code_hash,
                node_hash, chat_hash, attempts
         FROM rust_terminal_node_pairings
         WHERE request_id = ? AND expires_at > ? AND (owner_id IS NULL OR owner_id = ?)",
            params![id, chrono::Utc::now().timestamp(), user_id],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, String>(6)?,
                    row.get::<_, String>(7)?,
                    row.get::<_, u32>(8)?,
                ))
            },
        )
        .optional()?;
    let Some((
        node_id,
        name,
        platform,
        capabilities,
        status,
        expected_code,
        node_hash,
        chat_hash,
        attempts,
    )) = record
    else {
        return Ok(DecisionResult::Missing);
    };
    if status != "pending" {
        return Ok(DecisionResult::AlreadyDecided);
    }
    if attempts >= MAX_CONFIRMATION_ATTEMPTS
        || !bool::from(code_hash.as_bytes().ct_eq(expected_code.as_bytes()))
    {
        if attempts < MAX_CONFIRMATION_ATTEMPTS {
            tx.execute(
                "UPDATE rust_terminal_node_pairings SET attempts = attempts + 1 WHERE request_id = ?",
                [id],
            )?;
            tx.commit()?;
        }
        return Ok(DecisionResult::BadCode);
    }

    let outcome = if decision.approve {
        let capabilities = serde_json::from_str::<Vec<NodeCapability>>(&capabilities)?;
        if decision.permissions.len() > capabilities.len()
            || decision
                .permissions
                .iter()
                .any(|grant| !capabilities.contains(grant))
        {
            return Ok(DecisionResult::InvalidPermissions);
        }
        let hello = NodeHello {
            id: node_id,
            name: Some(name),
            platform: Some(platform),
            role: Some("remote".into()),
        };
        match approve_terminal_node(&tx, &hello, user_id, &decision.permissions)? {
            PairedNodeReservation::Forbidden => return Ok(DecisionResult::UnavailableIdentity),
            PairedNodeReservation::NameTaken => return Ok(DecisionResult::DuplicateName),
            PairedNodeReservation::Registered => {}
        }
        if !NodeCredentialsService::store_terminal_pairing(
            &tx, &hello.id, user_id, &node_hash, &chat_hash,
        )? {
            return Ok(DecisionResult::UnavailableIdentity);
        }
        ("approved", DecisionResult::Approved)
    } else {
        ("denied", DecisionResult::Denied)
    };
    tx.execute(
        "UPDATE rust_terminal_node_pairings SET status = ?, owner_id = ? WHERE request_id = ?",
        params![outcome.0, user_id, id],
    )?;
    tx.commit()?;
    Ok(outcome.1)
}

async fn decide(
    State(auth): State<AuthState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(decision): Json<Decision>,
) -> Response {
    let user = match auth::require_user(&auth, &headers).await {
        Ok(user) => user,
        Err(response) => return *response,
    };
    if decision.confirmation_code.len() != 8
        || !decision
            .confirmation_code
            .bytes()
            .all(|byte| byte.is_ascii_digit())
    {
        return fail(400, "INVALID_CONFIRMATION_CODE");
    }
    let hash = confirmation_hash(&auth.signing_secret(), &id, &decision.confirmation_code);
    match auth
        .with_database(move |db| apply_decision(db, &id, &user.id, &hash, decision))
        .await
    {
        Ok(DecisionResult::Missing) => not_found(),
        Ok(DecisionResult::AlreadyDecided) => fail(409, "PAIRING_ALREADY_DECIDED"),
        Ok(DecisionResult::BadCode) => fail(403, "PAIRING_CODE_MISMATCH"),
        Ok(DecisionResult::InvalidPermissions) => fail(400, "INVALID_DEVICE_PERMISSIONS"),
        Ok(DecisionResult::UnavailableIdentity) => fail(409, "DEVICE_ID_UNAVAILABLE"),
        Ok(DecisionResult::DuplicateName) => fail(409, "DEVICE_NAME_TAKEN"),
        Ok(DecisionResult::Approved) => reply(200, json!({ "status": "approved" })),
        Ok(DecisionResult::Denied) => reply(200, json!({ "status": "denied" })),
        Err(error) => internal(error),
    }
}

async fn poll(
    State(auth): State<AuthState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let Some(token) = extract_bearer_token(
        headers
            .get(header::AUTHORIZATION)
            .and_then(|value| value.to_str().ok()),
    )
    .filter(|token| {
        token
            .strip_prefix("jait-pair-")
            .is_some_and(|secret| secret.len() == 43)
    }) else {
        return not_found();
    };
    let poll_hash = digest(token);
    let creds = derive_credentials(token);
    let result = auth
        .with_read_database(move |db| {
            let record = db
                .query_row(
                    "SELECT status, node_hash FROM rust_terminal_node_pairings
             WHERE request_id = ? AND poll_hash = ? AND expires_at > ?",
                    params![id, poll_hash, chrono::Utc::now().timestamp()],
                    |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
                )
                .optional()?;
            let Some((status, node_hash)) = record else {
                return Ok(None);
            };
            if status != "approved" {
                return Ok(Some(json!({ "status": status })));
            }
            if NodeCredentialsService::new(Some(db))
                .resolve_active_hash(&node_hash)?
                .is_none()
            {
                return Ok(None);
            }
            Ok(Some(
                json!({ "status": status, "credential": creds.node, "chatToken": creds.chat }),
            ))
        })
        .await;
    match result {
        Ok(Some(record)) => reply(200, record),
        Ok(None) => not_found(),
        Err(error) => internal(error),
    }
}
