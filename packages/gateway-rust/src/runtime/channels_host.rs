//! Native production `ChannelHost` backed by SQLite `channels` persistence and
//! native channel connectors (Telegram). Never starts a connector during construction.

use crate::{
    db::worker::DatabaseWorker,
    integrations::{
        channel_contracts::{
            ChannelCommandDescriptor, ChannelConfig, ChannelConnector, ChannelConnectorEvents,
            ChannelPairOptions, ChannelPairing, ChannelStatus, ChannelStatusDetail,
        },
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
use futures_util::{StreamExt, future::BoxFuture};
use serde::Serialize;
use serde_json::{
    Map, Value,
    value::{RawValue, to_raw_value},
};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
    time::Duration,
};

const MAX_TELEGRAM_BODY: usize = 2 * 1024 * 1024;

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

struct RegisteredChannel {
    id: String,
    label: String,
    connector: Arc<TelegramConnector>,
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
            let _ = entry.connector.stop_connector().await;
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
            let guide = entry
                .connector
                .setup()
                .await
                .map_err(|error| ChannelError::Message(error.message))?;
            let value = serde_json::to_value(guide)
                .map_err(|error| ChannelError::Message(error.to_string()))?;
            Ok(Some(value))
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
            let config = parse_channel_config(&current_fields);
            entry
                .connector
                .start_connector(events, config, Some(options))
                .await
                .map_err(|error| ChannelError::Message(error.message))?;
            if let Some(menu_future) = entry.connector.set_command_menu(default_command_menu()) {
                let _ = menu_future.await;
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
            entry
                .connector
                .stop_connector()
                .await
                .map_err(|error| ChannelError::Message(error.message))?;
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
            entry
                .connector
                .pair_connector(Some(options))
                .await
                .map_err(|error| ChannelError::Message(error.message))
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
    let mut channels = BTreeMap::new();
    channels.insert(
        "telegram".to_owned(),
        RegisteredChannel {
            id: "telegram".to_owned(),
            label: "Telegram".to_owned(),
            connector: telegram,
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
