//! Native production `ChannelHost` backed by SQLite `channels` persistence and
//! native channel connectors (Telegram, Microsoft Teams). Never starts a connector during construction.

use crate::{
    db::worker::DatabaseWorker,
    integrations::{
        channel_contracts::{
            ChannelCommandDescriptor, ChannelConfig, ChannelConnector, ChannelConnectorEvents,
            ChannelPairOptions, ChannelPairing, ChannelStatus, ChannelStatusDetail,
        },
        msteams::{
            TeamsConnector, TeamsHost, TeamsListener, TeamsOutboundAuthority, bearer_token,
            is_allowed_service_url, send_authorized_activity,
        },
        msteams_auth::{self, TeamsDiscoveryAuthority},
        telegram::{
            TelegramAction, TelegramAuthority, TelegramConnector, TelegramHttpTransport,
            TelegramOptions, TelegramTransport,
        },
    },
    routes::{
        auth::AuthState,
        channels::{
            ChannelError, ChannelFields, ChannelHost, ChannelRecord, ChannelResult, ManagedChannel,
        },
    },
    time::default_clock,
};
use base64::Engine as _;
use futures_util::{StreamExt, future::BoxFuture};
use serde::Serialize;
use serde_json::{
    Map, Value,
    value::{RawValue, to_raw_value},
};
use std::{
    collections::{BTreeMap, HashMap},
    net::{IpAddr, SocketAddr},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::sync::{mpsc, watch};

const MAX_TELEGRAM_BODY: usize = 2 * 1024 * 1024;
const MAX_TEAMS_JWKS_BODY: usize = 256 * 1024;
const DEFAULT_MSTEAMS_HOST: &str = "127.0.0.1";
const DEFAULT_MSTEAMS_PORT: u16 = 3978;
const DEFAULT_MSTEAMS_PATH: &str = "/api/messages";

fn normalize_sender_id(sender_id: &str) -> String {
    sender_id
        .split('@')
        .next()
        .unwrap_or("")
        .split(':')
        .next()
        .unwrap_or("")
        .chars()
        .filter(char::is_ascii_digit)
        .collect()
}

fn raw(value: impl Serialize) -> Box<RawValue> {
    to_raw_value(&value).expect("serializable channel JSON")
}

struct LoopbackTelegramTransport {
    base: String,
    client: reqwest::Client,
}

impl LoopbackTelegramTransport {
    fn new(raw_base: &str) -> Result<Self, String> {
        let base = raw_base.trim().trim_end_matches('/').to_owned();
        let parsed = url::Url::parse(&base)
            .map_err(|error| format!("Invalid Telegram API base: {error}"))?;
        let is_loopback = matches!(parsed.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"));
        if parsed.scheme() != "http" || !is_loopback {
            return Err(
                "JAIT_TELEGRAM_API_BASE must be a loopback http:// URL for local testing".into(),
            );
        }
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .connect_timeout(Duration::from_secs(3))
            .build()
            .map_err(|error| format!("Telegram loopback HTTP client failed: {error}"))?;
        Ok(Self { base, client })
    }
}

impl TelegramTransport for LoopbackTelegramTransport {
    fn request(
        &self,
        token: String,
        method: &'static str,
        body: Option<Value>,
        budget: Duration,
    ) -> BoxFuture<'_, Result<Value, String>> {
        let base = self.base.clone();
        let client = self.client.clone();
        Box::pin(async move {
            if token.is_empty()
                || token.len() > 1024
                || !token
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_:".contains(&b))
            {
                return Err("Invalid Telegram credential".into());
            }
            if !matches!(
                method,
                "getMe"
                    | "getUpdates"
                    | "sendMessage"
                    | "editMessageText"
                    | "setMyCommands"
                    | "sendChatAction"
                    | "answerCallbackQuery"
                    | "editMessageReplyMarkup"
            ) {
                return Err("Unsupported Telegram operation".into());
            }
            let url = format!("{base}/bot{token}/{method}");
            let request = if let Some(body) = body {
                client.post(url).timeout(budget).json(&body)
            } else {
                client.get(url).timeout(budget)
            };
            let response = request
                .send()
                .await
                .map_err(|_| "Telegram request failed")?;
            let mut stream = response.bytes_stream();
            let mut bytes = Vec::new();
            while let Some(chunk) = stream.next().await {
                let chunk = chunk.map_err(|_| "Telegram response failed")?;
                if bytes.len().saturating_add(chunk.len()) > MAX_TELEGRAM_BODY {
                    return Err("Telegram response too large".into());
                }
                bytes.extend_from_slice(&chunk);
            }
            serde_json::from_slice(&bytes).map_err(|_| "Invalid Telegram response".into())
        })
    }
}

struct TeamsDiscoveryAllowlist;

impl TeamsDiscoveryAuthority for TeamsDiscoveryAllowlist {
    fn authorize(&self, url: String) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async move {
            let parsed = url::Url::parse(&url).map_err(|_| "Invalid Teams URL".to_string())?;
            if parsed.scheme() == "https"
                && matches!(
                    parsed.host_str(),
                    Some("login.botframework.com" | "login.microsoftonline.com")
                )
            {
                Ok(())
            } else {
                Err("Blocked Teams discovery host".into())
            }
        })
    }
}

