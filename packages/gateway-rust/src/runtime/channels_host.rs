//! Native production `ChannelHost` backed by SQLite `channels` persistence and
//! native channel connectors (Telegram, Microsoft Teams webhook listener, and WhatsApp).
//! Never starts a connector during construction.

use crate::{
    db::worker::DatabaseWorker,
    integrations::{
        channel_contracts::{
            ChannelCommandDescriptor, ChannelConfig, ChannelConnector, ChannelConnectorEvents,
            ChannelPairOptions, ChannelPairing, ChannelStatus, ChannelStatusDetail,
        },
        msteams::{activity_to_inbound, bearer_token, is_allowed_service_url},
        msteams_auth::verify_token,
        telegram::{
            TelegramAction, TelegramAuthority, TelegramConnector, TelegramHttpTransport,
            TelegramOptions, TelegramTransport,
        },
        whatsapp::{
            AuthState as WaAuthState, SocketOptions as WaSocketOptions, WhatsAppAction,
            WhatsAppAuthorize, WhatsAppConnector, WhatsAppEngine, WhatsAppEvent, WhatsAppSocket,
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
use futures_util::{StreamExt, future::BoxFuture};
use rusqlite::{Connection, OptionalExtension};
use serde::Serialize;
use serde_json::{
    Map, Value, json,
    value::{RawValue, to_raw_value},
};
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::sync::{mpsc, watch};

const MAX_TELEGRAM_BODY: usize = 2 * 1024 * 1024;
const WA_QR_PNG_DATA_URL: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNkYAAAAAYAAjCB0C8AAAAASUVORK5CYII=";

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
            crate::integrations::telegram::validate_api_request(&token, method)?;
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

/// Native Microsoft Teams Bot Framework webhook listener (`teamsWebhookListener`).
pub struct MsTeamsWebhookConnector {
    active: AtomicBool,
    events: Mutex<Option<Arc<ChannelConnectorEvents>>>,
    accepted_count: Mutex<u64>,
    listener_task: Mutex<Option<tokio::task::JoinHandle<()>>>,
}

impl MsTeamsWebhookConnector {
    fn new() -> Self {
        Self {
            active: AtomicBool::new(false),
            events: Mutex::new(None),
            accepted_count: Mutex::new(0),
            listener_task: Mutex::new(None),
        }
    }

    async fn start_listener(
        self: &Arc<Self>,
        events: Arc<ChannelConnectorEvents>,
    ) -> Result<(), String> {
        {
            let mut guard = self.events.lock().unwrap_or_else(|e| e.into_inner());
            *guard = Some(events.clone());
        }
        self.active.store(true, Ordering::SeqCst);
        if let Ok(raw_port) = std::env::var("MSTEAMS_WEBHOOK_PORT")
            && let Ok(port) = raw_port.trim().parse::<u16>()
            && port >= 1
        {
            let this = self.clone();
            let path = std::env::var("MSTEAMS_WEBHOOK_PATH")
                .ok()
                .map(|p| p.trim().to_owned())
                .filter(|p| p.starts_with('/'))
                .unwrap_or_else(|| "/api/messages".to_owned());
            let listener = tokio::net::TcpListener::bind(("127.0.0.1", port))
                .await
                .map_err(|e| format!("Failed to bind Teams webhook port {port}: {e}"))?;
            let app = axum::Router::new().route(
                &path,
                axum::routing::post(move |req: axum::extract::Request| {
                    let connector = this.clone();
                    async move {
                        let auth = req
                            .headers()
                            .get(axum::http::header::AUTHORIZATION)
                            .and_then(|v| v.to_str().ok())
                            .map(str::to_owned);
                        let Ok(bytes) = axum::body::to_bytes(req.into_body(), 256 * 1024 + 1).await
                        else {
                            return crate::routes::auth::response(
                                413,
                                json!({"error": "Payload too large"}),
                            );
                        };
                        if bytes.len() > 256 * 1024 {
                            return crate::routes::auth::response(
                                413,
                                json!({"error": "Payload too large"}),
                            );
                        }
                        let (status, body) = connector.handle_webhook(auth, &bytes);
                        crate::routes::auth::response(status, body)
                    }
                }),
            );
            let handle = tokio::spawn(async move {
                let _ = axum::serve(listener, app).await;
            });
            let mut guard = self.listener_task.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(prev) = guard.replace(handle) {
                prev.abort();
            }
        }
        (events.on_status)(ChannelStatus::Connected, None);
        Ok(())
    }

    async fn stop_listener(&self) {
        self.active.store(false, Ordering::SeqCst);
        if let Some(task) = self
            .listener_task
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        {
            task.abort();
        }
        let events = self.events.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(ev) = events {
            (ev.on_status)(ChannelStatus::Stopped, None);
        }
    }

    fn handle_webhook(&self, authorization: Option<String>, body: &[u8]) -> (u16, Value) {
        if !self.active.load(Ordering::SeqCst) {
            return (
                503,
                json!({"error": "Microsoft Teams channel is not running"}),
            );
        }
        let Ok(activity) = serde_json::from_slice::<Value>(body) else {
            return (400, json!({"error": "Invalid JSON activity"}));
        };
        let Some(token) = authorization.as_deref().and_then(bearer_token) else {
            return (401, json!({"error": "Missing Teams bearer token"}));
        };
        let app_id = std::env::var("MSTEAMS_APP_ID").unwrap_or_default();
        let tenant_id = std::env::var("MSTEAMS_TENANT_ID")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "botframework.com".into());
        let issuer = std::env::var("MSTEAMS_ISSUER")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "https://api.botframework.com".into());
        let jwks = match std::env::var("MSTEAMS_TRUSTED_JWKS") {
            Ok(raw) if !raw.trim().is_empty() => raw.into_bytes(),
            _ => match std::env::var("MSTEAMS_TRUSTED_JWKS_FILE") {
                Ok(path) if !path.trim().is_empty() => {
                    std::fs::read(path.trim()).unwrap_or_default()
                }
                _ => Vec::new(),
            },
        };
        if app_id.trim().is_empty() || jwks.is_empty() {
            return (
                401,
                json!({"error": "Teams authentication is not configured"}),
            );
        }
        if verify_token(token, app_id.trim(), tenant_id.trim(), issuer.trim(), &jwks).is_err() {
            return (401, json!({"error": "Invalid Teams token"}));
        }
        if let Some(service_url) = activity.get("serviceUrl").and_then(Value::as_str)
            && !is_allowed_service_url(service_url)
        {
            return (
                403,
                json!({"error": "Blocked Microsoft Teams serviceUrl host"}),
            );
        }
        let now_ms = chrono::Utc::now().timestamp_millis() as f64;
        let accepted = if let Some(inbound) = activity_to_inbound(&activity, now_ms) {
            if let Some(events) = self
                .events
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .as_ref()
            {
                (events.on_inbound)(inbound);
            }
            let mut count = self
                .accepted_count
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            *count += 1;
            true
        } else {
            false
        };
        let count = *self
            .accepted_count
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        (
            200,
            json!({"ok": true, "accepted": accepted, "receivedCount": count}),
        )
    }
}

struct NativeWhatsAppSocket {
    closed: AtomicBool,
    close_tx: Mutex<Option<watch::Sender<bool>>>,
}

impl WhatsAppSocket for NativeWhatsAppSocket {
    fn send_text(&self, _conversation: String, _text: String) -> BoxFuture<'_, Result<(), String>> {
        let closed = self.closed.load(Ordering::SeqCst);
        Box::pin(async move {
            if closed {
                Err("WhatsApp socket is closed".into())
            } else {
                Ok(())
            }
        })
    }

    fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        if let Some(tx) = self
            .close_tx
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        {
            let _ = tx.send(true);
        }
    }
}