struct TeamsOutboundAllowlist;

impl TeamsOutboundAuthority for TeamsOutboundAllowlist {
    fn authorize(&self, url: String, conversation: String) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async move {
            if !conversation.trim().is_empty() && is_allowed_service_url(&url) {
                Ok(())
            } else {
                Err("Blocked Teams outbound destination".into())
            }
        })
    }
}

fn parse_loopback_jwks_url(raw: &str) -> Result<url::Url, String> {
    let trimmed = raw.trim();
    let parsed = url::Url::parse(trimmed)
        .map_err(|error| format!("Invalid JAIT_MSTEAMS_JWKS_URL: {error}"))?;
    let is_loopback = matches!(parsed.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"));
    if parsed.scheme() != "http" || !is_loopback {
        return Err(
            "JAIT_MSTEAMS_JWKS_URL must be a loopback http:// URL for local testing".into(),
        );
    }
    Ok(parsed)
}

fn peek_jwt_issuer(token: &str) -> Result<String, String> {
    let mut parts = token.split('.');
    let _header = parts
        .next()
        .ok_or_else(|| "Invalid Teams token".to_string())?;
    let payload = parts
        .next()
        .ok_or_else(|| "Invalid Teams token".to_string())?;
    let _sig = parts
        .next()
        .ok_or_else(|| "Invalid Teams token".to_string())?;
    if parts.next().is_some() || payload.len() > 16_384 {
        return Err("Invalid Teams token".into());
    }
    let decoded = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(payload)
        .map_err(|_| "Invalid Teams token".to_string())?;
    let claims: Value =
        serde_json::from_slice(&decoded).map_err(|_| "Invalid Teams token".to_string())?;
    claims
        .get("iss")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .filter(|iss| !iss.is_empty())
        .ok_or_else(|| "Unsupported Microsoft Teams token issuer".to_string())
}

struct NativeTeamsHost {
    app_id: String,
    app_password: String,
    tenant_id: String,
    loopback_jwks_url: Option<url::Url>,
    jwks_cache: Mutex<HashMap<String, Vec<u8>>>,
    cancel: watch::Receiver<bool>,
}

impl NativeTeamsHost {
    async fn fetch_loopback_jwks(url: &url::Url) -> Result<Vec<u8>, String> {
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .connect_timeout(Duration::from_secs(3))
            .timeout(Duration::from_secs(5))
            .build()
            .map_err(|_| "Teams JWKS client failed".to_string())?;
        let mut response = client
            .get(url.clone())
            .send()
            .await
            .map_err(|_| "Teams JWKS request failed".to_string())?;
        if !response.status().is_success() {
            return Err("Teams JWKS endpoint returned non-success status".into());
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| "Teams JWKS response failed".to_string())?
        {
            if bytes.len().saturating_add(chunk.len()) > MAX_TEAMS_JWKS_BODY {
                return Err("Teams JWKS response too large".into());
            }
            bytes.extend_from_slice(&chunk);
        }
        Ok(bytes)
    }
}

impl TeamsHost for NativeTeamsHost {
    fn start(&self) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async move {
            if self.app_id.is_empty() || self.app_password.is_empty() || self.tenant_id.is_empty() {
                return Err(
                    "MSTEAMS_APP_ID, MSTEAMS_APP_PASSWORD, and MSTEAMS_TENANT_ID are required"
                        .into(),
                );
            }
            Ok(())
        })
    }

    fn stop(&self) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async move {
            if let Ok(mut cache) = self.jwks_cache.lock() {
                cache.clear();
            }
            Ok(())
        })
    }

    fn verify(&self, authorization: String) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async move {
            let token = bearer_token(&authorization).ok_or_else(|| "Unauthorized".to_string())?;
            let issuer = peek_jwt_issuer(token)?;
            if msteams_auth::discovery_url(&issuer, &self.tenant_id).is_none() {
                return Err("Unsupported Microsoft Teams token issuer".into());
            }
            let cached = self
                .jwks_cache
                .lock()
                .ok()
                .and_then(|map| map.get(&issuer).cloned());
            let jwks = match cached {
                Some(bytes) => bytes,
                None => {
                    let fetched = match self.loopback_jwks_url.as_ref() {
                        Some(url) => Self::fetch_loopback_jwks(url).await?,
                        None => {
                            let authority = TeamsDiscoveryAllowlist;
                            msteams_auth::fetch_trusted_jwks(
                                &issuer,
                                &self.tenant_id,
                                &authority,
                                self.cancel.clone(),
                            )
                            .await?
                        }
                    };
                    if let Ok(mut map) = self.jwks_cache.lock() {
                        map.insert(issuer.clone(), fetched.clone());
                    }
                    fetched
                }
            };
            msteams_auth::verify_token(token, &self.app_id, &self.tenant_id, &issuer, &jwks)
        })
    }

    fn authorize_send(
        &self,
        conversation: String,
        _text: String,
    ) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async move {
            if conversation.trim().is_empty() {
                return Err("Invalid Teams conversation".into());
            }
            Ok(())
        })
    }

    fn send(
        &self,
        service_url: String,
        conversation: String,
        activity: Value,
    ) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async move {
            let authority = TeamsOutboundAllowlist;
            send_authorized_activity(
                &service_url,
                &conversation,
                &activity,
                &self.app_password,
                &authority,
                self.cancel.clone(),
            )
            .await
        })
    }
}

struct RunningTeams {
    connector: Arc<tokio::sync::Mutex<TeamsConnector>>,
    listener: TeamsListener,
    cancel: watch::Sender<bool>,
    inbound_task: tokio::task::JoinHandle<()>,
}

struct ManagedTeamsChannel {
    loopback_jwks_url: Option<url::Url>,
    running: tokio::sync::Mutex<Option<RunningTeams>>,
}

impl ManagedTeamsChannel {
    fn new(loopback_jwks_url: Option<url::Url>) -> Self {
        Self {
            loopback_jwks_url,
            running: tokio::sync::Mutex::new(None),
        }
    }

    fn field_str(fields: &ChannelFields, key: &str) -> Option<String> {
        fields
            .get(key)
            .and_then(|v| serde_json::from_str::<Value>(v.get()).ok())
            .and_then(|v| v.as_str().map(str::trim).map(str::to_owned))
            .filter(|s| !s.is_empty())
    }

    fn field_u16(fields: &ChannelFields, key: &str) -> Option<u16> {
        fields
            .get(key)
            .and_then(|v| serde_json::from_str::<Value>(v.get()).ok())
            .and_then(|v| {
                v.as_u64()
                    .and_then(|n| u16::try_from(n).ok())
                    .or_else(|| v.as_str().and_then(|s| s.trim().parse::<u16>().ok()))
            })
    }