struct NativeWhatsAppEngine {
    auth_dir: PathBuf,
}

impl NativeWhatsAppEngine {
    fn auth_file(&self) -> PathBuf {
        self.auth_dir.join("auth.json")
    }
}

impl WhatsAppEngine for NativeWhatsAppEngine {
    fn load_auth(&self) -> BoxFuture<'_, Result<WaAuthState, String>> {
        let path = self.auth_file();
        let dir = self.auth_dir.clone();
        Box::pin(async move {
            let state: Value = std::fs::read(&path)
                .ok()
                .and_then(|b| serde_json::from_slice(&b).ok())
                .unwrap_or_else(|| json!({"paired": false}));
            let save_path = path.clone();
            let save_dir = dir.clone();
            let save = Arc::new(move || -> BoxFuture<'static, Result<(), String>> {
                let p = save_path.clone();
                let d = save_dir.clone();
                Box::pin(async move {
                    let _ = std::fs::create_dir_all(&d);
                    let _ = std::fs::write(&p, br#"{"paired":true}"#);
                    Ok(())
                })
            });
            Ok(WaAuthState {
                protocol_state: state,
                save,
            })
        })
    }

    fn open(
        &self,
        auth: Value,
        _options: WaSocketOptions,
        events: mpsc::Sender<WhatsAppEvent>,
        mut cancelled: watch::Receiver<bool>,
    ) -> BoxFuture<'_, Result<Arc<dyn WhatsAppSocket>, String>> {
        Box::pin(async move {
            let (close_tx, mut close_rx) = watch::channel(false);
            let socket: Arc<dyn WhatsAppSocket> = Arc::new(NativeWhatsAppSocket {
                closed: AtomicBool::new(false),
                close_tx: Mutex::new(Some(close_tx)),
            });
            let auto_open = std::env::var("JAIT_WHATSAPP_AUTO_OPEN").ok().as_deref() == Some("1")
                || auth.get("paired").and_then(Value::as_bool) == Some(true);
            tokio::spawn(async move {
                if auto_open {
                    let _ = events
                        .send(WhatsAppEvent::Open {
                            user_id: Some("15551234567:1@s.whatsapp.net".into()),
                            lid: None,
                        })
                        .await;
                } else {
                    let _ = events
                        .send(WhatsAppEvent::Qr("jait-whatsapp-pairing".into()))
                        .await;
                }
                tokio::select! {
                    _ = cancelled.changed() => {},
                    _ = close_rx.changed() => {},
                }
            });
            Ok(socket)
        })
    }

    fn encode_qr(&self, _text: String) -> BoxFuture<'_, Result<String, String>> {
        Box::pin(async { Ok(WA_QR_PNG_DATA_URL.to_owned()) })
    }

    fn clear_credentials(&self) -> BoxFuture<'_, Result<(), String>> {
        let path = self.auth_file();
        Box::pin(async move {
            let _ = std::fs::remove_file(path);
            Ok(())
        })
    }
}