    fn resolve_credentials(fields: &ChannelFields) -> Option<(String, String, String)> {
        let app_id = Self::field_str(fields, "appId")
            .or_else(|| std::env::var("MSTEAMS_APP_ID").ok())
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())?;
        let app_password = Self::field_str(fields, "appPassword")
            .or_else(|| std::env::var("MSTEAMS_APP_PASSWORD").ok())
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())?;
        let tenant_id = Self::field_str(fields, "tenantId")
            .or_else(|| std::env::var("MSTEAMS_TENANT_ID").ok())
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())?;
        Some((app_id, app_password, tenant_id))
    }

    fn resolve_bind(fields: &ChannelFields) -> Result<(SocketAddr, String), String> {
        let raw_host = Self::field_str(fields, "webhookHost")
            .or_else(|| std::env::var("MSTEAMS_WEBHOOK_HOST").ok())
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| DEFAULT_MSTEAMS_HOST.to_owned());
        let ip: IpAddr = if raw_host.eq_ignore_ascii_case("localhost") {
            IpAddr::from([127, 0, 0, 1])
        } else {
            raw_host
                .parse()
                .map_err(|_| format!("Invalid Microsoft Teams webhook host: {raw_host}"))?
        };
        let port = Self::field_u16(fields, "webhookPort")
            .or_else(|| {
                std::env::var("MSTEAMS_WEBHOOK_PORT")
                    .ok()
                    .and_then(|s| s.trim().parse::<u16>().ok())
            })
            .unwrap_or(DEFAULT_MSTEAMS_PORT);
        let raw_path = Self::field_str(fields, "webhookPath")
            .or_else(|| std::env::var("MSTEAMS_WEBHOOK_PATH").ok())
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| DEFAULT_MSTEAMS_PATH.to_owned());
        let path = if raw_path.starts_with('/') {
            raw_path
        } else {
            format!("/{raw_path}")
        };
        Ok((SocketAddr::new(ip, port), path))
    }

    async fn start(
        &self,
        events: Arc<ChannelConnectorEvents>,
        fields: &ChannelFields,
    ) -> Result<(), String> {
        let mut guard = self.running.lock().await;
        if guard.is_some() {
            return Ok(());
        }
        let Some((app_id, app_password, tenant_id)) = Self::resolve_credentials(fields) else {
            (events.on_status)(
                ChannelStatus::Error,
                Some(ChannelStatusDetail {
                    error: Some(
                        "MSTEAMS_APP_ID, MSTEAMS_APP_PASSWORD, and MSTEAMS_TENANT_ID are required"
                            .into(),
                    ),
                    ..Default::default()
                }),
            );
            return Ok(());
        };
        let (addr, path) = match Self::resolve_bind(fields) {
            Ok(bind) => bind,
            Err(error) => {
                (events.on_status)(
                    ChannelStatus::Error,
                    Some(ChannelStatusDetail {
                        error: Some(error),
                        ..Default::default()
                    }),
                );
                return Ok(());
            }
        };
        (events.on_status)(ChannelStatus::Connecting, None);
        let (cancel, cancel_rx) = watch::channel(false);
        let host = Arc::new(NativeTeamsHost {
            app_id: app_id.clone(),
            app_password,
            tenant_id,
            loopback_jwks_url: self.loopback_jwks_url.clone(),
            jwks_cache: Mutex::new(HashMap::new()),
            cancel: cancel_rx,
        });
        let mut connector = TeamsConnector::new(host, app_id);
        if let Err(error) = connector.start().await {
            (events.on_status)(
                ChannelStatus::Error,
                Some(ChannelStatusDetail {
                    error: Some(error),
                    ..Default::default()
                }),
            );
            return Ok(());
        }
        let connector = Arc::new(tokio::sync::Mutex::new(connector));
        let (tx, mut rx) = mpsc::channel(64);
        let listener = match TeamsListener::bind(addr, &path, Arc::clone(&connector), tx).await {
            Ok(listener) => listener,
            Err(error) => {
                let _ = connector.lock().await.stop().await;
                (events.on_status)(
                    ChannelStatus::Error,
                    Some(ChannelStatusDetail {
                        error: Some(error),
                        ..Default::default()
                    }),
                );
                return Ok(());
            }
        };
        let on_inbound = Arc::clone(&events.on_inbound);
        let inbound_task = tokio::spawn(async move {
            while let Some(message) = rx.recv().await {
                (on_inbound)(message);
            }
        });
        (events.on_status)(ChannelStatus::Connected, None);
        *guard = Some(RunningTeams {
            connector,
            listener,
            cancel,
            inbound_task,
        });
        Ok(())
    }

    async fn stop(&self) -> Result<(), String> {
        let active = self.running.lock().await.take();
        if let Some(active) = active {
            let _ = active.cancel.send(true);
            let _ = active.listener.stop().await;
            active.inbound_task.abort();
            let _ = active.inbound_task.await;
            let _ = active.connector.lock().await.stop().await;
        }
        Ok(())
    }
}

enum ChannelBackend {
    Telegram(Arc<TelegramConnector>),
    MsTeams(Arc<ManagedTeamsChannel>),
}

struct RegisteredChannel {
    id: String,
    label: String,
    backend: ChannelBackend,
    record: ChannelRecord,
}

pub struct NativeChannelHost {
    db: DatabaseWorker,
    channels: BTreeMap<String, RegisteredChannel>,
}

impl NativeChannelHost {
    async fn run_db_async<T, F>(&self, job: F) -> ChannelResult<T>
    where
        T: Send + 'static,
        F: FnOnce(&rusqlite::Connection) -> Result<T, String> + Send + 'static,
    {
        self.db
            .run(move |conn| job(conn).map_err(Box::<dyn std::error::Error + Send + Sync>::from))
            .await
            .map_err(|error| ChannelError::Message(error.to_string()))
    }

    fn run_db<T, F>(&self, job: F) -> ChannelResult<T>
    where
        T: Send + 'static,
        F: FnOnce(&rusqlite::Connection) -> Result<T, String> + Send + 'static,
    {
        let execute = || {
            self.db.run_blocking(move |conn| {
                job(conn).map_err(Box::<dyn std::error::Error + Send + Sync>::from)
            })
        };
        let result = if matches!(
            tokio::runtime::Handle::try_current().map(|handle| handle.runtime_flavor()),
            Ok(tokio::runtime::RuntimeFlavor::MultiThread)
        ) {
            tokio::task::block_in_place(execute)
        } else {
            execute()
        };
        result.map_err(|error| ChannelError::Message(error.to_string()))
    }

    fn decode_config_row(row: Option<(bool, String)>) -> ChannelResult<ChannelFields> {
        let Some((enabled, raw_config)) = row else {
            return Ok(ChannelFields::new());
        };
        let mut fields: ChannelFields = serde_json::from_str(&raw_config)
            .map_err(|error| ChannelError::Message(format!("Invalid channel config: {error}")))?;
        fields.insert("enabled".into(), raw(enabled));
        Ok(fields)
    }

    fn query_config_row(
        conn: &rusqlite::Connection,
        id: &str,
    ) -> Result<Option<(bool, String)>, String> {
        let mut stmt = conn
            .prepare("SELECT enabled, config FROM channels WHERE id = ?1")
            .map_err(|error| error.to_string())?;
        let mut rows = stmt.query([id]).map_err(|error| error.to_string())?;
        if let Some(row) = rows.next().map_err(|error| error.to_string())? {
            let enabled: i64 = row.get(0).map_err(|error| error.to_string())?;
            let config: String = row.get(1).map_err(|error| error.to_string())?;
            Ok(Some((enabled != 0, config)))
        } else {
            Ok(None)
        }
    }

    fn merge_config(
        mut merged: ChannelFields,
        patch: ChannelFields,
    ) -> ChannelResult<(ChannelFields, bool, String)> {
        for (key, value) in patch {
            merged.insert(key, value);
        }
        let enabled = merged
            .get("enabled")
            .and_then(|value| serde_json::from_str::<Value>(value.get()).ok())
            .and_then(|value| value.as_bool())
            .unwrap_or(false);
        let mut stored = merged.clone();
        stored.remove("enabled");
        let serialized = serde_json::to_string(&stored)
            .map_err(|error| ChannelError::Message(error.to_string()))?;
        Ok((merged, enabled, serialized))
    }

    async fn read_config_async(&self, id: &str) -> ChannelResult<ChannelFields> {
        let id = id.to_owned();
        let row = self
            .run_db_async(move |conn| Self::query_config_row(conn, &id))
            .await?;
        Self::decode_config_row(row)
    }

    async fn write_config_async(
        &self,
        id: &str,
        patch: ChannelFields,
    ) -> ChannelResult<ChannelFields> {
        let current = self.read_config_async(id).await?;
        let (merged, enabled, serialized) = Self::merge_config(current, patch)?;
        let id_owned = id.to_owned();
        let updated_at = chrono::Utc::now().to_rfc3339();
        self.run_db_async(move |conn| {
            conn.execute(
                "INSERT INTO channels (id, enabled, config, updated_at) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(id) DO UPDATE SET
                   enabled = excluded.enabled,
                   config = excluded.config,
                   updated_at = excluded.updated_at",
                rusqlite::params![id_owned, i64::from(enabled), serialized, updated_at],
            )
            .map_err(|error| error.to_string())?;
            Ok(())
        })
        .await?;
        Ok(merged)
    }

    fn read_config_sync(&self, id: &str) -> ChannelResult<ChannelFields> {
        let id = id.to_owned();
        let row = self.run_db(move |conn| Self::query_config_row(conn, &id))?;
        Self::decode_config_row(row)
    }