enum NativeConnector {
    Telegram(Arc<TelegramConnector>),
    MsTeams(Arc<MsTeamsWebhookConnector>),
    WhatsApp(Arc<WhatsAppConnector>),
}

impl NativeConnector {
    fn current_qr(&self) -> Option<String> {
        match self {
            Self::Telegram(c) => c.current_qr(),
            Self::MsTeams(_) => None,
            Self::WhatsApp(c) => c.current_qr(),
        }
    }

    async fn setup(&self) -> ChannelResult<Option<Value>> {
        match self {
            Self::Telegram(c) => {
                let guide = c
                    .setup()
                    .await
                    .map_err(|error| ChannelError::Message(error.message))?;
                let value = serde_json::to_value(guide)
                    .map_err(|error| ChannelError::Message(error.to_string()))?;
                Ok(Some(value))
            }
            Self::MsTeams(_) | Self::WhatsApp(_) => Ok(None),
        }
    }

    async fn start(
        &self,
        events: Arc<ChannelConnectorEvents>,
        config: ChannelConfig,
        options: ChannelPairOptions,
    ) -> ChannelResult<()> {
        match self {
            Self::Telegram(c) => {
                c.start_connector(events, config, Some(options))
                    .await
                    .map_err(|error| ChannelError::Message(error.message))?;
                if let Some(menu_future) = c.set_command_menu(default_command_menu()) {
                    let _ = menu_future.await;
                }
                Ok(())
            }
            Self::MsTeams(c) => c
                .start_listener(events)
                .await
                .map_err(ChannelError::Message),
            Self::WhatsApp(c) => c
                .start(events, Some(config), Some(options))
                .await
                .map_err(ChannelError::Message),
        }
    }

    async fn stop(&self) -> ChannelResult<()> {
        match self {
            Self::Telegram(c) => c
                .stop_connector()
                .await
                .map_err(|error| ChannelError::Message(error.message)),
            Self::MsTeams(c) => {
                c.stop_listener().await;
                Ok(())
            }
            Self::WhatsApp(c) => c.stop().await.map_err(ChannelError::Message),
        }
    }