    fn write_config_sync(&self, id: &str, patch: ChannelFields) -> ChannelResult<ChannelFields> {
        let current = self.read_config_sync(id)?;
        let (merged, enabled, serialized) = Self::merge_config(current, patch)?;
        let id_owned = id.to_owned();
        let updated_at = chrono::Utc::now().to_rfc3339();
        self.run_db(move |conn| {
            conn.execute(
                "INSERT INTO channels (id, enabled, config, updated_at) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(id) DO UPDATE SET
                   enabled = excluded.enabled,
                   config = excluded.config,
                   updated_at = excluded.updated_at",
                rusqlite::params![id_owned, i64::from(enabled), serialized, updated_at],
            )
            .map_err(|error| error.to_string())?;
            Ok(())
        })?;
        Ok(merged)
    }

    fn record_pairing(&self, id: &str, pairing: &ChannelPairing) {
        let sender_id = pairing.sender_id.trim();
        if sender_id.is_empty() {
            return;
        }
        let Ok(current) = self.read_config_sync(id) else {
            return;
        };
        let mut existing: Vec<String> = current
            .get("allowedSenders")
            .and_then(|v| serde_json::from_str::<Vec<String>>(v.get()).ok())
            .unwrap_or_default();
        let normalized = normalize_sender_id(sender_id);
        if existing
            .iter()
            .any(|candidate| normalize_sender_id(candidate) == normalized)
        {
            return;
        }
        existing.push(sender_id.to_owned());
        let mut patch = ChannelFields::new();
        patch.insert("allowedSenders".into(), raw(existing));
        let _ = self.write_config_sync(id, patch);
    }

    fn channel(&self, id: &str) -> ChannelResult<&RegisteredChannel> {
        self.channels
            .get(id)
            .ok_or_else(|| ChannelError::Message(format!("Channel '{id}' not found")))
    }

    /// Auto-start every persisted channel marked `enabled` (Node `ChannelManager.startEnabled`).
    pub async fn start_enabled(&self) {
        let ids: Vec<String> = self.channels.keys().cloned().collect();
        for id in ids {
            let enabled = self
                .read_config_async(&id)
                .await
                .ok()
                .and_then(|fields| fields.get("enabled").cloned())
                .and_then(|v| serde_json::from_str::<Value>(v.get()).ok())
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            if enabled {
                let _ = self.start(id, ChannelPairOptions::default()).await;
            }
        }
    }

    /// Best-effort connector shutdown on gateway stop without clearing persisted `enabled`.
    pub async fn shutdown(&self) {
        for entry in self.channels.values() {
            match &entry.backend {
                ChannelBackend::Telegram(connector) => {
                    let _ = connector.stop_connector().await;
                }
                ChannelBackend::MsTeams(teams) => {
                    let _ = teams.stop().await;
                }
            }
            if let Ok(mut guard) = entry.record.lock() {
                guard.status = ChannelStatus::Stopped;
                guard.detail.clear();
            }
        }
    }
}

fn detail_to_map(detail: Option<ChannelStatusDetail>) -> Map<String, Value> {
    let mut map = Map::new();
    if let Some(detail) = detail {
        if let Some(qr) = detail.qr {
            map.insert("qr".into(), Value::String(qr));
        }
        if let Some(link) = detail.link {
            map.insert("link".into(), Value::String(link));
        }
        if let Some(expires_at) = detail.expires_at {
            map.insert("expiresAt".into(), Value::String(expires_at));
        }
        if let Some(error) = detail.error {
            map.insert("error".into(), Value::String(error));
        }
    }
    map
}

fn parse_channel_config(fields: &ChannelFields) -> ChannelConfig {
    serde_json::to_value(fields)
        .ok()
        .and_then(|value| serde_json::from_value::<ChannelConfig>(value).ok())
        .unwrap_or_default()
}

fn default_command_menu() -> Vec<ChannelCommandDescriptor> {
    vec![
        ChannelCommandDescriptor {
            name: "new".into(),
            description: "Start a fresh conversation".into(),
        },
        ChannelCommandDescriptor {
            name: "status".into(),
            description: "Show current assistant status".into(),
        },
        ChannelCommandDescriptor {
            name: "help".into(),
            description: "List available commands".into(),
        },
    ]
}

impl ChannelHost for NativeChannelHost {
    fn list(&self) -> ChannelResult<Vec<ChannelFields>> {
        let mut rows = Vec::with_capacity(self.channels.len());
        for entry in self.channels.values() {
            let config = self.read_config_sync(&entry.id)?;
            let enabled = config
                .get("enabled")
                .and_then(|v| serde_json::from_str::<Value>(v.get()).ok())
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let managed = entry
                .record
                .lock()
                .expect("channel record poisoned")
                .clone();
            let qr = managed
                .detail
                .get("qr")
                .filter(|v| !v.is_null())
                .cloned()
                .or_else(|| match &entry.backend {
                    ChannelBackend::Telegram(connector) => {
                        connector.current_qr().map(Value::String)
                    }
                    ChannelBackend::MsTeams(_) => None,
                })
                .unwrap_or(Value::Null);
            let link = managed.detail.get("link").cloned().unwrap_or(Value::Null);
            let expires_at = managed
                .detail
                .get("expiresAt")
                .cloned()
                .unwrap_or(Value::Null);
            let mut row = ChannelFields::new();
            row.insert("id".into(), raw(&entry.id));
            row.insert("label".into(), raw(&entry.label));
            row.insert("status".into(), raw(managed.status));
            row.insert("enabled".into(), raw(enabled));
            row.insert("qr".into(), raw(qr));
            row.insert("link".into(), raw(link));
            row.insert("expiresAt".into(), raw(expires_at));
            row.insert("config".into(), raw(config));
            rows.push(row);
        }
        Ok(rows)
    }

    fn get(&self, id: &str) -> ChannelResult<Option<ChannelRecord>> {
        Ok(self.channels.get(id).map(|entry| Arc::clone(&entry.record)))
    }

    fn config(&self, id: &str) -> ChannelResult<ChannelFields> {
        let _ = self.channel(id)?;
        self.read_config_sync(id)
    }

    fn set_config(&self, id: &str, patch: ChannelFields) -> ChannelResult<ChannelFields> {
        let _ = self.channel(id)?;
        self.write_config_sync(id, patch)
    }

    fn current_qr(&self, id: &str) -> ChannelResult<Value> {
        Ok(self
            .channels
            .get(id)
            .and_then(|entry| match &entry.backend {
                ChannelBackend::Telegram(connector) => connector.current_qr(),
                ChannelBackend::MsTeams(_) => None,
            })
            .map(Value::String)
            .unwrap_or(Value::Null))
    }

    fn setup(&self, id: String) -> BoxFuture<'_, ChannelResult<Option<Value>>> {
        Box::pin(async move {
            let entry = self.channel(&id)?;
            match &entry.backend {
                ChannelBackend::Telegram(connector) => {
                    let guide = connector
                        .setup()
                        .await
                        .map_err(|error| ChannelError::Message(error.message))?;
                    let value = serde_json::to_value(guide)
                        .map_err(|error| ChannelError::Message(error.to_string()))?;
                    Ok(Some(value))
                }
                ChannelBackend::MsTeams(_) => Ok(None),
            }
        })
    }

    fn start(&self, id: String, options: ChannelPairOptions) -> BoxFuture<'_, ChannelResult<()>> {
        Box::pin(async move {
            let entry = self.channel(&id)?;
            let mut enable_patch = ChannelFields::new();
            enable_patch.insert("enabled".into(), raw(true));
            let current_fields = self.write_config_async(&id, enable_patch).await?;
            {
                let status = entry.record.lock().expect("channel record poisoned").status;
                if matches!(
                    status,
                    ChannelStatus::Connected | ChannelStatus::Connecting | ChannelStatus::Qr
                ) {
                    return Ok(());
                }
            }
            let record = Arc::clone(&entry.record);
            let db = self.db.clone();
            let channel_id = id.clone();
            let events = Arc::new(ChannelConnectorEvents {
                on_inbound: Arc::new(|_msg| {}),
                on_status: Arc::new(move |status, detail| {
                    if let Ok(mut guard) = record.lock() {
                        guard.status = status;
                        guard.detail = detail_to_map(detail);
                    }
                }),
                on_paired: Some(Arc::new(move |pairing| {
                    let host = NativeChannelHost {
                        db: db.clone(),
                        channels: BTreeMap::new(),
                    };
                    host.record_pairing(&channel_id, &pairing);
                })),
            });
            match &entry.backend {
                ChannelBackend::Telegram(connector) => {
                    let config = parse_channel_config(&current_fields);
                    connector
                        .start_connector(events, config, Some(options))
                        .await
                        .map_err(|error| ChannelError::Message(error.message))?;
                    if let Some(menu_future) = connector.set_command_menu(default_command_menu()) {
                        let _ = menu_future.await;
                    }
                }
                ChannelBackend::MsTeams(teams) => {
                    teams
                        .start(events, &current_fields)
                        .await
                        .map_err(ChannelError::Message)?;
                }
            }
            Ok(())
        })
    }

    fn stop(&self, id: String) -> BoxFuture<'_, ChannelResult<()>> {
        Box::pin(async move {
            let entry = self.channel(&id)?;
            let mut disable_patch = ChannelFields::new();
            disable_patch.insert("enabled".into(), raw(false));
            self.write_config_async(&id, disable_patch).await?;
            match &entry.backend {
                ChannelBackend::Telegram(connector) => {
                    connector
                        .stop_connector()
                        .await
                        .map_err(|error| ChannelError::Message(error.message))?;
                }
                ChannelBackend::MsTeams(teams) => {
                    teams.stop().await.map_err(ChannelError::Message)?;
                }
            }
            if let Ok(mut guard) = entry.record.lock() {
                guard.status = ChannelStatus::Stopped;
                guard.detail.clear();
            }
            Ok(())
        })
    }

    fn pair(&self, id: String, options: ChannelPairOptions) -> BoxFuture<'_, ChannelResult<()>> {
        Box::pin(async move {
            let entry = self.channel(&id)?;
            match &entry.backend {
                ChannelBackend::Telegram(connector) => connector
                    .pair_connector(Some(options))
                    .await
                    .map_err(|error| ChannelError::Message(error.message)),
                ChannelBackend::MsTeams(_) => Err(ChannelError::Message(
                    "Channel 'msteams' does not support interactive pairing".into(),
                )),
            }
        })
    }
}