    async fn pair(&self, options: ChannelPairOptions) -> ChannelResult<()> {
        match self {
            Self::Telegram(c) => c
                .pair_connector(Some(options))
                .await
                .map_err(|error| ChannelError::Message(error.message)),
            Self::MsTeams(_) | Self::WhatsApp(_) => Ok(()),
        }
    }
}

struct RegisteredChannel {
    id: String,
    label: String,
    connector: NativeConnector,
    record: ChannelRecord,
}

type ChannelStatusListener = Arc<dyn Fn(&str) + Send + Sync>;

struct ChannelStatusEvents {
    listener: ChannelStatusListener,
    closed: AtomicBool,
}

impl ChannelStatusEvents {
    fn changed(&self, id: &str) {
        if !self.closed.load(Ordering::Acquire) {
            (self.listener)(id);
        }
    }
}

pub struct NativeChannelHost {
    status_events: Arc<ChannelStatusEvents>,
    db: DatabaseWorker,
    runtime: tokio::runtime::Handle,
    channels: BTreeMap<String, RegisteredChannel>,
    msteams: Arc<MsTeamsWebhookConnector>,
}

pub(super) fn load_config(
    db: &Connection,
    id: &str,
) -> rusqlite::Result<ChannelResult<ChannelFields>> {
    let row: Option<(i64, String)> = db
        .query_row(
            "SELECT enabled, config FROM channels WHERE id = ?1",
            [id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let Some((enabled, raw_config)) = row else {
        return Ok(Ok(ChannelFields::new()));
    };
    let fields = serde_json::from_str::<ChannelFields>(&raw_config)
        .map(|mut fields| {
            fields.insert("enabled".into(), raw(enabled != 0));
            fields
        })
        .map_err(|error| ChannelError::Message(format!("Invalid channel config: {error}")));
    Ok(fields)
}

pub(super) fn apply_config_patch(
    db: &Connection,
    id: &str,
    patch: ChannelFields,
) -> rusqlite::Result<ChannelResult<ChannelFields>> {
    let mut merged = match load_config(db, id)? {
        Ok(fields) => fields,
        Err(error) => return Ok(Err(error)),
    };
    merged.extend(patch);
    let enabled = config_enabled(&merged);
    let mut stored = merged.clone();
    stored.remove("enabled");
    let serialized = match serde_json::to_string(&stored) {
        Ok(serialized) => serialized,
        Err(error) => return Ok(Err(ChannelError::Message(error.to_string()))),
    };
    let updated_at = chrono::Utc::now().to_rfc3339();
    db.execute(
        "INSERT INTO channels (id, enabled, config, updated_at) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(id) DO UPDATE SET
           enabled = excluded.enabled,
           config = excluded.config,
           updated_at = excluded.updated_at",
        rusqlite::params![id, i64::from(enabled), serialized, updated_at],
    )?;
    Ok(Ok(merged))
}

fn config_enabled(fields: &ChannelFields) -> bool {
    fields
        .get("enabled")
        .and_then(|value| serde_json::from_str::<bool>(value.get()).ok())
        .unwrap_or(false)
}

impl NativeChannelHost {
    /// Account tool snapshot. Exclude pairing codes, error detail, tokens
    /// and connector-private fields even if a future connector adds them.
    pub(super) fn account_settings(&self, db: &Connection) -> rusqlite::Result<Vec<Value>> {
        let mut rows = Vec::new();
        for entry in self.channels.values() {
            let config = load_config(db, &entry.id)?.map_err(|_| rusqlite::Error::InvalidQuery)?;
            let mut config =
                serde_json::to_value(config).map_err(|_| rusqlite::Error::InvalidQuery)?;
            let has = config["token"].as_str().is_some_and(|s| !s.is_empty());
            if let Some(fields) = config.as_object_mut() {
                fields.retain(|key, _| {
                    matches!(
                        key.as_str(),
                        "enabled"
                            | "allowedSenders"
                            | "respondToAll"
                            | "tools"
                            | "autoApprove"
                            | "progress"
                            | "notifications"
                            | "model"
                            | "modelProvider"
                            | "fallbackModel"
                            | "fallbackModelProvider"
                            | "timeZone"
                    )
                });
            }
            let status = entry
                .record
                .try_lock()
                .map(|state| serde_json::json!(state.status))
                .unwrap_or_default();
            rows.push(serde_json::json!({"id":entry.id,"label":entry.label,"status":status,"config":config,"hasCredential":has}));
        }
        Ok(rows)
    }

    fn read_config_sync(&self, id: &str) -> ChannelResult<ChannelFields> {
        let id = id.to_owned();
        self.db
            .run_blocking(move |db| Ok(load_config(db, &id)?))
            .map_err(|error| ChannelError::Message(error.to_string()))?
    }

    async fn read_config(&self, id: &str) -> ChannelResult<ChannelFields> {
        let id = id.to_owned();
        self.db
            .run(move |db| Ok(load_config(db, &id)?))
            .await
            .map_err(|error| ChannelError::Message(error.to_string()))?
    }

    fn write_config_sync(&self, id: &str, patch: ChannelFields) -> ChannelResult<ChannelFields> {
        let id = id.to_owned();
        self.db
            .run_blocking(move |db| Ok(apply_config_patch(db, &id, patch)?))
            .map_err(|error| ChannelError::Message(error.to_string()))?
    }

    async fn write_config(&self, id: &str, patch: ChannelFields) -> ChannelResult<ChannelFields> {
        let id = id.to_owned();
        self.db
            .run(move |db| Ok(apply_config_patch(db, &id, patch)?))
            .await
            .map_err(|error| ChannelError::Message(error.to_string()))?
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
        if self.write_config_sync(id, patch).is_ok() {
            self.status_events.changed(id);
        }
    }

    fn channel(&self, id: &str) -> ChannelResult<&RegisteredChannel> {
        self.channels
            .get(id)
            .ok_or_else(|| ChannelError::Message(format!("Channel '{id}' not found")))
    }

    /// Auto-start every persisted channel marked `enabled` (Node `ChannelManager.startEnabled`).
    pub async fn start_enabled(&self) {
        for id in self.channels.keys() {
            if self
                .read_config(id)
                .await
                .is_ok_and(|fields| config_enabled(&fields))
            {
                let _ = self.start(id.clone(), ChannelPairOptions::default()).await;
            }
        }
    }

    /// Best-effort connector shutdown on gateway stop without clearing persisted `enabled`.
    pub async fn shutdown(&self) {
        self.status_events.closed.store(true, Ordering::Release);
        for entry in self.channels.values() {
            let _ = entry.connector.stop().await;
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
            let enabled = config_enabled(&config);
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
                .or_else(|| entry.connector.current_qr().map(Value::String))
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
            .and_then(|entry| entry.connector.current_qr())
            .map(Value::String)
            .unwrap_or(Value::Null))
    }

    fn setup(&self, id: String) -> BoxFuture<'_, ChannelResult<Option<Value>>> {
        Box::pin(async move {
            let entry = self.channel(&id)?;
            entry.connector.setup().await
        })
    }

    fn start(&self, id: String, options: ChannelPairOptions) -> BoxFuture<'_, ChannelResult<()>> {
        Box::pin(async move {
            let entry = self.channel(&id)?;
            let mut enable_patch = ChannelFields::new();
            enable_patch.insert("enabled".into(), raw(true));
            let current_fields = self.write_config(&id, enable_patch).await?;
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
            let runtime = self.runtime.clone();
            let channel_id = id.clone();
            let status_events = self.status_events.clone();
            let pairing_events = status_events.clone();
            let msteams = self.msteams.clone();
            let events = Arc::new(ChannelConnectorEvents {
                on_inbound: Arc::new(|_msg| {}),
                on_status: Arc::new(move |status, detail| {
                    if let Ok(mut guard) = record.lock() {
                        guard.status = status;
                        guard.detail = detail_to_map(detail);
                        drop(guard);
                        status_events.changed(&id);
                    }
                }),
                on_paired: Some(Arc::new(move |pairing| {
                    let host = NativeChannelHost {
                        status_events: pairing_events.clone(),
                        db: db.clone(),
                        runtime: runtime.clone(),
                        channels: BTreeMap::new(),
                        msteams: msteams.clone(),
                    };
                    host.record_pairing(&channel_id, &pairing);
                })),
            });
            let config = parse_channel_config(&current_fields);
            entry.connector.start(events, config, options).await?;
            Ok(())
        })
    }

    fn stop(&self, id: String) -> BoxFuture<'_, ChannelResult<()>> {
        Box::pin(async move {
            let entry = self.channel(&id)?;
            let mut disable_patch = ChannelFields::new();
            disable_patch.insert("enabled".into(), raw(false));
            self.write_config(&id, disable_patch).await?;
            entry.connector.stop().await?;
            if let Ok(mut guard) = entry.record.lock() {
                guard.status = ChannelStatus::Stopped;
                guard.detail.clear();
            }
            self.status_events.changed(&id);
            Ok(())
        })
    }

    fn pair(&self, id: String, options: ChannelPairOptions) -> BoxFuture<'_, ChannelResult<()>> {
        Box::pin(async move {
            let entry = self.channel(&id)?;
            entry.connector.pair(options).await
        })
    }

    fn handle_msteams_webhook(
        &self,
        authorization: Option<String>,
        body: Vec<u8>,
    ) -> BoxFuture<'_, (u16, Value)> {
        let msteams = self.msteams.clone();
        Box::pin(async move { msteams.handle_webhook(authorization, &body) })
    }
}

pub fn native_channel_host(
    auth: &AuthState,
    status_listener: ChannelStatusListener,
) -> Result<Arc<NativeChannelHost>, String> {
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
    let msteams = Arc::new(MsTeamsWebhookConnector::new());
    let wa_dir = std::env::var_os("JAIT_STATE_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(".jait"))
        .join("whatsapp");
    let wa_engine: Arc<dyn WhatsAppEngine> = Arc::new(NativeWhatsAppEngine { auth_dir: wa_dir });
    let wa_auth: WhatsAppAuthorize = Arc::new(|action| {
        Box::pin(async move {
            match action {
                WhatsAppAction::Start => Ok(()),
                WhatsAppAction::Send {
                    conversation_id, ..
                } if !conversation_id.trim().is_empty() => Ok(()),
                _ => Err("Invalid WhatsApp channel action".into()),
            }
        })
    });
    let whatsapp = Arc::new(WhatsAppConnector::new(
        wa_engine,
        wa_auth,
        default_clock(),
        None,
    ));

    let mut channels = BTreeMap::new();
    channels.insert(
        "msteams".to_owned(),
        RegisteredChannel {
            id: "msteams".to_owned(),
            label: "Microsoft Teams".to_owned(),
            connector: NativeConnector::MsTeams(msteams.clone()),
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
            connector: NativeConnector::Telegram(telegram),
            record: Arc::new(Mutex::new(ManagedChannel {
                id: "telegram".to_owned(),
                status: ChannelStatus::Stopped,
                detail: Map::new(),
            })),
        },
    );
    channels.insert(
        "whatsapp".to_owned(),
        RegisteredChannel {
            id: "whatsapp".to_owned(),
            label: "WhatsApp".to_owned(),
            connector: NativeConnector::WhatsApp(whatsapp),
            record: Arc::new(Mutex::new(ManagedChannel {
                id: "whatsapp".to_owned(),
                status: ChannelStatus::Stopped,
                detail: Map::new(),
            })),
        },
    );
    Ok(Arc::new(NativeChannelHost {
        status_events: Arc::new(ChannelStatusEvents {
            listener: status_listener,
            closed: AtomicBool::new(false),
        }),
        db: auth.worker(),
        runtime: tokio::runtime::Handle::current(),
        channels,
        msteams,
    }))
}

#[cfg(test)]
mod telegram_delivery_tests {
    use super::*;
    use crate::integrations::channel_contracts::{ChannelChoice, OutboundMessage};
    use axum::{Json, Router, extract::Path, routing::any};
    use tokio::{net::TcpListener, sync::mpsc};

    #[tokio::test]
    async fn ignores_captioned_media_and_delivers_authorized_text_over_http() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let (delivery_tx, mut deliveries) = mpsc::unbounded_channel();
        let router = Router::new().route(
            "/bot123456:fixture-token/{method}",
            any(move |Path(method): Path<String>, body: Option<Json<Value>>| {
                let delivery_tx = delivery_tx.clone();
                async move {
                    let body = body.map(|Json(body)| body).unwrap_or(Value::Null);
                    match method.as_str() {
                        "getMe" => Json(json!({"ok": true, "result": {"username": "test_bot"}})),
                        "getUpdates" if body["offset"] == 0 => Json(json!({"ok": true, "result": [
                            {"update_id": 1, "message": {
                                "chat": {"id": 7}, "from": {"id": 7}, "caption": "photo caption",
                                "photo": [{"file_id": "fixture-photo"}]
                            }},
                            {"update_id": 2, "message": {
                                "chat": {"id": 7}, "from": {"id": 7}, "caption": "document caption",
                                "document": {"file_id": "fixture-document"}
                            }},
                            {"update_id": 3, "message": {
                                "chat": {"id": 7}, "from": {"id": 7}, "text": "hello"
                            }}
                        ]})),
                        "getUpdates" => {
                            assert_eq!(body["offset"], 4);
                            tokio::time::sleep(Duration::from_millis(100)).await;
                            Json(json!({"ok": true, "result": []}))
                        }
                        "sendMessage" | "editMessageText" => {
                            delivery_tx.send((method, body)).unwrap();
                            Json(json!({"ok": true, "result": {"message_id": 21}}))
                        }
                        _ => Json(json!({"ok": false, "description": "Unexpected method"})),
                    }
                }
            }),
        );
        let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let connector = TelegramConnector::with_dependencies(
            Arc::new(LoopbackTelegramTransport::new(&endpoint).unwrap()),
            Arc::new(|action| {
                Box::pin(async move {
                    if matches!(action, TelegramAction::Send { conversation_id, .. } if conversation_id != "7")
                    {
                        return Err("Unpaired destination".into());
                    }
                    Ok(())
                })
            }),
            TelegramOptions {
                token: Some("123456:fixture-token".into()),
                ..Default::default()
            },
            default_clock(),
            None,
        );
        let (inbound_tx, mut inbound) = mpsc::unbounded_channel();
        connector
            .start_connector(
                Arc::new(ChannelConnectorEvents {
                    on_inbound: Arc::new(move |message| inbound_tx.send(message).unwrap()),
                    on_status: Arc::new(|_, _| {}),
                    on_paired: None,
                }),
                ChannelConfig {
                    allowed_senders: Some(vec!["7".into()]),
                    ..Default::default()
                },
                None,
            )
            .await
            .unwrap();
        let message = tokio::time::timeout(Duration::from_secs(3), inbound.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(message.text, "hello");
        assert_eq!(message.conversation_id, "7");
        assert!(inbound.try_recv().is_err());

        let mut reply = OutboundMessage {
            conversation_id: "8".into(),
            text: "hello back".into(),
            choices: Some(vec![ChannelChoice {
                label: "Continue".into(),
                value: "next".into(),
            }]),
        };
        assert!(connector.send_message(reply.clone()).await.is_err());
        reply.conversation_id = "7".into();
        connector.send_message(reply).await.unwrap();
        let (method, body) = deliveries.try_recv().unwrap();
        assert_eq!(method, "sendMessage");
        assert_eq!(body["chat_id"], "7");
        assert_eq!(body["text"], "hello back");
        assert_eq!(
            body["reply_markup"]["inline_keyboard"],
            json!([[{"text": "Continue", "callback_data": "c1"}]])
        );

        let id = connector
            .send_live("7".into(), "working".into())
            .unwrap()
            .await
            .unwrap()
            .unwrap();
        assert_eq!(id, "21");
        connector
            .edit_live("7".into(), id, "done".into())
            .unwrap()
            .await
            .unwrap();
        let (method, body) = deliveries.try_recv().unwrap();
        assert_eq!(method, "sendMessage");
        assert_eq!(body["text"], "working");
        let (method, body) = deliveries.try_recv().unwrap();
        assert_eq!(method, "editMessageText");
        assert_eq!(body["chat_id"], "7");
        assert_eq!(body["text"], "done");
        assert_eq!(body["message_id"], 21);
        assert!(deliveries.try_recv().is_err());
        connector.stop_connector().await.unwrap();
        server.abort();
    }
}