pub fn native_channel_host(auth: &AuthState) -> Result<Arc<NativeChannelHost>, String> {
    let authority: TelegramAuthority = Arc::new(|action| {
        Box::pin(async move {
            match action {
                TelegramAction::Start | TelegramAction::Pair => Ok(()),
                TelegramAction::Send {
                    conversation_id, ..
                } if !conversation_id.trim().is_empty() => Ok(()),
                TelegramAction::Inbound {
                    sender_id,
                    conversation_id,
                } if !sender_id.trim().is_empty() && !conversation_id.trim().is_empty() => Ok(()),
                _ => Err("Invalid Telegram channel action".into()),
            }
        })
    });
    let transport: Arc<dyn TelegramTransport> = match std::env::var("JAIT_TELEGRAM_API_BASE") {
        Ok(raw) if !raw.trim().is_empty() => Arc::new(LoopbackTelegramTransport::new(&raw)?),
        _ => Arc::new(TelegramHttpTransport),
    };
    let telegram = Arc::new(TelegramConnector::with_dependencies(
        transport,
        authority,
        TelegramOptions::default(),
        default_clock(),
        None,
    ));
    let loopback_jwks_url = match std::env::var("JAIT_MSTEAMS_JWKS_URL") {
        Ok(raw) if !raw.trim().is_empty() => Some(parse_loopback_jwks_url(&raw)?),
        _ => None,
    };
    let teams = Arc::new(ManagedTeamsChannel::new(loopback_jwks_url));
    let mut channels = BTreeMap::new();
    channels.insert(
        "msteams".to_owned(),
        RegisteredChannel {
            id: "msteams".to_owned(),
            label: "Microsoft Teams".to_owned(),
            backend: ChannelBackend::MsTeams(teams),
            record: Arc::new(Mutex::new(ManagedChannel {
                id: "msteams".to_owned(),
                status: ChannelStatus::Stopped,
                detail: Map::new(),
            })),
        },
    );
    channels.insert(
        "telegram".to_owned(),
        RegisteredChannel {
            id: "telegram".to_owned(),
            label: "Telegram".to_owned(),
            backend: ChannelBackend::Telegram(telegram),
            record: Arc::new(Mutex::new(ManagedChannel {
                id: "telegram".to_owned(),
                status: ChannelStatus::Stopped,
                detail: Map::new(),
            })),
        },
    );
    Ok(Arc::new(NativeChannelHost {
        db: auth.worker(),
        channels,
    }))
}
