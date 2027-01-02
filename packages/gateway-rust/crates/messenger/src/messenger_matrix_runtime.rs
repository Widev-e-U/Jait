//! Native port of `packages/gateway/src/services/messenger-matrix-runtime.ts`.
//!
//! The TypeScript module is a thin runtime boundary: it re-exports the pieces of
//! `matrix-bot-sdk` that the messenger service wires up (`MatrixClient`,
//! `SimpleFsStorageProvider`, `RustSdkCryptoStorageProvider`,
//! `RustSdkCryptoStoreType`, `LogService`, `LogLevel`, `EncryptedRoomEvent`).
//! Because the gateway no longer links a Matrix SDK, this module owns the
//! equivalent native runtime primitives and the event-envelope mapping the
//! messenger service performs around them, keeping the observable behaviour
//! (storage file layout, JSON defaults, log-level ordering, encrypted-event
//! unwrapping) identical to the SDK objects the TypeScript code handed out.
//!
//! Reference vectors for these behaviours were produced by executing the real
//! TypeScript: `.jait/artifacts/gateway-rust/team-chat-w2/probe_matrix.ts`.

use crate::messenger_history::{
    BackupCrypto, CryptoFuture, DecryptRequest, EncryptedSession, HistoryError, HistoryMachine,
    HistoryMachines, MachineFuture, RecoveryKey,
};
use aws_lc_rs::{
    agreement,
    cipher::{
        AES_256, DecryptingKey, DecryptionContext, EncryptingKey, EncryptionContext,
        PaddedBlockDecryptingKey, PaddedBlockEncryptingKey, UnboundCipherKey,
    },
    hkdf, hmac,
    iv::FixedLength,
};
use base64::{Engine as _, engine::general_purpose};
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256, Sha512};
use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use subtle::ConstantTimeEq;

/// The exact set of runtime bindings `messenger-matrix-runtime.ts` exposed,
/// in the module namespace order Node reports for it.
/// `RustSdkCryptoStoreType` is exported type-only, so it is absent from the
/// runtime namespace even though the native enum below still exists.
pub const RUNTIME_EXPORTS: [&str; 6] = [
    "EncryptedRoomEvent",
    "LogLevel",
    "LogService",
    "MatrixClient",
    "RustSdkCryptoStorageProvider",
    "SimpleFsStorageProvider",
];

// ---------------------------------------------------------------------------
// LogLevel / LogService
// ---------------------------------------------------------------------------

/// Mirror of the SDK's `LogLevel` object: an ordered ladder of named levels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LogLevel {
    name: &'static str,
    sequence: i32,
}

impl LogLevel {
    pub const TRACE: LogLevel = LogLevel {
        name: "TRACE",
        sequence: -1,
    };
    pub const DEBUG: LogLevel = LogLevel {
        name: "DEBUG",
        sequence: 0,
    };
    pub const INFO: LogLevel = LogLevel {
        name: "INFO",
        sequence: 1,
    };
    pub const WARN: LogLevel = LogLevel {
        name: "WARN",
        sequence: 2,
    };
    pub const ERROR: LogLevel = LogLevel {
        name: "ERROR",
        sequence: 3,
    };

    /// All levels in SDK declaration order.
    pub const ALL: [LogLevel; 5] = [
        LogLevel::TRACE,
        LogLevel::DEBUG,
        LogLevel::INFO,
        LogLevel::WARN,
        LogLevel::ERROR,
    ];

    pub fn name(&self) -> &'static str {
        self.name
    }

    pub fn sequence(&self) -> i32 {
        self.sequence
    }

    /// `includes(level)` — true when `level` is at least as severe as `self`.
    pub fn includes(&self, level: &LogLevel) -> bool {
        level.sequence >= self.sequence
    }

    /// `LogLevel.fromString(input, defaultLevel)` — case-insensitive; on an
    /// unknown name the *default* is returned.
    pub fn from_string(input: Option<&str>, default_level: Option<LogLevel>) -> LogLevel {
        let raw = input.unwrap_or("").to_ascii_uppercase();
        LogLevel::ALL
            .iter()
            .copied()
            .find(|l| l.name == raw)
            .unwrap_or_else(|| default_level.unwrap_or(LogLevel::DEBUG))
    }

    /// Lookup that ignores the default (returns `None` for unknown names).
    pub fn lookup(input: &str) -> Option<LogLevel> {
        let raw = input.to_ascii_uppercase();
        LogLevel::ALL.iter().copied().find(|l| l.name == raw)
    }
}

struct LogState {
    level: LogLevel,
    muted: BTreeSet<String>,
}

fn log_state() -> &'static Mutex<LogState> {
    static STATE: OnceLock<Mutex<LogState>> = OnceLock::new();
    STATE.get_or_init(|| {
        Mutex::new(LogState {
            // `LogService.logLevel = LogLevel.INFO` is the SDK's static
            // initialiser; it stays INFO until an explicit `setLevel`.
            level: LogLevel::INFO,
            muted: BTreeSet::new(),
        })
    })
}

/// Mirror of the SDK's `LogService` statics.
pub struct LogService;

impl LogService {
    /// Current global level (`LogService.level`).
    pub fn level() -> LogLevel {
        log_state().lock().expect("log state poisoned").level
    }

    /// `LogService.setLevel(level)` — `null`/absent means DEBUG, as in the SDK.
    pub fn set_level(level: Option<LogLevel>) -> LogLevel {
        let mut state = log_state().lock().expect("log state poisoned");
        state.level = level.unwrap_or(LogLevel::DEBUG);
        state.level
    }

    /// `LogService.muteModule(module)`.
    pub fn mute_module(module: &str) {
        log_state()
            .lock()
            .expect("log state poisoned")
            .muted
            .insert(module.to_string());
    }

    /// `LogService.isModuleMuted(module)`.
    pub fn is_module_muted(module: &str) -> bool {
        log_state()
            .lock()
            .expect("log state poisoned")
            .muted
            .contains(module)
    }

    /// `LogService.shouldLog(level, module)`.
    pub fn should_log(level: &LogLevel, module: &str) -> bool {
        if LogService::is_module_muted(module) {
            return false;
        }
        LogService::level().includes(level)
    }
}

// ---------------------------------------------------------------------------
// Crypto store type
// ---------------------------------------------------------------------------

/// Mirror of the SDK's `RustSdkCryptoStoreType` enum (`0`/`1` on the wire).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CryptoStoreType {
    Legacy = 0,
    Sqlite = 1,
}

impl CryptoStoreType {
    pub fn from_i32(value: i32) -> Option<CryptoStoreType> {
        match value {
            0 => Some(CryptoStoreType::Legacy),
            1 => Some(CryptoStoreType::Sqlite),
            _ => None,
        }
    }
}

// ---------------------------------------------------------------------------
// Storage providers
// ---------------------------------------------------------------------------

fn read_json_file(path: &Path) -> Option<Value> {
    let raw = fs::read_to_string(path).ok()?;
    serde_json::from_str(&raw).ok()
}

fn write_json_file(path: &Path, value: &Value) -> io::Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    fs::write(
        path,
        serde_json::to_string(value).expect("serialisable storage"),
    )
}

fn hex_sha512(input: &str) -> String {
    let mut hasher = Sha512::new();
    hasher.update(input.as_bytes());
    let digest = hasher.finalize();
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

/// Native counterpart of `SimpleFsStorageProvider`: a single JSON file holding
/// `{syncToken, filter, appserviceUsers, appserviceTransactions, kvStore}`.
pub struct SimpleFsStorageProvider {
    path: PathBuf,
    storage: Value,
    /// `trackTransactionsInMemory` — when true, txn ids live in RAM only.
    track_transactions_in_memory: bool,
    /// Completed transaction ids kept in memory (SDK caps this list at 20).
    completed_transactions: Vec<String>,
}

/// The SDK keeps at most this many in-memory completed transaction ids.
pub const MAX_IN_MEMORY_TRANSACTIONS: usize = 20;

impl SimpleFsStorageProvider {
    /// Defaults written by the SDK when the file is absent.
    pub fn default_storage() -> Value {
        json!({
            "syncToken": Value::Null,
            "filter": Value::Null,
            "appserviceUsers": Map::new(),
            "appserviceTransactions": Map::new(),
            "kvStore": Map::new(),
        })
    }

    /// Creates the parent directory like the SDK constructor does, loads an
    /// existing file when present, and otherwise writes the defaults so that a
    /// freshly constructed provider already owns a five-key file on disk.
    pub fn new(path: impl Into<PathBuf>) -> io::Result<SimpleFsStorageProvider> {
        let path = path.into();
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }
        let storage = match read_json_file(&path) {
            Some(existing) => existing,
            None => {
                let defaults = SimpleFsStorageProvider::default_storage();
                write_json_file(&path, &defaults)?;
                defaults
            }
        };
        Ok(SimpleFsStorageProvider {
            path,
            storage,
            track_transactions_in_memory: true,
            completed_transactions: Vec::new(),
        })
    }

    /// `SimpleFsStorageProvider` tracks completed appservice transactions in
    /// memory by default (`trackTransactionsInMemory = true`).
    pub fn new_with_transaction_tracking(
        path: impl Into<PathBuf>,
        track_transactions_in_memory: bool,
    ) -> io::Result<SimpleFsStorageProvider> {
        let mut provider = SimpleFsStorageProvider::new(path)?;
        provider.track_transactions_in_memory = track_transactions_in_memory;
        Ok(provider)
    }

    pub fn file_path(&self) -> &Path {
        &self.path
    }

    pub fn storage(&self) -> &Value {
        &self.storage
    }

    fn persist(&self) -> io::Result<()> {
        write_json_file(&self.path, &self.storage)
    }

    pub fn get_sync_token(&self) -> Option<String> {
        self.storage
            .get("syncToken")
            .and_then(Value::as_str)
            .map(str::to_string)
    }

    pub fn set_sync_token(&mut self, token: Option<&str>) -> io::Result<()> {
        self.storage["syncToken"] = token.map(|t| json!(t)).unwrap_or(Value::Null);
        self.persist()
    }

    pub fn get_filter(&self) -> Option<Value> {
        match self.storage.get("filter") {
            Some(Value::Null) | None => None,
            Some(value) => Some(value.clone()),
        }
    }

    pub fn set_filter(&mut self, filter: Option<Value>) -> io::Result<()> {
        self.storage["filter"] = filter.unwrap_or(Value::Null);
        self.persist()
    }

    /// `storeValue(key, value)`.
    pub fn store_value(&mut self, key: &str, value: Value) -> io::Result<()> {
        self.storage["kvStore"][key] = value;
        self.persist()
    }

    /// `readValue(key)`.
    pub fn read_value(&self, key: &str) -> Option<Value> {
        self.storage.get("kvStore")?.get(key).cloned()
    }

    /// Appservice user bookkeeping keeps the same shape as the SDK: the key is
    /// the lowercase hex SHA-512 of the user id and the value records the id.
    pub fn set_user_record(&mut self, user_id: &str, value: Value) -> io::Result<()> {
        self.storage["appserviceUsers"][hex_sha512(user_id)] = value;
        self.persist()
    }

    pub fn user_record(&self, user_id: &str) -> Option<Value> {
        self.storage
            .get("appserviceUsers")?
            .get(hex_sha512(user_id))
            .cloned()
    }

    /// `addRegisteredUser(userId)`.
    pub fn add_registered_user(&mut self, user_id: &str) -> io::Result<()> {
        self.set_user_record(user_id, json!({ "userId": user_id, "registered": true }))
    }

    /// `isUserRegistered(userId)` — `undefined` in the SDK, i.e. `false` here.
    pub fn is_user_registered(&self, user_id: &str) -> bool {
        self.user_record(user_id)
            .and_then(|v| v.get("registered").and_then(Value::as_bool))
            .unwrap_or(false)
    }

    /// `setTransactionCompleted(txnId, completed = true)`.
    ///
    /// With the default in-memory tracking the id only lives in RAM and is
    /// lost as soon as the provider is rebuilt (which is what the reference
    /// run observes); with disk tracking the record is stored under the
    /// lower-case hex SHA-512 of the transaction id.
    pub fn set_transaction_completed(&mut self, txn_id: &str, completed: bool) -> io::Result<()> {
        if self.track_transactions_in_memory {
            let known = self
                .completed_transactions
                .iter()
                .position(|id| id == txn_id);
            match (completed, known) {
                (true, None) => self.completed_transactions.push(txn_id.to_string()),
                (false, Some(index)) => {
                    self.completed_transactions.remove(index);
                }
                _ => {}
            }
            while self.completed_transactions.len() > MAX_IN_MEMORY_TRANSACTIONS {
                self.completed_transactions.remove(0);
            }
            return Ok(());
        }
        self.storage["appserviceTransactions"][hex_sha512(txn_id)] = json!({
            "txnId": txn_id,
            "completed": completed,
        });
        self.persist()
    }

    /// `isTransactionCompleted(txnId)`.
    pub fn is_transaction_completed(&self, txn_id: &str) -> bool {
        if self.track_transactions_in_memory {
            return self.completed_transactions.iter().any(|id| id == txn_id);
        }
        self.storage
            .get("appserviceTransactions")
            .and_then(|txns| txns.get(hex_sha512(txn_id)))
            .and_then(|record| record.get("completed"))
            .and_then(Value::as_bool)
            .unwrap_or(false)
    }

    /// `storageForUser(userId)` — the SDK hands back the same file behind a
    /// namespacing wrapper, so keys are prefixed per user.
    pub fn storage_for_user(&self, user_id: &str) -> NamespacedStorage<'_> {
        NamespacedStorage {
            inner: self,
            prefix: user_id.to_owned(),
        }
    }
}

/// Read view over the SDK's `NamespacedFsProvider` entries in the same file.
/// User values use `<userId>_kv_<key>`, and sync state uses `<userId>_int_*`.
pub struct NamespacedStorage<'a> {
    inner: &'a SimpleFsStorageProvider,
    prefix: String,
}

impl NamespacedStorage<'_> {
    pub fn user_prefix(&self) -> &str {
        &self.prefix
    }

    pub fn key(&self, key: &str) -> String {
        format!("{}{}", self.prefix, key)
    }

    pub fn read_value(&self, key: &str) -> Option<Value> {
        self.inner.read_value(&format!("{}_kv_{key}", self.prefix))
    }

    pub fn get_sync_token(&self) -> Option<String> {
        self.inner
            .read_value(&self.key("_int_syncToken"))
            .and_then(|v| v.as_str().map(str::to_string))
    }

    pub fn get_filter(&self) -> Option<Value> {
        self.inner
            .read_value(&self.key("_int_filter"))
            .and_then(|value| serde_json::from_str::<Value>(value.as_str()?).ok())
            .filter(|filter| !filter.is_null())
    }
}

/// Native counterpart of `RustSdkCryptoStorageProvider`: one `bot-sdk.json`
/// inside the configured directory plus one `<sha512(roomId)>.json` per room.
pub struct RustSdkCryptoStorageProvider {
    path: PathBuf,
    store_type: CryptoStoreType,
    storage: Value,
}

impl RustSdkCryptoStorageProvider {
    /// The SDK's lowdb `FileSync` store starts as an empty object; `deviceId`
    /// and `rooms` only appear once they are written.
    pub fn default_storage() -> Value {
        Value::Object(Map::new())
    }

    pub fn new(path: impl Into<PathBuf>, store_type: CryptoStoreType) -> io::Result<Self> {
        let path = path.into();
        fs::create_dir_all(&path)?;
        let store_file = path.join("bot-sdk.json");
        let storage = read_json_file(&store_file).unwrap_or_else(Self::default_storage);
        Ok(RustSdkCryptoStorageProvider {
            path,
            store_type,
            storage,
        })
    }

    pub fn store_type(&self) -> CryptoStoreType {
        self.store_type
    }

    pub fn store_file(&self) -> PathBuf {
        self.path.join("bot-sdk.json")
    }

    pub fn device_id(&self) -> Option<String> {
        self.storage
            .get("deviceId")
            .and_then(Value::as_str)
            .map(str::to_string)
    }

    pub fn set_device_id(&mut self, device_id: Option<&str>) -> io::Result<()> {
        self.storage["deviceId"] = device_id.map(|d| json!(d)).unwrap_or(Value::Null);
        self.persist()
    }

    /// Deterministic per-room key: lowercase hex SHA-512 of the room id.
    pub fn room_key(room_id: &str) -> String {
        hex_sha512(room_id)
    }

    pub fn room_file(&self, room_id: &str) -> PathBuf {
        self.path.join(format!("{}.json", Self::room_key(room_id)))
    }

    /// Room ids of persisted crypto rooms, read from the room files.
    pub fn indexed_room_ids(&self) -> Vec<String> {
        let mut rooms = Vec::new();
        let Ok(entries) = std::fs::read_dir(&self.path) else {
            return rooms;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file()
                || path.file_name().and_then(|name| name.to_str()) == Some("bot-sdk.json")
            {
                continue;
            }
            let Some(value) = read_json_file(&path) else {
                continue;
            };
            let Ok(room) = serde_json::from_value::<PersistedRoomCrypto>(value) else {
                continue;
            };
            if let Some(id) = room.room_id
                && !rooms.contains(&id)
            {
                rooms.push(id);
            }
        }
        rooms
    }

    pub fn get_room(&self, room_id: &str) -> Option<Value> {
        self.storage
            .get("rooms")?
            .get(Self::room_key(room_id))
            .cloned()
    }

    pub fn store_room(&mut self, room_id: &str, data: Value) -> io::Result<()> {
        self.storage["rooms"][Self::room_key(room_id)] = data;
        self.persist()
    }

    fn persist(&self) -> io::Result<()> {
        write_json_file(&self.store_file(), &self.storage)
    }
}

// ---------------------------------------------------------------------------
// Encrypted room events
// ---------------------------------------------------------------------------

/// Native counterpart of `EncryptedRoomEvent`, the wrapper the messenger service
/// constructs around every inbound `m.room.encrypted` event.
#[derive(Clone, Debug)]
pub struct EncryptedRoomEvent {
    event: Value,
}

impl EncryptedRoomEvent {
    pub fn new(event: Value) -> Result<EncryptedRoomEvent, String> {
        if !event.is_object() {
            return Err("Event must be an object".to_string());
        }
        Ok(EncryptedRoomEvent { event })
    }

    pub fn event(&self) -> &Value {
        &self.event
    }

    pub fn is_encrypted(&self) -> bool {
        self.event.get("type").and_then(Value::as_str) == Some("m.room.encrypted")
    }

    pub fn algorithm(&self) -> Option<&str> {
        self.event.get("content")?.get("algorithm")?.as_str()
    }
}

/// Decryption hook supplied by whatever crypto backend the runtime is given.
pub trait CryptoBackend {
    fn decrypt_room_event(
        &self,
        event: &EncryptedRoomEvent,
        room_id: &str,
    ) -> Result<Value, String>;
}

/// History lookup the messenger service falls back to for keys it no longer has.
pub trait HistoryLookup {
    fn decrypt(&self, room_id: &str, event: &EncryptedRoomEvent) -> Result<Value, String>;
}

/// Mirror of the messenger service's inbound event normalisation.
///
/// * plain events pass through with `unsigned.jaitEncrypted = false`,
/// * a successful crypto decrypt wins and returns the clear event with
///   `unsigned.jaitEncrypted = true`,
/// * otherwise a history decryption is merged *over* the original event while
///   `unsigned` still comes from the original event,
/// * if both paths fail the original event is returned untouched.
pub fn decrypt_messenger_event(
    backend: Option<&dyn CryptoBackend>,
    history: Option<&dyn HistoryLookup>,
    room_id: &str,
    event: Value,
) -> Value {
    let encrypted = match EncryptedRoomEvent::new(event.clone()) {
        Ok(encrypted) => encrypted,
        Err(_) => return with_encrypted_flag(event, false),
    };
    if !encrypted.is_encrypted() {
        return with_encrypted_flag(event, false);
    }
    if let Some(backend) = backend
        && let Ok(decrypted) = backend.decrypt_room_event(&encrypted, room_id)
    {
        return with_encrypted_flag(decrypted, true);
    }
    if let Some(history) = history
        && let Ok(clear) = history.decrypt(room_id, &encrypted)
    {
        return merge_history_clear(event, clear);
    }
    event
}

/// `{...event, unsigned: {...event.unsigned, jaitEncrypted: flag}}` — a spread
/// of a non-object source contributes nothing, exactly like JS.
fn with_encrypted_flag(event: Value, encrypted: bool) -> Value {
    let unsigned = event
        .get("unsigned")
        .filter(|value| value.is_object())
        .cloned()
        .unwrap_or_else(|| json!({}));
    let mut merged = match event {
        Value::Object(map) => Value::Object(map),
        _ => json!({}),
    };
    merged["unsigned"] = unsigned;
    merged["unsigned"]["jaitEncrypted"] = json!(encrypted);
    merged
}

/// `{...event, ...clear, unsigned: {...event.unsigned, jaitEncrypted: true}}`.
fn merge_history_clear(event: Value, clear: Value) -> Value {
    let unsigned = event
        .get("unsigned")
        .filter(|value| value.is_object())
        .cloned()
        .unwrap_or_else(|| json!({}));
    let mut merged = match event {
        Value::Object(map) => Value::Object(map),
        _ => json!({}),
    };
    if let Value::Object(clear_map) = clear {
        for (key, value) in clear_map {
            merged[key] = value;
        }
    }
    merged["unsigned"] = unsigned;
    merged["unsigned"]["jaitEncrypted"] = json!(true);
    merged
}

// ---------------------------------------------------------------------------
// Session wiring
// ---------------------------------------------------------------------------

/// The subset of the persisted Matrix session the runtime needs.
#[derive(Clone, Debug)]
pub struct MatrixSession {
    pub homeserver_url: String,
    pub access_token: String,
    pub user_id: Option<String>,
    pub crypto_store_type: CryptoStoreType,
}

/// Paths the runtime materialises for a session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuntimePaths {
    pub directory: PathBuf,
    pub crypto_path: PathBuf,
    pub sync_file: PathBuf,
}

/// Creates the session directory (`0700`), the crypto store and the sync file
/// path the service hands to `SimpleFsStorageProvider`, and applies the
/// service's `LogService.setLevel(LogLevel.ERROR)` bootstrap.
pub fn prepare_runtime(directory: &Path, session: &MatrixSession) -> io::Result<RuntimePaths> {
    // The TS provider creates the directory with plain `mkdirp` (umask-default
    // permissions), so no explicit chmod here.
    fs::create_dir_all(directory)?;
    let crypto_path = directory.to_path_buf();
    RustSdkCryptoStorageProvider::new(&crypto_path, session.crypto_store_type)?;
    let sync_file = crypto_path.join("sync.json");
    SimpleFsStorageProvider::new(&sync_file)?;
    LogService::set_level(Some(LogLevel::ERROR));
    Ok(RuntimePaths {
        directory: directory.to_path_buf(),
        crypto_path,
        sync_file,
    })
}

/// The runtime's client binding: what `new MatrixClient(...)` receives in the
/// TypeScript service (`homeserverUrl`, `accessToken`, storage, crypto store).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MatrixClient {
    pub homeserver_url: String,
    pub access_token: String,
    pub sync_file: PathBuf,
    pub crypto_path: PathBuf,
    pub crypto_store_type: CryptoStoreType,
}

impl MatrixClient {
    pub fn from_session(
        session: &MatrixSession,
        storage: &SimpleFsStorageProvider,
        crypto: &RustSdkCryptoStorageProvider,
    ) -> MatrixClient {
        MatrixClient {
            homeserver_url: session.homeserver_url.clone(),
            access_token: session.access_token.clone(),
            sync_file: storage.file_path().to_path_buf(),
            crypto_path: crypto.store_file(),
            crypto_store_type: crypto.store_type(),
        }
    }

    /// `userId` is derived from the access token subject by the SDK; the gateway
    /// keeps the value the sync response reported, so it is echoed here.
    pub fn user_id(&self, session: &MatrixSession) -> Option<String> {
        session.user_id.clone()
    }
}

// ---------------------------------------------------------------------------
// Matrix Encrypted Attachments v2 (AES-256-CTR + SHA-256)
// ---------------------------------------------------------------------------

/// Result of encrypting a media attachment for a Matrix encrypted room.
#[derive(Clone, Debug, PartialEq)]
pub struct EncryptedMedia {
    pub ciphertext: Vec<u8>,
    pub file: Value,
}

fn decode_matrix_base64_vec(encoded: &str) -> Option<Vec<u8>> {
    [
        &general_purpose::STANDARD_NO_PAD,
        &general_purpose::STANDARD,
        &general_purpose::URL_SAFE_NO_PAD,
        &general_purpose::URL_SAFE,
    ]
    .iter()
    .find_map(|engine| engine.decode(encoded).ok())
}

fn decode_matrix_base64_fixed<const N: usize>(encoded: &str) -> Option<[u8; N]> {
    if encoded.len() > N.div_ceil(3) * 4 {
        return None;
    }
    decode_matrix_base64_vec(encoded)?.try_into().ok()
}

/// Encrypts attachment bytes according to Matrix Encrypted Attachments v2
/// (`AES-256-CTR`, 64-bit random IV prefix + 64-bit zero counter, unpadded
/// SHA-256 ciphertext hash), matching `matrix-bot-sdk`'s `encryptMedia` and
/// `matrix-encrypt-attachment`.
pub fn encrypt_media(plaintext: &[u8]) -> Result<EncryptedMedia, String> {
    let mut key = [0u8; 32];
    getrandom::fill(&mut key).map_err(|_| "Random key generation failed".to_string())?;
    let mut iv = [0u8; 16];
    getrandom::fill(&mut iv[..8]).map_err(|_| "Random IV generation failed".to_string())?;

    let mut ciphertext = plaintext.to_vec();
    let unbound = UnboundCipherKey::new(&AES_256, &key)
        .map_err(|_| "Attachment cipher initialization failed".to_string())?;
    let encrypting_key = EncryptingKey::ctr(unbound)
        .map_err(|_| "Attachment CTR initialization failed".to_string())?;
    encrypting_key
        .less_safe_encrypt(
            &mut ciphertext,
            EncryptionContext::Iv128(FixedLength::from(iv)),
        )
        .map_err(|_| "Attachment encryption failed".to_string())?;

    let sha256 = general_purpose::STANDARD_NO_PAD.encode(Sha256::digest(&ciphertext));
    let iv_b64 = general_purpose::STANDARD_NO_PAD.encode(iv);
    let key_b64url = general_purpose::URL_SAFE_NO_PAD.encode(key);

    let file = json!({
        "v": "v2",
        "key": {
            "kty": "oct",
            "key_ops": ["encrypt", "decrypt"],
            "alg": "A256CTR",
            "k": key_b64url,
            "ext": true,
        },
        "iv": iv_b64,
        "hashes": {
            "sha256": sha256,
        },
    });
    Ok(EncryptedMedia { ciphertext, file })
}

/// Verifies the SHA-256 digest and decrypts a Matrix v2 encrypted attachment in place.
pub fn decrypt_media(ciphertext: &mut [u8], file: &Value) -> Result<(), String> {
    if file.get("v").and_then(Value::as_str) != Some("v2")
        || file.pointer("/key/kty").and_then(Value::as_str) != Some("oct")
        || file.pointer("/key/alg").and_then(Value::as_str) != Some("A256CTR")
    {
        return Err("Unsupported attachment encryption parameters".to_string());
    }
    let encoded_digest = file
        .pointer("/hashes/sha256")
        .and_then(Value::as_str)
        .ok_or_else(|| "Missing attachment sha256 hash".to_string())?;
    if encoded_digest.len() != 43 {
        return Err("Invalid attachment sha256 hash length".to_string());
    }
    let key = file
        .pointer("/key/k")
        .and_then(Value::as_str)
        .and_then(decode_matrix_base64_fixed::<32>)
        .ok_or_else(|| "Invalid attachment key".to_string())?;
    let iv = file
        .get("iv")
        .and_then(Value::as_str)
        .and_then(decode_matrix_base64_fixed::<16>)
        .ok_or_else(|| "Invalid attachment IV".to_string())?;
    let digest = general_purpose::STANDARD_NO_PAD.encode(Sha256::digest(&*ciphertext));
    if !bool::from(digest.as_bytes().ct_eq(encoded_digest.as_bytes())) {
        return Err("Attachment sha256 hash mismatch".to_string());
    }
    let unbound = UnboundCipherKey::new(&AES_256, &key)
        .map_err(|_| "Attachment cipher initialization failed".to_string())?;
    let decrypting_key = DecryptingKey::ctr(unbound)
        .map_err(|_| "Attachment CTR initialization failed".to_string())?;
    decrypting_key
        .decrypt(ciphertext, DecryptionContext::Iv128(FixedLength::from(iv)))
        .map_err(|_| "Attachment decryption failed".to_string())?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Native Megolm v1 (`m.megolm.v1.aes-sha2`) Group Sessions
// ---------------------------------------------------------------------------

pub const MEGOLM_ALGORITHM: &str = "m.megolm.v1.aes-sha2";
const MEGOLM_MESSAGE_VERSION: u8 = 0x03;
// Matrix Megolm data exchange formats. Only the sharing key includes a signature.
const MEGOLM_EXPORT_VERSION: u8 = 0x01;
const MEGOLM_ROOM_KEY_VERSION: u8 = 0x02;
const MEGOLM_MAC_LEN: usize = 8;
const MEGOLM_SIG_LEN: usize = 64;
const MEGOLM_MAX_ADVANCE_STEPS: u32 = 1_000_000;

struct HkdfOutputLen(usize);

impl hkdf::KeyType for HkdfOutputLen {
    fn len(&self) -> usize {
        self.0
    }
}

fn hmac_sha256_bytes(key: &[u8], data: &[u8]) -> [u8; 32] {
    let key = hmac::Key::new(hmac::HMAC_SHA256, key);
    let tag = hmac::sign(&key, data);
    let mut out = [0u8; 32];
    out.copy_from_slice(tag.as_ref());
    out
}

type MessageKeys = ([u8; 32], [u8; 32], [u8; 16]);

fn hkdf_sha256_80(ikm: &[u8], info: &[u8]) -> Result<MessageKeys, String> {
    let salt = hkdf::Salt::new(hkdf::HKDF_SHA256, &[0u8; 32]);
    let prk = salt.extract(ikm);
    let info_slices = [info];
    let okm = prk
        .expand(&info_slices, HkdfOutputLen(80))
        .map_err(|_| "HKDF expansion failed".to_string())?;
    let mut raw = [0u8; 80];
    okm.fill(&mut raw)
        .map_err(|_| "HKDF key material fill failed".to_string())?;
    let mut aes_key = [0u8; 32];
    let mut mac_key = [0u8; 32];
    let mut aes_iv = [0u8; 16];
    aes_key.copy_from_slice(&raw[0..32]);
    mac_key.copy_from_slice(&raw[32..64]);
    aes_iv.copy_from_slice(&raw[64..80]);
    Ok((aes_key, mac_key, aes_iv))
}

/// Matrix canonical JSON for signing: object keys sorted, no whitespace.
/// Only the shapes built below (string keys and values, string arrays,
/// nested key/signature objects) are signed, so plain string escaping via
/// serde_json matches the canonical form for these ASCII values.
fn canonical_json(value: &Value) -> String {
    match value {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            let parts: Vec<String> = keys
                .iter()
                .map(|key| {
                    format!(
                        "{}:{}",
                        serde_json::to_string(*key).unwrap_or_default(),
                        canonical_json(&map[*key])
                    )
                })
                .collect();
            format!("{{{}}}", parts.join(","))
        }
        Value::Array(items) => {
            let parts: Vec<String> = items.iter().map(canonical_json).collect();
            format!("[{}]", parts.join(","))
        }
        other => serde_json::to_string(other).unwrap_or_default(),
    }
}

/// Verifies a Matrix signed object with the Ed25519 key returned for the device.
fn verify_device_signature(
    signed: &Value,
    user_id: &str,
    key_id: &str,
    key: &VerifyingKey,
) -> Option<()> {
    let mut unsigned = signed.as_object()?.clone();
    let signatures = unsigned.remove("signatures")?;
    unsigned.remove("unsigned");
    let signature = signatures.get(user_id)?.get(key_id)?.as_str()?;
    let signature = Signature::from_bytes(&decode_matrix_base64_fixed(signature)?);
    key.verify_strict(
        canonical_json(&Value::Object(unsigned)).as_bytes(),
        &signature,
    )
    .ok()
}

/// Looks up the signed Curve25519 claim for a specific queried device.
pub fn verified_claimed_curve_key<'a>(
    claim: &'a Value,
    user_id: &str,
    device_id: &str,
    device: &Value,
) -> Option<&'a str> {
    if device.get("user_id")?.as_str()? != user_id
        || device.get("device_id")?.as_str()? != device_id
    {
        return None;
    }
    let key_id = format!("ed25519:{device_id}");
    let public_key = device.get("keys")?.get(key_id.as_str())?.as_str()?;
    let key = VerifyingKey::from_bytes(&decode_matrix_base64_fixed(public_key)?).ok()?;
    verify_device_signature(device, user_id, &key_id, &key)?;

    let keys = claim
        .get("one_time_keys")?
        .get(user_id)?
        .get(device_id)?
        .as_object()?;
    let mut signed_keys = keys
        .iter()
        .filter(|(id, _)| id.starts_with("signed_curve25519:"));
    let (_, signed) = signed_keys.next()?;
    if signed_keys.next().is_some() {
        return None;
    }
    verify_device_signature(signed, user_id, &key_id, &key)?;
    let curve_key = signed.get("key")?.as_str()?;
    decode_matrix_base64_fixed::<32>(curve_key)?;
    Some(curve_key)
}

/// Olm (`m.olm.v1.curve25519-aes-sha2`) key derivation: HKDF-SHA256 chained
/// three times with the peer one-time key as salt and our identity key as
/// info, each round re-extracting from the previous output. This mirrors the
/// libolm/vodozemac `derive_keys` used by the TypeScript SDK crypto machine.
fn olm_derive_keys(
    shared_secret: &[u8],
    their_one_time_key: &[u8; 32],
    our_identity_key: &[u8; 32],
) -> ([u8; 32], [u8; 32]) {
    let mut ikm = shared_secret.to_vec();
    let mut output = [0u8; 64];
    for _ in 0..3 {
        let prk = hmac_sha256_bytes(their_one_time_key, &ikm);
        let mut expanded = Vec::with_capacity(64);
        let mut counter = 1u8;
        while expanded.len() < 64 {
            let mut data = expanded.clone();
            data.extend_from_slice(our_identity_key);
            data.push(counter);
            expanded.extend_from_slice(&hmac_sha256_bytes(&prk, &data));
            counter += 1;
        }
        output.copy_from_slice(&expanded[..64]);
        ikm = output.to_vec();
    }
    let mut aes_key = [0u8; 32];
    let mut mac_key = [0u8; 32];
    aes_key.copy_from_slice(&output[..32]);
    mac_key.copy_from_slice(&output[32..]);
    (aes_key, mac_key)
}

fn x25519_public_key(seed: &[u8; 32]) -> Result<[u8; 32], String> {
    let private = agreement::PrivateKey::from_private_key(&agreement::X25519, seed)
        .map_err(|_| "X25519 key init failed".to_string())?;
    let public = private
        .compute_public_key()
        .map_err(|_| "X25519 public key derivation failed".to_string())?;
    let mut out = [0u8; 32];
    out.copy_from_slice(public.as_ref());
    Ok(out)
}

fn x25519_agree(seed: &[u8; 32], peer_pub: &[u8; 32]) -> Result<Vec<u8>, String> {
    let private = agreement::PrivateKey::from_private_key(&agreement::X25519, seed)
        .map_err(|_| "X25519 key init failed".to_string())?;
    let peer = agreement::UnparsedPublicKey::new(&agreement::X25519, *peer_pub);
    agreement::agree(
        &private,
        peer,
        "X25519 key agreement failed".to_string(),
        |secret| Ok(secret.to_vec()),
    )
}

/// Encrypts an Olm message for the peer key (their identity or one-time
/// Curve25519 key), returning the base64 wire form
/// `ephemeral_pub || 0x01 || iv || ciphertext || mac`.
pub fn olm_encrypt_message(
    identity_seed: &[u8; 32],
    their_key_b64: &str,
    plaintext: &[u8],
) -> Result<String, String> {
    let their_pub = decode_matrix_base64_fixed::<32>(their_key_b64)
        .ok_or_else(|| "Invalid Olm peer Curve25519 key".to_string())?;
    let our_pub = x25519_public_key(identity_seed)?;
    let mut ephemeral_seed = [0u8; 32];
    getrandom::fill(&mut ephemeral_seed)
        .map_err(|_| "Random Olm ephemeral key generation failed".to_string())?;
    let ephemeral_pub = x25519_public_key(&ephemeral_seed)?;
    let mut shared = x25519_agree(&ephemeral_seed, &their_pub)?;
    shared.extend(x25519_agree(identity_seed, &their_pub)?);
    let (aes_key, mac_key) = olm_derive_keys(&shared, &their_pub, &our_pub);
    let mut iv = [0u8; 16];
    getrandom::fill(&mut iv).map_err(|_| "Random Olm IV generation failed".to_string())?;
    let ciphertext = aes_256_cbc_encrypt(&aes_key, &iv, plaintext)?;
    let mut body = iv.to_vec();
    body.extend(&ciphertext);
    let mac = hmac_sha256_bytes(&mac_key, &body);
    let mut raw = ephemeral_pub.to_vec();
    raw.push(0x01);
    raw.extend(&body);
    raw.extend(&mac);
    Ok(general_purpose::STANDARD_NO_PAD.encode(&raw))
}

/// Decrypts an Olm message addressed to our one-time key `one_time_key_seed`
/// from the sender identity key `sender_key_b64`.
pub fn olm_decrypt_message(
    one_time_key_seed: &[u8; 32],
    sender_key_b64: &str,
    ciphertext_b64: &str,
) -> Result<Vec<u8>, String> {
    let sender_pub = decode_matrix_base64_fixed::<32>(sender_key_b64)
        .ok_or_else(|| "Invalid Olm sender Curve25519 key".to_string())?;
    let raw = decode_matrix_base64_vec(ciphertext_b64)
        .ok_or_else(|| "Invalid Olm ciphertext encoding".to_string())?;
    if raw.len() < 32 + 1 + 16 + 16 + 32 {
        return Err("Truncated Olm message".to_string());
    }
    let mut ephemeral_pub = [0u8; 32];
    ephemeral_pub.copy_from_slice(&raw[..32]);
    if raw[32] != 0x01 {
        return Err("Unsupported Olm message version".to_string());
    }
    let our_otk_pub = x25519_public_key(one_time_key_seed)?;
    let mut shared = x25519_agree(one_time_key_seed, &ephemeral_pub)?;
    // Match the sender's two agreements with the addressed key. The caller
    // also tries the device identity as that key when no one-time key was used.
    shared.extend(x25519_agree(one_time_key_seed, &sender_pub)?);
    let (aes_key, mac_key) = olm_derive_keys(&shared, &our_otk_pub, &sender_pub);
    let body = &raw[33..raw.len() - 32];
    let mac = &raw[raw.len() - 32..];
    let expected = hmac_sha256_bytes(&mac_key, body);
    if !bool::from(expected.ct_eq(mac)) {
        return Err("Olm MAC verification failed".to_string());
    }
    let mut iv = [0u8; 16];
    iv.copy_from_slice(&body[..16]);
    aes_256_cbc_decrypt(&aes_key, &iv, &body[16..])
}

fn ratchet_hash(part: &[u8; 32], domain: u8) -> [u8; 32] {
    hmac_sha256_bytes(part, &[domain])
}

/// Advances a Megolm ratchet from `current_index` to `target_index` using the
/// standard 4-component radix-256 skip algorithm.
fn advance_ratchet_to(
    ratchet: &mut [[u8; 32]; 4],
    current_index: u32,
    target_index: u32,
) -> Result<(), String> {
    if target_index < current_index {
        return Err("Cannot rewind Megolm ratchet".to_string());
    }
    if target_index - current_index > MEGOLM_MAX_ADVANCE_STEPS {
        return Err("Megolm message index gap exceeds limit".to_string());
    }
    let mut mask: u32 = 0x00ff_ffff;
    let mut h = 0usize;
    let mut idx = current_index;
    while h < 4 {
        let steps = (target_index >> (24 - h * 8)) - (idx >> (24 - h * 8));
        if steps > 0 {
            for _ in 0..steps {
                ratchet[h] = ratchet_hash(&ratchet[h], h as u8);
            }
            for j in (h + 1)..4 {
                ratchet[j] = ratchet_hash(&ratchet[h], j as u8);
            }
            idx = target_index & !mask;
        }
        mask >>= 8;
        h += 1;
    }
    Ok(())
}

fn megolm_derive_keys(ratchet: &[[u8; 32]; 4]) -> Result<MessageKeys, String> {
    let mut ikm = [0u8; 128];
    for (idx, part) in ratchet.iter().enumerate() {
        ikm[idx * 32..(idx + 1) * 32].copy_from_slice(part);
    }
    hkdf_sha256_80(&ikm, b"MEGOLM_KEYS")
}

fn encode_varint(mut value: u64, out: &mut Vec<u8>) {
    loop {
        let mut byte = (value & 0x7f) as u8;
        value >>= 7;
        if value != 0 {
            byte |= 0x80;
        }
        out.push(byte);
        if value == 0 {
            break;
        }
    }
}

fn decode_varint(input: &[u8]) -> Result<(u64, &[u8]), String> {
    let mut result = 0u64;
    let mut shift = 0u32;
    for (idx, &byte) in input.iter().enumerate() {
        if shift >= 64 {
            return Err("Megolm varint overflow".to_string());
        }
        result |= u64::from(byte & 0x7f) << shift;
        if (byte & 0x80) == 0 {
            return Ok((result, &input[idx + 1..]));
        }
        shift += 7;
    }
    Err("Truncated Megolm varint".to_string())
}

fn encode_megolm_protobuf(message_index: u32, ciphertext: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(ciphertext.len() + 16);
    out.push(0x08); // field 1, varint
    encode_varint(u64::from(message_index), &mut out);
    out.push(0x12); // field 2, length-delimited bytes
    encode_varint(ciphertext.len() as u64, &mut out);
    out.extend_from_slice(ciphertext);
    out
}

fn decode_megolm_protobuf(mut input: &[u8]) -> Result<(u32, Vec<u8>), String> {
    let mut message_index: Option<u32> = None;
    let mut ciphertext: Option<Vec<u8>> = None;
    while !input.is_empty() {
        let (tag, rest) = decode_varint(input)?;
        let field = tag >> 3;
        let wire_type = tag & 0x07;
        match (field, wire_type) {
            (1, 0) => {
                let (val, next) = decode_varint(rest)?;
                message_index = Some(
                    u32::try_from(val)
                        .map_err(|_| "Megolm message index exceeds u32".to_string())?,
                );
                input = next;
            }
            (2, 2) => {
                let (len, next) = decode_varint(rest)?;
                let len = usize::try_from(len)
                    .map_err(|_| "Megolm ciphertext length overflow".to_string())?;
                if next.len() < len {
                    return Err("Truncated Megolm ciphertext field".to_string());
                }
                ciphertext = Some(next[..len].to_vec());
                input = &next[len..];
            }
            (_, 0) => {
                let (_, next) = decode_varint(rest)?;
                input = next;
            }
            (_, 2) => {
                let (len, next) = decode_varint(rest)?;
                let len =
                    usize::try_from(len).map_err(|_| "Invalid Megolm field length".to_string())?;
                if next.len() < len {
                    return Err("Truncated Megolm unknown field".to_string());
                }
                input = &next[len..];
            }
            _ => return Err("Unsupported Megolm protobuf wire type".to_string()),
        }
    }
    Ok((
        message_index.ok_or_else(|| "Missing Megolm message index".to_string())?,
        ciphertext.ok_or_else(|| "Missing Megolm ciphertext".to_string())?,
    ))
}

fn aes_256_cbc_encrypt(key: &[u8; 32], iv: &[u8; 16], plaintext: &[u8]) -> Result<Vec<u8>, String> {
    let unbound = UnboundCipherKey::new(&AES_256, key)
        .map_err(|_| "Megolm AES key init failed".to_string())?;
    let cipher = PaddedBlockEncryptingKey::cbc_pkcs7(unbound)
        .map_err(|_| "Megolm CBC cipher init failed".to_string())?;
    let mut buf = plaintext.to_vec();
    cipher
        .less_safe_encrypt(&mut buf, EncryptionContext::Iv128(FixedLength::from(*iv)))
        .map_err(|_| "Megolm AES-CBC encryption failed".to_string())?;
    Ok(buf)
}

fn aes_256_cbc_decrypt(
    key: &[u8; 32],
    iv: &[u8; 16],
    ciphertext: &[u8],
) -> Result<Vec<u8>, String> {
    let unbound = UnboundCipherKey::new(&AES_256, key)
        .map_err(|_| "Megolm AES key init failed".to_string())?;
    let cipher = PaddedBlockDecryptingKey::cbc_pkcs7(unbound)
        .map_err(|_| "Megolm CBC decipher init failed".to_string())?;
    let mut buf = ciphertext.to_vec();
    let plain = cipher
        .decrypt(&mut buf, DecryptionContext::Iv128(FixedLength::from(*iv)))
        .map_err(|_| "Megolm AES-CBC decryption failed".to_string())?;
    Ok(plain.to_vec())
}

/// Outbound Megolm v1 (`m.megolm.v1.aes-sha2`) group session.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MegolmOutboundSession {
    ratchet: [[u8; 32]; 4],
    message_index: u32,
    signing_seed: [u8; 32],
}

fn session_key_bytes(
    version: u8,
    index: u32,
    ratchet: &[[u8; 32]; 4],
    public_key: &[u8; 32],
) -> Vec<u8> {
    let mut raw = Vec::with_capacity(
        165 + if version == MEGOLM_ROOM_KEY_VERSION {
            MEGOLM_SIG_LEN
        } else {
            0
        },
    );
    raw.push(version);
    raw.extend_from_slice(&index.to_be_bytes());
    raw.extend_from_slice(ratchet.as_flattened());
    raw.extend_from_slice(public_key);
    raw
}

impl MegolmOutboundSession {
    pub fn new() -> Result<Self, String> {
        let mut ratchet = [[0u8; 32]; 4];
        for part in &mut ratchet {
            getrandom::fill(part).map_err(|_| "Random ratchet generation failed".to_string())?;
        }
        let mut signing_seed = [0u8; 32];
        getrandom::fill(&mut signing_seed)
            .map_err(|_| "Random signing key generation failed".to_string())?;
        Ok(Self {
            ratchet,
            message_index: 0,
            signing_seed,
        })
    }

    fn signing_key(&self) -> SigningKey {
        SigningKey::from_bytes(&self.signing_seed)
    }

    pub fn verifying_key_bytes(&self) -> [u8; 32] {
        self.signing_key().verifying_key().to_bytes()
    }

    pub fn session_id(&self) -> String {
        general_purpose::STANDARD_NO_PAD.encode(self.verifying_key_bytes())
    }

    pub fn message_index(&self) -> u32 {
        self.message_index
    }

    /// Export format (version 1) for backup and local storage.
    pub fn export_session_key(&self) -> String {
        general_purpose::STANDARD_NO_PAD.encode(session_key_bytes(
            MEGOLM_EXPORT_VERSION,
            self.message_index,
            &self.ratchet,
            &self.verifying_key_bytes(),
        ))
    }

    /// Signed sharing key for m.megolm.v1 (wire format version 2).
    pub fn session_key_v1(&self) -> String {
        let mut raw = session_key_bytes(
            MEGOLM_ROOM_KEY_VERSION,
            self.message_index,
            &self.ratchet,
            &self.verifying_key_bytes(),
        );
        let sig = self.signing_key().sign(&raw);
        raw.extend_from_slice(&sig.to_bytes());
        general_purpose::STANDARD_NO_PAD.encode(raw)
    }

    /// Encrypts a Matrix room event payload and advances the Megolm ratchet by one step.
    pub fn encrypt(
        &mut self,
        room_id: &str,
        event_type: &str,
        content: &Value,
    ) -> Result<String, String> {
        let payload = json!({
            "room_id": room_id,
            "type": event_type,
            "content": content,
        });
        let plaintext = serde_json::to_vec(&payload)
            .map_err(|_| "Megolm payload serialization failed".to_string())?;
        let (aes_key, mac_key, aes_iv) = megolm_derive_keys(&self.ratchet)?;
        let ct = aes_256_cbc_encrypt(&aes_key, &aes_iv, &plaintext)?;
        let proto = encode_megolm_protobuf(self.message_index, &ct);

        let mut wire = Vec::with_capacity(1 + proto.len() + MEGOLM_MAC_LEN + MEGOLM_SIG_LEN);
        wire.push(MEGOLM_MESSAGE_VERSION);
        wire.extend_from_slice(&proto);
        let mac = hmac_sha256_bytes(&mac_key, &wire);
        wire.extend_from_slice(&mac[..MEGOLM_MAC_LEN]);
        let sig = self.signing_key().sign(&wire);
        wire.extend_from_slice(&sig.to_bytes());

        let next_index = self
            .message_index
            .checked_add(1)
            .ok_or_else(|| "Megolm message index overflow".to_string())?;
        advance_ratchet_to(&mut self.ratchet, self.message_index, next_index)?;
        self.message_index = next_index;

        Ok(general_purpose::STANDARD_NO_PAD.encode(wire))
    }

    /// Encrypts an event into the exact `m.room.encrypted` content object that
    /// `matrix-bot-sdk` / `@matrix-org/matrix-sdk-crypto-nodejs` sends on the wire,
    /// lifting `m.relates_to` to the outer content when present (MSC2677 / Matrix spec).
    pub fn encrypt_room_event(
        &mut self,
        room_id: &str,
        event_type: &str,
        content: &Value,
        sender_key: &str,
        device_id: &str,
    ) -> Result<Value, String> {
        let ciphertext = self.encrypt(room_id, event_type, content)?;
        let mut encrypted = json!({
            "algorithm": MEGOLM_ALGORITHM,
            "ciphertext": ciphertext,
            "device_id": device_id,
            "sender_key": sender_key,
            "session_id": self.session_id(),
        });
        if let Some(relates_to) = content.get("m.relates_to").filter(|v| v.is_object()) {
            encrypted["m.relates_to"] = relates_to.clone();
        }
        Ok(encrypted)
    }
}

/// Inbound Megolm v1 (`m.megolm.v1.aes-sha2`) group session.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MegolmInboundSession {
    initial_ratchet: [[u8; 32]; 4],
    initial_index: u32,
    verifying_key: [u8; 32],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    export_metadata: Option<RoomKeyExportMetadata>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    matrix_sender: Option<String>,
}

// Backups use flat claimed keys. Native device messages carry the existing
// Ed25519 device signatures instead. Preserve either representation on export.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum ClaimedKeys {
    Public(HashMap<String, String>),
    Signed { ed25519: HashMap<String, String> },
}

impl Default for ClaimedKeys {
    fn default() -> Self {
        Self::Public(HashMap::new())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct RoomKeyExportMetadata {
    sender_key: String,
    #[serde(default)]
    sender_claimed_keys: ClaimedKeys,
    #[serde(default)]
    forwarding_curve25519_key_chain: Vec<String>,
}

impl MegolmInboundSession {
    /// Accept a Matrix export or a signed sharing key. A live signed key
    /// must never be treated as an unsigned export if its signature is missing.
    pub fn from_session_key(encoded: &str) -> Result<Self, String> {
        Self::decode_session_key(encoded, false)
    }

    fn decode_session_key(encoded: &str, restoring_backup: bool) -> Result<Self, String> {
        let raw = decode_matrix_base64_vec(encoded)
            .ok_or_else(|| "Invalid base64 Megolm session key".to_string())?;
        let body = match (raw.first().copied(), raw.len()) {
            (Some(MEGOLM_EXPORT_VERSION), 165) => &raw[..],
            // Older native backups reversed the two version tags. Permit
            // their short form only during explicit backup restoration.
            (Some(MEGOLM_ROOM_KEY_VERSION), 165) if restoring_backup => &raw[..],
            (Some(MEGOLM_ROOM_KEY_VERSION | MEGOLM_EXPORT_VERSION), 229) => {
                let signed = &raw[..165];
                let sig_bytes: [u8; 64] = raw[165..229]
                    .try_into()
                    .map_err(|_| "Invalid Megolm v2 signature length".to_string())?;
                let pub_bytes: [u8; 32] = raw[133..165]
                    .try_into()
                    .map_err(|_| "Invalid Megolm v2 key length".to_string())?;
                let vk = VerifyingKey::from_bytes(&pub_bytes)
                    .map_err(|_| "Invalid Megolm Ed25519 public key".to_string())?;
                let sig = Signature::from_bytes(&sig_bytes);
                vk.verify(signed, &sig)
                    .map_err(|_| "Megolm v2 room key signature verification failed".to_string())?;
                signed
            }
            (None, _) => return Err("Empty Megolm session key".to_string()),
            (Some(MEGOLM_EXPORT_VERSION | MEGOLM_ROOM_KEY_VERSION), _) => {
                return Err("Invalid Megolm session key length".to_string());
            }
            _ => return Err("Unsupported Megolm session key version".to_string()),
        };
        let initial_index = u32::from_be_bytes(
            body[1..5]
                .try_into()
                .map_err(|_| "Invalid Megolm session index".to_string())?,
        );
        let mut initial_ratchet = [[0u8; 32]; 4];
        for (idx, part) in initial_ratchet.iter_mut().enumerate() {
            part.copy_from_slice(&body[5 + idx * 32..5 + (idx + 1) * 32]);
        }
        let mut verifying_key = [0u8; 32];
        verifying_key.copy_from_slice(&body[133..165]);
        // Validate the Ed25519 key upfront so malformed keys fail on import.
        VerifyingKey::from_bytes(&verifying_key)
            .map_err(|_| "Invalid Megolm Ed25519 public key".to_string())?;
        Ok(Self {
            initial_ratchet,
            initial_index,
            verifying_key,
            export_metadata: None,
            matrix_sender: None,
        })
    }

    pub fn session_id(&self) -> String {
        general_purpose::STANDARD_NO_PAD.encode(self.verifying_key)
    }

    /// Re-encode the initial state for backup restore.
    pub fn export_session_key(&self) -> String {
        general_purpose::STANDARD_NO_PAD.encode(session_key_bytes(
            MEGOLM_EXPORT_VERSION,
            self.initial_index,
            &self.initial_ratchet,
            &self.verifying_key,
        ))
    }

    pub fn initial_index(&self) -> u32 {
        self.initial_index
    }

    /// Decrypts a Megolm v1 ciphertext and validates signature, MAC, and room binding.
    pub fn decrypt(&self, room_id: &str, ciphertext_b64: &str) -> Result<(u32, Value), String> {
        let wire = decode_matrix_base64_vec(ciphertext_b64)
            .ok_or_else(|| "Invalid base64 Megolm ciphertext".to_string())?;
        if wire.len() < 1 + MEGOLM_MAC_LEN + MEGOLM_SIG_LEN {
            return Err("Megolm ciphertext too short".to_string());
        }
        if wire[0] != MEGOLM_MESSAGE_VERSION {
            return Err("Unsupported Megolm message version".to_string());
        }
        let sig_offset = wire.len() - MEGOLM_SIG_LEN;
        let signed_part = &wire[..sig_offset];
        let sig_bytes: [u8; 64] = wire[sig_offset..]
            .try_into()
            .map_err(|_| "Invalid Megolm signature length".to_string())?;
        let vk = VerifyingKey::from_bytes(&self.verifying_key)
            .map_err(|_| "Invalid Megolm verifying key".to_string())?;
        vk.verify(signed_part, &Signature::from_bytes(&sig_bytes))
            .map_err(|_| "Megolm Ed25519 signature verification failed".to_string())?;

        let mac_offset = signed_part.len() - MEGOLM_MAC_LEN;
        let body = &signed_part[..mac_offset];
        let mac = &signed_part[mac_offset..];
        let (index, ct) = decode_megolm_protobuf(&body[1..])?;
        if index < self.initial_index {
            return Err("Megolm message index precedes known ratchet".to_string());
        }

        let mut ratchet = self.initial_ratchet;
        advance_ratchet_to(&mut ratchet, self.initial_index, index)?;
        let (aes_key, mac_key, aes_iv) = megolm_derive_keys(&ratchet)?;
        let expected_mac = hmac_sha256_bytes(&mac_key, body);
        if !bool::from(expected_mac[..MEGOLM_MAC_LEN].ct_eq(mac)) {
            return Err("Megolm MAC verification failed".to_string());
        }
        let plaintext = aes_256_cbc_decrypt(&aes_key, &aes_iv, &ct)?;
        let clear: Value = serde_json::from_slice(&plaintext)
            .map_err(|_| "Megolm decrypted payload is not valid JSON".to_string())?;
        if clear.get("room_id").and_then(Value::as_str) != Some(room_id) {
            return Err("Megolm room_id mismatch".to_string());
        }
        Ok((index, clear))
    }
}

// ---------------------------------------------------------------------------
// Native `m.megolm_backup.v1.curve25519-aes-sha2` Backup Decryption
// ---------------------------------------------------------------------------

/// Native Curve25519 + HKDF-SHA256 + AES-256-CBC + HMAC-SHA256 implementation
/// of `m.megolm_backup.v1.curve25519-aes-sha2` backup key decryption.
#[derive(Clone, Copy, Debug, Default)]
pub struct NativeBackupCrypto;

impl NativeBackupCrypto {
    pub fn encrypt_session_for_public_key(
        public_key_b64: &str,
        plaintext_json: &str,
    ) -> Result<EncryptedSession, String> {
        let peer_pub = decode_matrix_base64_fixed::<32>(public_key_b64)
            .ok_or_else(|| "Invalid backup Curve25519 public key".to_string())?;
        let mut ephemeral_seed = [0u8; 32];
        getrandom::fill(&mut ephemeral_seed)
            .map_err(|_| "Random ephemeral key generation failed".to_string())?;
        let ephemeral =
            agreement::PrivateKey::from_private_key(&agreement::X25519, &ephemeral_seed)
                .map_err(|_| "Ephemeral X25519 key init failed".to_string())?;
        let ephemeral_pub = ephemeral
            .compute_public_key()
            .map_err(|_| "Ephemeral X25519 public key derivation failed".to_string())?;
        let peer = agreement::UnparsedPublicKey::new(&agreement::X25519, peer_pub);
        let shared = agreement::agree(
            &ephemeral,
            peer,
            "X25519 key agreement failed".to_string(),
            |secret| Ok(secret.to_vec()),
        )?;
        let (aes_key, mac_key, aes_iv) = hkdf_sha256_80(&shared, b"")?;
        let ciphertext = aes_256_cbc_encrypt(&aes_key, &aes_iv, plaintext_json.as_bytes())?;
        let mac = hmac_sha256_bytes(&mac_key, &ciphertext);
        Ok(EncryptedSession {
            ephemeral: general_purpose::STANDARD_NO_PAD.encode(ephemeral_pub.as_ref()),
            ciphertext: general_purpose::STANDARD_NO_PAD.encode(ciphertext),
            mac: general_purpose::STANDARD_NO_PAD.encode(&mac[..MEGOLM_MAC_LEN]),
        })
    }

    pub fn decrypt_session_sync(
        &self,
        key: &RecoveryKey,
        session: &EncryptedSession,
    ) -> Result<String, String> {
        let private = agreement::PrivateKey::from_private_key(&agreement::X25519, key.bytes())
            .map_err(|_| "Invalid backup recovery private key".to_string())?;
        let ephemeral_bytes = decode_matrix_base64_fixed::<32>(&session.ephemeral)
            .ok_or_else(|| "Invalid backup ephemeral key".to_string())?;
        let ciphertext = decode_matrix_base64_vec(&session.ciphertext)
            .ok_or_else(|| "Invalid backup ciphertext".to_string())?;
        let mac = decode_matrix_base64_fixed::<MEGOLM_MAC_LEN>(&session.mac)
            .ok_or_else(|| "Invalid backup MAC".to_string())?;
        let peer = agreement::UnparsedPublicKey::new(&agreement::X25519, ephemeral_bytes);
        let shared = agreement::agree(
            &private,
            peer,
            "X25519 backup agreement failed".to_string(),
            |secret| Ok(secret.to_vec()),
        )?;
        let (aes_key, mac_key, aes_iv) = hkdf_sha256_80(&shared, b"")?;
        let expected_mac = hmac_sha256_bytes(&mac_key, &ciphertext);
        if !bool::from(expected_mac[..MEGOLM_MAC_LEN].ct_eq(&mac)) {
            return Err("Backup session MAC verification failed".to_string());
        }
        let plain = aes_256_cbc_decrypt(&aes_key, &aes_iv, &ciphertext)?;
        String::from_utf8(plain).map_err(|_| "Backup session plaintext is not UTF-8".to_string())
    }
}

impl BackupCrypto for NativeBackupCrypto {
    fn public_key(&self, key: &RecoveryKey) -> Result<String, String> {
        let private = agreement::PrivateKey::from_private_key(&agreement::X25519, key.bytes())
            .map_err(|_| "Invalid backup recovery private key".to_string())?;
        let public = private
            .compute_public_key()
            .map_err(|_| "Backup public key derivation failed".to_string())?;
        Ok(general_purpose::STANDARD_NO_PAD.encode(public.as_ref()))
    }

    fn decrypt_session<'a>(
        &'a self,
        key: &'a RecoveryKey,
        session: &'a EncryptedSession,
    ) -> CryptoFuture<'a, String> {
        let result = self.decrypt_session_sync(key, session);
        Box::pin(async move { result })
    }
}

// ---------------------------------------------------------------------------
// Native Matrix Crypto Store (device identity + Megolm sessions + CryptoBackend)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Serialize, Deserialize)]
struct OneTimeKeySeed {
    id: u64,
    seed: [u8; 32],
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct PersistedDeviceIdentity {
    curve25519_seed: [u8; 32],
    ed25519_seed: [u8; 32],
    /// Unconsumed one-time key seeds peers can claim for Olm sessions.
    #[serde(default)]
    one_time_keys: Vec<OneTimeKeySeed>,
    #[serde(default)]
    next_one_time_key_id: u64,
    /// Whether the current pool was uploaded since the last refill need.
    #[serde(default)]
    one_time_keys_uploaded: bool,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    olm_sessions: HashMap<String, Vec<Value>>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct PersistedRoomCrypto {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    outbound: Option<MegolmOutboundSession>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    inbound: HashMap<String, MegolmInboundSession>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    room_id: Option<String>,
    /// Outbound session the room key was last shared with member devices for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[serde(rename = "olm_v1_shared_session_id")]
    shared_session_id: Option<String>,
    /// Sorted `user_id/device_id` list the room key was last shared with.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    shared_devices: Vec<String>,
    /// Bind recovery replies to the original sender and Curve25519 device.
    #[serde(
        default,
        rename = "matrix_requested_sessions",
        skip_serializing_if = "HashMap::is_empty"
    )]
    requested_sessions: HashMap<String, (String, String)>,
}

/// Persistent native Matrix E2EE runtime state backed by `RustSdkCryptoStorageProvider`.
///
/// Owns the device's Curve25519/Ed25519 identity and per-room Megolm outbound
/// and inbound sessions, persisting them in `<crypto_dir>/bot-sdk.json` and
/// `<crypto_dir>/<sha512(roomId)>.json`.
pub struct NativeMatrixCryptoStore {
    storage: RustSdkCryptoStorageProvider,
    identity: PersistedDeviceIdentity,
    rooms: HashMap<String, PersistedRoomCrypto>,
}

impl NativeMatrixCryptoStore {
    pub fn open(path: impl Into<PathBuf>, device_id: Option<&str>) -> io::Result<Self> {
        let mut storage = RustSdkCryptoStorageProvider::new(path, CryptoStoreType::Legacy)?;
        if let Some(id) = device_id
            && storage.device_id().as_deref() != Some(id)
        {
            storage.set_device_id(Some(id))?;
        }
        let identity = storage
            .storage
            .get("jaitDeviceIdentity")
            .and_then(|v| serde_json::from_value::<PersistedDeviceIdentity>(v.clone()).ok());
        let identity = match identity {
            Some(existing) => existing,
            None => {
                let mut curve25519_seed = [0u8; 32];
                let mut ed25519_seed = [0u8; 32];
                getrandom::fill(&mut curve25519_seed)
                    .map_err(|_| io::Error::other("Random Curve25519 key generation failed"))?;
                getrandom::fill(&mut ed25519_seed)
                    .map_err(|_| io::Error::other("Random Ed25519 key generation failed"))?;
                let fresh = PersistedDeviceIdentity {
                    curve25519_seed,
                    ed25519_seed,
                    one_time_keys: Vec::new(),
                    next_one_time_key_id: 0,
                    one_time_keys_uploaded: false,
                    olm_sessions: HashMap::new(),
                };
                storage.storage["jaitDeviceIdentity"] =
                    serde_json::to_value(&fresh).expect("serializable identity");
                storage.persist()?;
                fresh
            }
        };
        Ok(Self {
            storage,
            identity,
            rooms: HashMap::new(),
        })
    }

    pub fn device_id(&self) -> Option<String> {
        self.storage.device_id()
    }

    pub fn device_curve25519_key(&self) -> Result<String, String> {
        let private = agreement::PrivateKey::from_private_key(
            &agreement::X25519,
            &self.identity.curve25519_seed,
        )
        .map_err(|_| "Device Curve25519 key invalid".to_string())?;
        let public = private
            .compute_public_key()
            .map_err(|_| "Device Curve25519 public key derivation failed".to_string())?;
        Ok(general_purpose::STANDARD_NO_PAD.encode(public.as_ref()))
    }

    pub fn device_ed25519_key(&self) -> String {
        let vk = SigningKey::from_bytes(&self.identity.ed25519_seed).verifying_key();
        general_purpose::STANDARD_NO_PAD.encode(vk.to_bytes())
    }

    fn persist_identity(&mut self) -> Result<(), String> {
        self.storage.storage["jaitDeviceIdentity"] = serde_json::to_value(&self.identity)
            .map_err(|_| "Failed to serialize identity".to_string())?;
        self.storage
            .persist()
            .map_err(|_| "Failed to persist identity".to_string())
    }

    /// Tops the one-time key pool up to `target` fresh Curve25519 seeds.
    fn refill_one_time_keys(&mut self, target: usize) -> Result<(), String> {
        while self.identity.one_time_keys.len() < target {
            let mut seed = [0u8; 32];
            getrandom::fill(&mut seed)
                .map_err(|_| "Random one-time key generation failed".to_string())?;
            let id = self.identity.next_one_time_key_id;
            self.identity.next_one_time_key_id += 1;
            self.identity
                .one_time_keys
                .push(OneTimeKeySeed { id, seed });
        }
        Ok(())
    }

    /// Whether device/one-time keys should be (re)uploaded: never uploaded,
    /// or the pool dropped below the refill threshold after consumption.
    pub fn one_time_keys_need_upload(&mut self) -> bool {
        !self.identity.one_time_keys_uploaded || self.identity.one_time_keys.len() < 10
    }

    pub fn mark_one_time_keys_uploaded(&mut self) -> Result<(), String> {
        self.identity.one_time_keys_uploaded = true;
        self.persist_identity()
    }

    /// The signed `/keys/upload` body: our device keys plus 50 one-time keys
    /// (refilling the pool first). Signatures cover the canonical JSON of
    /// each signed object, as homeservers verify them.
    pub fn device_keys_upload_body(&mut self, user_id: &str) -> Result<Value, String> {
        self.refill_one_time_keys(50)?;
        self.identity.one_time_keys_uploaded = false;
        self.persist_identity()?;
        let device_id = self.storage.device_id().unwrap_or_default();
        let curve_key_id = format!("curve25519:{device_id}");
        let ed_key_id = format!("ed25519:{device_id}");
        let signer = SigningKey::from_bytes(&self.identity.ed25519_seed);
        let sign = |value: &Value| {
            general_purpose::STANDARD_NO_PAD
                .encode(signer.sign(canonical_json(value).as_bytes()).to_bytes())
        };
        let mut device_keys = json!({
            "user_id": user_id,
            "device_id": device_id,
            "algorithms": ["m.olm.v1.curve25519-aes-sha2", "m.megolm.v1.aes-sha2"],
            "keys": {
                curve_key_id: self.device_curve25519_key()?,
                ed_key_id.clone(): self.device_ed25519_key(),
            },
        });
        let device_signature = sign(&device_keys);
        device_keys["signatures"] = json!({ user_id: { ed_key_id.clone(): device_signature } });
        let mut one_time_keys = serde_json::Map::new();
        for key in &self.identity.one_time_keys {
            let pub_b64 = general_purpose::STANDARD_NO_PAD.encode(x25519_public_key(&key.seed)?);
            let unsigned = json!({ "key": pub_b64 });
            let signature = sign(&unsigned);
            one_time_keys.insert(
                format!("signed_curve25519:{}", key.id),
                json!({
                    "key": pub_b64,
                    "signatures": { user_id: { ed_key_id.clone(): signature } },
                }),
            );
        }
        Ok(json!({
            "device_keys": device_keys,
            "one_time_keys": one_time_keys,
        }))
    }

    fn load_room(&mut self, room_id: &str) -> &mut PersistedRoomCrypto {
        if !self.rooms.contains_key(room_id) {
            let room_file = self.storage.room_file(room_id);
            let mut loaded = read_json_file(&room_file)
                .and_then(|v| serde_json::from_value::<PersistedRoomCrypto>(v).ok())
                .unwrap_or_default();
            if loaded.room_id.is_none() {
                loaded.room_id = Some(room_id.to_owned());
            }
            self.rooms.insert(room_id.to_owned(), loaded);
        }
        self.rooms.get_mut(room_id).expect("room loaded")
    }

    fn persist_room(&mut self, room_id: &str) -> Result<(), String> {
        let Some(room) = self.rooms.get(room_id) else {
            return Ok(());
        };
        let room_file = self.storage.room_file(room_id);
        let encoded = serde_json::to_value(room)
            .map_err(|_| "Failed to serialize room crypto state".to_string())?;
        write_json_file(&room_file, &encoded)
            .map_err(|_| "Failed to write room crypto state".to_string())?;
        self.storage
            .store_room(
                room_id,
                json!({
                    "algorithm": MEGOLM_ALGORITHM,
                    "sessionId": room.outbound.as_ref().map(MegolmOutboundSession::session_id),
                }),
            )
            .map_err(|_| "Failed to update crypto room index".to_string())
    }

    /// Imports a Megolm inbound session key (`v1` or `v2`) for `room_id`.
    /// Keeps the earlier `initial_index` if the same `session_id` is already known.
    pub fn import_inbound_session(
        &mut self,
        room_id: &str,
        session_key: &str,
    ) -> Result<String, String> {
        let inbound = MegolmInboundSession::from_session_key(session_key)?;
        self.store_inbound_session(room_id, inbound)
    }

    fn store_inbound_session(
        &mut self,
        room_id: &str,
        inbound: MegolmInboundSession,
    ) -> Result<String, String> {
        let session_id = inbound.session_id();
        let room = self.load_room(room_id);
        let existing = room.inbound.get(&session_id);
        let replace = existing.is_none_or(|existing| {
            inbound.initial_index() < existing.initial_index()
                || (inbound.initial_index() == existing.initial_index()
                    && inbound.initial_ratchet == existing.initial_ratchet
                    && existing.export_metadata.is_none()
                    && inbound.export_metadata.is_some())
        });
        if replace {
            room.inbound.insert(session_id.clone(), inbound);
            self.persist_room(room_id)?;
        }
        Ok(session_id)
    }

    /// Returns the exportable Megolm key for the room's current outbound session, if any.
    pub fn outbound_session_key(&mut self, room_id: &str) -> Option<String> {
        self.load_room(room_id)
            .outbound
            .as_ref()
            .map(MegolmOutboundSession::export_session_key)
    }

    /// Encrypts an event for `room_id`, creating and persisting a room Megolm
    /// session (and mirroring it as an inbound session so our own events decrypt
    /// on sync) when none exists yet.
    /// Creates the outbound Megolm session for `room_id` when none exists yet
    /// (mirroring it as an inbound session so our own events decrypt on sync)
    /// and returns its session id.
    fn ensure_outbound_session(&mut self, room_id: &str) -> Result<String, String> {
        if self.load_room(room_id).outbound.is_none() {
            let sender_key = self.device_curve25519_key()?;
            let outbound = MegolmOutboundSession::new()?;
            let mut inbound =
                MegolmInboundSession::from_session_key(&outbound.export_session_key())?;
            inbound.export_metadata = Some(RoomKeyExportMetadata {
                sender_key,
                sender_claimed_keys: ClaimedKeys::Public(HashMap::from([(
                    "ed25519".to_owned(),
                    self.device_ed25519_key(),
                )])),
                forwarding_curve25519_key_chain: Vec::new(),
            });
            let session_id = outbound.session_id();
            let room = self.load_room(room_id);
            room.inbound.insert(session_id.clone(), inbound);
            room.outbound = Some(outbound);
            self.persist_room(room_id)?;
            return Ok(session_id);
        }
        Ok(self
            .load_room(room_id)
            .outbound
            .as_ref()
            .expect("outbound session initialized")
            .session_id())
    }

    /// Whether the current outbound session key still needs sharing with the
    /// given sorted `user_id/device_id` set (new session or changed devices).
    pub fn room_key_share_pending(
        &mut self,
        room_id: &str,
        devices: &[String],
    ) -> Result<bool, String> {
        let session_id = self.ensure_outbound_session(room_id)?;
        let room = self.load_room(room_id);
        Ok(
            room.shared_session_id.as_deref() != Some(session_id.as_str())
                || room.shared_devices != devices,
        )
    }

    /// Records that the current outbound session key was shared with `devices`.
    pub fn mark_room_key_shared(
        &mut self,
        room_id: &str,
        devices: &[String],
    ) -> Result<(), String> {
        let session_id = self.ensure_outbound_session(room_id)?;
        let room = self.load_room(room_id);
        room.shared_session_id = Some(session_id);
        room.shared_devices = devices.to_vec();
        self.persist_room(room_id)
    }

    /// The `m.room_key` to-device content for the room's current outbound
    /// session, with sender claimed keys signed by our Ed25519 identity.
    pub fn room_key_to_device_content(&mut self, room_id: &str) -> Result<Value, String> {
        self.ensure_outbound_session(room_id)?;
        let (session_id, session_key) = {
            let outbound = self
                .load_room(room_id)
                .outbound
                .as_ref()
                .expect("outbound session ensured");
            (outbound.session_id(), outbound.session_key_v1())
        };
        let sender_key = self.device_curve25519_key()?;
        let sender_pub = decode_matrix_base64_fixed::<32>(&sender_key)
            .ok_or_else(|| "Invalid device Curve25519 key".to_string())?;
        // Matrix claimed keys are public key strings. The signature over
        // the Curve25519 sender key is separate from the Ed25519 public key.
        Ok(json!({
            "room_id": room_id,
            "session_id": session_id,
            "session_key": session_key,
            "algorithm": MEGOLM_ALGORITHM,
            "sender_key": sender_key,
            "sender_claimed_keys": { "ed25519": self.device_ed25519_key() },
            "sender_key_signatures": self.sender_key_signatures(&sender_pub),
            "forwarding_curve25519_key_chain": [],
        }))
    }

    /// Decrypts an `m.room_key` to-device message and imports its session.
    /// Tries each unconsumed one-time key seed (consuming the one that
    /// matches), then the identity-key fallback peers use when no one-time
    /// key was claimable. A content body whose sender or claimed Curve25519
    /// key disagrees with the authenticated Olm sender is rejected without
    /// importing the session (the matching one-time key may already be
    /// consumed by the successful decryption).
    pub fn decrypt_room_key_to_device(
        &mut self,
        sender_key_b64: &str,
        ciphertext_b64: &str,
    ) -> Result<(), String> {
        let content = self.decrypt_to_device_content(sender_key_b64, ciphertext_b64)?;
        // The decrypted content must name the same Curve25519 key that the
        // Olm message authenticated as its sender, matching the TypeScript
        // SDK crypto machine: a content body claiming a different sender is
        // rejected and nothing is imported.
        let content_sender = content.get("sender_key").and_then(Value::as_str);
        if content_sender != Some(sender_key_b64) {
            return Err("Room key sender does not match the Olm sender key".to_string());
        }
        if let Some(claimed_curve) = content
            .pointer("/sender_claimed_keys/curve25519")
            .and_then(Value::as_str)
            && claimed_curve != sender_key_b64
        {
            return Err(
                "Room key claimed Curve25519 key does not match the Olm sender key".to_string(),
            );
        }
        self.import_sessions(&[content], false)?;
        Ok(())
    }

    // Use the existing device identity in both directions.
    // The pinned vodozemac pickle layout is covered by the interoperability test.
    /// Build Matrix to-device content after verifying both signatures on the claim.
    pub fn matrix_key_delivery(
        &mut self,
        sender: &str,
        recipient: &str,
        device_id: &str,
        device: &Value,
        claim: &Value,
        content: &Value,
    ) -> Option<Value> {
        use vodozemac::{
            Curve25519PublicKey,
            olm::{Account, SessionConfig},
        };
        let otk = verified_claimed_curve_key(claim, recipient, device_id, device)?;
        let peer = device["keys"][format!("curve25519:{device_id}")].as_str()?;
        let signing = device["keys"][format!("ed25519:{device_id}")].as_str()?;
        let mut pickle = serde_json::to_value(Account::new().pickle()).ok()?;
        pickle["diffie_hellman_key"] = json!(self.identity.curve25519_seed);
        let account = Account::from_pickle(serde_json::from_value(pickle).ok()?);
        let mut session = account
            .create_outbound_session(
                SessionConfig::version_1(),
                Curve25519PublicKey::from_base64(peer).ok()?,
                Curve25519PublicKey::from_base64(otk).ok()?,
            )
            .ok()?;
        let envelope = json!({
            "sender":sender, "sender_device":self.device_id()?,
            "keys":{"ed25519":self.device_ed25519_key()},
            "recipient":recipient,"recipient_keys":{"ed25519":signing},
            "type":"m.room_key","content":content
        });
        let message = session.encrypt(envelope.to_string()).ok()?;
        let sessions = self
            .identity
            .olm_sessions
            .entry(peer.to_owned())
            .or_default();
        sessions.insert(0, serde_json::to_value(session.pickle()).ok()?);
        sessions.truncate(5);
        Some(json!({"algorithm":"m.olm.v1.curve25519-aes-sha2",
            "sender_key":account.curve25519_key().to_base64(),
            "ciphertext":{(peer):message}}))
    }

    pub fn save_delivery_sessions(&mut self) -> Result<(), String> {
        self.persist_identity()
    }

    fn receive_olm(&mut self, peer: &str, payload: &Value) -> Option<Value> {
        use vodozemac::{
            Curve25519PublicKey,
            olm::{Account, OlmMessage, Session, SessionConfig},
        };
        let key = Curve25519PublicKey::from_base64(peer).ok()?;
        let msg: OlmMessage = serde_json::from_value(payload.clone()).ok()?;
        let mut sessions = self
            .identity
            .olm_sessions
            .get(peer)
            .cloned()
            .unwrap_or_default();
        let existing = sessions.iter().enumerate().find_map(|(i, pickle)| {
            let mut session = Session::from_pickle(serde_json::from_value(pickle.clone()).ok()?);
            if let OlmMessage::PreKey(pre) = &msg
                && pre.session_keys() != session.session_keys()
            {
                return None;
            }
            let clear = session.decrypt(&msg).ok()?;
            Some((i, session, clear))
        });
        let (session, clear) = if let Some((i, session, clear)) = existing {
            sessions.remove(i);
            (session, clear)
        } else {
            let OlmMessage::PreKey(pre) = &msg else {
                return None;
            };
            let index = self.identity.one_time_keys.iter().position(|k| {
                x25519_public_key(&k.seed).ok().as_ref() == Some(pre.one_time_key().as_bytes())
            })?;
            let mut account = serde_json::to_value(Account::new().pickle()).ok()?;
            account["diffie_hellman_key"] = json!(self.identity.curve25519_seed);
            account["one_time_keys"]["private_keys"] =
                json!({"0": self.identity.one_time_keys[index].seed});
            let mut account = Account::from_pickle(serde_json::from_value(account).ok()?);
            let result = account
                .create_inbound_session(SessionConfig::version_1(), key, pre)
                .ok()?;
            self.identity.one_time_keys.remove(index);
            (result.session, result.plaintext)
        };
        sessions.insert(0, serde_json::to_value(session.pickle()).ok()?);
        sessions.truncate(5);
        self.identity.olm_sessions.insert(peer.to_owned(), sessions);
        self.persist_identity().ok()?;
        serde_json::from_slice(&clear).ok()
    }

    /// Return the affected room only after a validated direct key delivery.
    pub fn receive_matrix_room_key(&mut self, user: &str, event: &Value) -> Option<String> {
        let c = &event["content"];
        if event["type"] != "m.room.encrypted" || c["algorithm"] != "m.olm.v1.curve25519-aes-sha2" {
            return None;
        }
        let peer = c["sender_key"].as_str()?;
        let sender = event["sender"].as_str()?;
        let payload = c["ciphertext"].get(self.device_curve25519_key().ok()?)?;
        let envelope = self.receive_olm(peer, payload)?;
        let content = &envelope["content"];
        if envelope["sender"] != sender
            || envelope["recipient"] != user
            || envelope["recipient_keys"]["ed25519"] != self.device_ed25519_key()
            || content["algorithm"] != MEGOLM_ALGORITHM
        {
            return None;
        }
        let signing = envelope["keys"]["ed25519"].as_str()?;
        vodozemac::Ed25519PublicKey::from_base64(signing).ok()?;
        let room = content["room_id"].as_str()?;
        if !room.starts_with('!') {
            return None;
        }
        let key = content["session_key"].as_str()?;
        let mut inbound = match envelope["type"].as_str()? {
            "m.room_key" => {
                let signed = vodozemac::megolm::SessionKey::from_base64(key).ok()?;
                MegolmInboundSession::from_session_key(&signed.to_base64()).ok()?
            }
            "m.forwarded_room_key" => {
                let expected = self
                    .load_room(room)
                    .requested_sessions
                    .get(content["session_id"].as_str()?)?;
                if expected.0 != sender
                    || expected.1 != peer
                    || content["sender_key"] != peer
                    || content["sender_claimed_ed25519_key"] != signing
                    || !content["forwarding_curve25519_key_chain"]
                        .as_array()?
                        .is_empty()
                {
                    return None;
                }
                let exported = vodozemac::megolm::ExportedSessionKey::from_base64(key).ok()?;
                MegolmInboundSession::from_session_key(&exported.to_base64()).ok()?
            }
            _ => return None,
        };
        if content["session_id"] != inbound.session_id() {
            return None;
        }
        inbound.matrix_sender = Some(sender.to_owned());
        inbound.export_metadata = Some(RoomKeyExportMetadata {
            sender_key: peer.to_owned(),
            sender_claimed_keys: ClaimedKeys::Public(HashMap::from([(
                "ed25519".to_owned(),
                signing.to_owned(),
            )])),
            forwarding_curve25519_key_chain: Vec::new(),
        });
        self.store_inbound_session(room, inbound).ok()?;
        Some(room.to_owned())
    }

    /// Decrypts any Olm to-device message (trying one-time keys, then the
    /// identity fallback) and returns its JSON content without importing it.
    pub fn decrypt_to_device_content(
        &mut self,
        sender_key_b64: &str,
        ciphertext_b64: &str,
    ) -> Result<Value, String> {
        let mut candidates: Vec<Option<u64>> = self
            .identity
            .one_time_keys
            .iter()
            .map(|key| Some(key.id))
            .collect();
        candidates.push(None);
        for candidate in candidates {
            let otk_seed = match candidate {
                Some(id) => self
                    .identity
                    .one_time_keys
                    .iter()
                    .find(|key| key.id == id)
                    .map(|key| key.seed)
                    .unwrap_or(self.identity.curve25519_seed),
                None => self.identity.curve25519_seed,
            };
            if let Ok(decrypted) = olm_decrypt_message(&otk_seed, sender_key_b64, ciphertext_b64) {
                if let Some(id) = candidate {
                    self.identity.one_time_keys.retain(|key| key.id != id);
                    if self.identity.one_time_keys.len() < 10 {
                        self.identity.one_time_keys_uploaded = false;
                    }
                    self.persist_identity()?;
                }
                return serde_json::from_slice(&decrypted)
                    .map_err(|_| "Invalid to-device content".to_string());
            }
        }
        Err("No Olm one-time key matched the message".to_string())
    }

    /// Session ids among `session_ids` with no outstanding key request yet.
    pub fn pending_key_requests(&mut self, room_id: &str, session_ids: &[String]) -> Vec<String> {
        let requested = &self.load_room(room_id).requested_sessions;
        session_ids
            .iter()
            .filter(|id| !requested.contains_key(*id))
            .cloned()
            .collect()
    }

    /// A legacy request to a bridge contact cannot be answered by the
    /// device that owns the session. Allow one request to the actual bot.
    pub fn needs_bridge_key_request(&mut self, room_id: &str, session_id: &str, bot: &str) -> bool {
        let room = self.load_room(room_id);
        !room.inbound.contains_key(session_id)
            && room
                .requested_sessions
                .get(session_id)
                .is_none_or(|(requested, _)| requested != bot)
    }

    pub fn mark_key_requested(
        &mut self,
        room_id: &str,
        session_id: &str,
        sender: &str,
        peer: &str,
    ) -> Result<(), String> {
        self.load_room(room_id)
            .requested_sessions
            .insert(session_id.to_owned(), (sender.to_owned(), peer.to_owned()));
        self.persist_room(room_id)
    }

    fn sender_key_signatures(&self, sender_pub: &[u8; 32]) -> Value {
        let signature = SigningKey::from_bytes(&self.identity.ed25519_seed).sign(sender_pub);
        let device_id = self.storage.device_id().unwrap_or_default();
        json!({
            "ed25519": {
                format!("ed25519:{device_id}"): general_purpose::STANDARD_NO_PAD.encode(signature.to_bytes()),
            }
        })
    }

    /// The `m.room_key` content answering a key request for `session_id`:
    /// our outbound session when it matches, otherwise the known inbound
    /// session forwarded with its original sender key and chain extended by
    /// our Curve25519 key. `None` when the session is unknown here.
    pub fn room_key_response_content(
        &mut self,
        room_id: &str,
        session_id: &str,
    ) -> Result<Option<Value>, String> {
        let outbound_match = self
            .load_room(room_id)
            .outbound
            .as_ref()
            .is_some_and(|outbound| outbound.session_id() == session_id);
        if outbound_match {
            return self.room_key_to_device_content(room_id).map(Some);
        }
        let Some(inbound) = self.load_room(room_id).inbound.get(session_id).cloned() else {
            return Ok(None);
        };
        let session_key = inbound.export_session_key();
        let own_curve = self.device_curve25519_key()?;
        let (sender_key, claimed, mut chain) = match &inbound.export_metadata {
            Some(metadata) => (
                metadata.sender_key.clone(),
                metadata.sender_claimed_keys.clone(),
                metadata.forwarding_curve25519_key_chain.clone(),
            ),
            None => (own_curve.clone(), ClaimedKeys::default(), Vec::new()),
        };
        if !chain.iter().any(|key| key == &own_curve) {
            chain.push(own_curve);
        }
        let sender_pub = decode_matrix_base64_fixed::<32>(&sender_key)
            .ok_or_else(|| "Invalid session sender Curve25519 key".to_string())?;
        Ok(Some(json!({
            "room_id": room_id,
            "session_id": session_id,
            "session_key": session_key,
            "algorithm": MEGOLM_ALGORITHM,
            "sender_key": sender_key,
            "sender_claimed_keys": claimed,
            "sender_key_signatures": self.sender_key_signatures(&sender_pub),
            "forwarding_curve25519_key_chain": chain,
        })))
    }

    /// Olm-encrypts `plaintext_json` for a peer device key with our identity.
    pub fn encrypt_olm_for_device(
        &self,
        their_key_b64: &str,
        plaintext_json: &str,
    ) -> Result<String, String> {
        olm_encrypt_message(
            &self.identity.curve25519_seed,
            their_key_b64,
            plaintext_json.as_bytes(),
        )
    }

    pub fn encrypt_room_event(
        &mut self,
        room_id: &str,
        event_type: &str,
        content: &Value,
        device_id: &str,
    ) -> Result<Value, String> {
        let sender_key = self.device_curve25519_key()?;
        self.ensure_outbound_session(room_id)?;
        let encrypted = self
            .load_room(room_id)
            .outbound
            .as_mut()
            .expect("outbound session initialized")
            .encrypt_room_event(room_id, event_type, content, &sender_key, device_id)?;
        self.persist_room(room_id)?;
        Ok(encrypted)
    }

    /// Imports sessions decrypted from a Matrix key backup.
    pub fn import_restored_sessions(&mut self, exported: &str) -> Result<usize, String> {
        let sessions: Vec<Value> =
            serde_json::from_str(exported).map_err(|_| "Invalid exported room keys".to_string())?;
        self.import_sessions(&sessions, true)
    }

    fn import_sessions(
        &mut self,
        sessions: &[Value],
        restoring_backup: bool,
    ) -> Result<usize, String> {
        let mut validated = Vec::with_capacity(sessions.len());
        for session in sessions {
            let room = session
                .get("room_id")
                .and_then(Value::as_str)
                .ok_or_else(|| "Exported room key has no room id".to_string())?;
            let key = session
                .get("session_key")
                .or_else(|| session.get("sessionKey"))
                .and_then(Value::as_str)
                .ok_or_else(|| "Exported room key has no session key".to_string())?;
            let mut inbound = MegolmInboundSession::decode_session_key(key, restoring_backup)?;
            if session.get("sender_key").is_some() {
                inbound.export_metadata = Some(
                    RoomKeyExportMetadata::deserialize(session)
                        .map_err(|_| "Invalid exported room key metadata".to_string())?,
                );
            }
            validated.push((room, inbound));
        }
        let count = validated.len();
        for (room, inbound) in validated {
            self.store_inbound_session(room, inbound)?;
        }
        Ok(count)
    }

    /// Exports every persisted inbound session in the format the backup uses.
    pub fn export_room_keys_json(&mut self) -> Result<String, String> {
        let mut exported = Vec::new();
        for room in self.storage.indexed_room_ids() {
            for session in self.load_room(&room).inbound.values() {
                let mut key = json!({
                    "room_id": room,
                    "session_id": session.session_id(),
                    "session_key": session.export_session_key(),
                });
                if let Some(metadata) = &session.export_metadata {
                    key["algorithm"] = json!(MEGOLM_ALGORITHM);
                    key["sender_key"] = json!(metadata.sender_key);
                    key["sender_claimed_keys"] = json!(metadata.sender_claimed_keys);
                    key["forwarding_curve25519_key_chain"] =
                        json!(metadata.forwarding_curve25519_key_chain);
                }
                exported.push(key);
            }
        }
        serde_json::to_string(&exported).map_err(|_| "Failed to serialize room keys".to_string())
    }

    fn inbound_session(&self, room_id: &str, session_id: &str) -> Option<MegolmInboundSession> {
        if let Some(session) = self
            .rooms
            .get(room_id)
            .and_then(|room| room.inbound.get(session_id))
        {
            return Some(session.clone());
        }
        let room_file = self.storage.room_file(room_id);
        let loaded = read_json_file(&room_file)
            .and_then(|v| serde_json::from_value::<PersistedRoomCrypto>(v).ok())?;
        loaded.inbound.get(session_id).cloned()
    }
}

/// Native counterpart of the TypeScript `OlmMachine` history seam.
pub struct NativeHistoryMachines {
    store: std::sync::Arc<std::sync::Mutex<NativeMatrixCryptoStore>>,
}

impl NativeHistoryMachines {
    pub fn new(store: NativeMatrixCryptoStore) -> Self {
        Self {
            store: std::sync::Arc::new(std::sync::Mutex::new(store)),
        }
    }

    pub fn import_from_json(&self, exported: &str) -> Result<usize, String> {
        let mut guard = self.store.lock().unwrap_or_else(|error| error.into_inner());
        guard.import_restored_sessions(exported)
    }

    pub fn decrypt_event(&self, room_id: &str, event: &Value) -> Result<Value, String> {
        let encrypted = EncryptedRoomEvent::new(event.clone())?;
        let guard = self.store.lock().unwrap_or_else(|error| error.into_inner());
        CryptoBackend::decrypt_room_event(&*guard, &encrypted, room_id)
    }
}

impl HistoryMachines for NativeHistoryMachines {
    fn initialize<'a>(
        &'a self,
        _user_id: &'a str,
        _device_id: &'a str,
    ) -> MachineFuture<'a, Box<dyn HistoryMachine>> {
        Box::pin(async move {
            Ok(Box::new(NativeHistoryMachine {
                store: std::sync::Arc::clone(&self.store),
                closed: false,
            }) as Box<dyn HistoryMachine>)
        })
    }
}

struct NativeHistoryMachine {
    store: std::sync::Arc<std::sync::Mutex<NativeMatrixCryptoStore>>,
    closed: bool,
}

impl HistoryMachine for NativeHistoryMachine {
    fn import_room_keys<'a>(&'a mut self, exported: &'a str) -> MachineFuture<'a, ()> {
        Box::pin(async move {
            let mut guard = self.store.lock().unwrap_or_else(|error| error.into_inner());
            guard
                .import_restored_sessions(exported)
                .map_err(HistoryError::UnreadablePayload)?;
            Ok(())
        })
    }

    fn export_room_keys<'a>(&'a mut self) -> MachineFuture<'a, String> {
        Box::pin(async move {
            let mut guard = self.store.lock().unwrap_or_else(|error| error.into_inner());
            guard
                .export_room_keys_json()
                .map_err(HistoryError::UnreadablePayload)
        })
    }

    fn decrypt_room_event<'a>(&'a mut self, request: DecryptRequest) -> MachineFuture<'a, String> {
        Box::pin(async move {
            let event: Value = serde_json::from_str(&request.event)
                .map_err(|_| HistoryError::UnreadablePayload("invalid room event".into()))?;
            let encrypted =
                EncryptedRoomEvent::new(event).map_err(|_| HistoryError::DecryptFailed)?;
            if !encrypted.is_encrypted() {
                return Err(HistoryError::DecryptFailed);
            }
            let guard = self.store.lock().unwrap_or_else(|error| error.into_inner());
            let event = CryptoBackend::decrypt_room_event(&*guard, &encrypted, &request.room_id)
                .map_err(|_| HistoryError::DecryptFailed)?;
            serde_json::to_string(&event)
                .map_err(|_| HistoryError::UnreadablePayload("unreadable room event".into()))
        })
    }

    fn close(&mut self) -> Result<(), HistoryError> {
        if self.closed {
            return Err(HistoryError::Closed);
        }
        self.closed = true;
        Ok(())
    }
}

impl CryptoBackend for NativeMatrixCryptoStore {
    fn decrypt_room_event(
        &self,
        event: &EncryptedRoomEvent,
        room_id: &str,
    ) -> Result<Value, String> {
        self.decrypt_room_event_with_bridge(event, room_id, None)
    }
}

impl NativeMatrixCryptoStore {
    /// The caller resolves a bridge from joined room state for this sender.
    /// The authenticated session owner remains distinct from the timeline sender.
    pub fn decrypt_room_event_with_bridge(
        &self,
        event: &EncryptedRoomEvent,
        room_id: &str,
        bridge_bot: Option<&str>,
    ) -> Result<Value, String> {
        if event.algorithm() != Some(MEGOLM_ALGORITHM) {
            return Err("Unsupported Matrix encryption algorithm".to_string());
        }
        let content = event
            .event()
            .get("content")
            .ok_or_else(|| "Missing encrypted event content".to_string())?;
        let session_id = content
            .get("session_id")
            .and_then(Value::as_str)
            .ok_or_else(|| "Missing Megolm session_id".to_string())?;
        let ciphertext = content
            .get("ciphertext")
            .and_then(Value::as_str)
            .ok_or_else(|| "Missing Megolm ciphertext".to_string())?;
        let inbound = self
            .inbound_session(room_id, session_id)
            .ok_or_else(|| "Unknown Megolm session".to_string())?;
        if let Some(sender) = &inbound.matrix_sender
            && ((event.event()["sender"].as_str() != Some(sender.as_str())
                && bridge_bot != Some(sender.as_str()))
                || content.get("sender_key").is_some_and(|k| {
                    k.as_str()
                        != inbound
                            .export_metadata
                            .as_ref()
                            .map(|m| m.sender_key.as_str())
                }))
        {
            return Err("Matrix room key sender mismatch".to_owned());
        }
        let (_index, clear) = inbound.decrypt(room_id, ciphertext)?;
        let mut decrypted = event.event().clone();
        decrypted["type"] = json!(
            clear
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or("io.t2bot.unknown")
        );
        decrypted["content"] = clear
            .get("content")
            .filter(|v| v.is_object())
            .cloned()
            .unwrap_or_else(|| json!({}));
        Ok(decrypted)
    }
}

#[cfg(test)]
mod storage_tests {
    use super::*;

    #[test]
    fn reads_sdk_namespaced_sync_state_and_values() {
        let storage = SimpleFsStorageProvider {
            path: PathBuf::new(),
            storage: json!({
                "syncToken": "global-sync",
                "filter": {"filterId": "global-filter"},
                "kvStore": {
                    "@alice:example.test_int_syncToken": "alice-sync",
                    "@alice:example.test_int_filter": r#"{"filterId":"alice-filter"}"#,
                    "@alice:example.test_kv_label": "alice-label",
                    "@bob:example.test_int_syncToken": "bob-sync",
                    "@bob:example.test_int_filter": "null",
                    "@bob:example.test_kv_label": "bob-label",
                    "label": "global-label"
                }
            }),
            track_transactions_in_memory: true,
            completed_transactions: Vec::new(),
        };
        let alice = storage.storage_for_user("@alice:example.test");
        assert_eq!(alice.get_sync_token().as_deref(), Some("alice-sync"));
        assert_eq!(
            alice.get_filter(),
            Some(json!({"filterId": "alice-filter"}))
        );
        assert_eq!(alice.read_value("label"), Some(json!("alice-label")));
        assert_eq!(alice.read_value("_int_syncToken"), None);

        let bob = storage.storage_for_user("@bob:example.test");
        assert_eq!(bob.get_sync_token().as_deref(), Some("bob-sync"));
        assert_eq!(bob.get_filter(), None);
        assert_eq!(bob.read_value("label"), Some(json!("bob-label")));

        let new_user = storage.storage_for_user("@new:example.test");
        assert_eq!(new_user.get_sync_token(), None);
        assert_eq!(new_user.get_filter(), None);
        assert_eq!(new_user.read_value("label"), None);
    }
}

#[cfg(test)]
mod e2ee_tests {
    use super::*;

    #[test]
    fn matrix_delivery_unlocks_first_message_after_legacy_share() {
        use vodozemac::megolm::{InboundGroupSession, MegolmMessage, SessionConfig, SessionKey};
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let mut alice = NativeMatrixCryptoStore::open(dir.join("a"), Some("A")).unwrap();
        let mut bob = NativeMatrixCryptoStore::open(dir.join("b"), Some("B")).unwrap();
        let room = "!room:local";
        let upload = bob.device_keys_upload_body("@bob:local").unwrap();
        let device = &upload["device_keys"];
        let (id, key) = upload["one_time_keys"]
            .as_object()
            .unwrap()
            .iter()
            .next()
            .unwrap();
        let claim = json!({"one_time_keys":{"@bob:local":{"B":{(id):key}}}});
        let content = alice.room_key_to_device_content(room).unwrap();
        let legacy: PersistedRoomCrypto = serde_json::from_value(
            json!({"shared_session_id":content["session_id"],"requested_sessions":["old"]}),
        )
        .unwrap();
        assert!(legacy.shared_session_id.is_none() && legacy.requested_sessions.is_empty());
        let delivery = alice
            .matrix_key_delivery("@alice:local", "@bob:local", "B", device, &claim, &content)
            .unwrap();
        alice.save_delivery_sessions().unwrap();
        let event = json!({"sender":"@alice:local","type":"m.room.encrypted","content":delivery});
        assert_eq!(
            bob.receive_matrix_room_key("@bob:local", &event).as_deref(),
            Some(room)
        );
        let key = SessionKey::from_base64(content["session_key"].as_str().unwrap()).unwrap();
        let mut receiver = InboundGroupSession::new(&key, SessionConfig::version_1());
        for body in ["first", "second"] {
            let sent = alice
                .encrypt_room_event(room, "m.room.message", &json!({"body":body}), "A")
                .unwrap();
            let msg = MegolmMessage::from_base64(sent["ciphertext"].as_str().unwrap()).unwrap();
            let clear: Value =
                serde_json::from_slice(&receiver.decrypt(&msg).unwrap().plaintext).unwrap();
            assert_eq!(clear["content"]["body"], body);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn standard_matrix_keys_survive_reopen_and_validate_recipients() {
        use vodozemac::{
            Curve25519PublicKey,
            megolm::GroupSession,
            olm::{Account, SessionConfig},
        };
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let mut store = NativeMatrixCryptoStore::open(&dir, Some("TEST")).unwrap();
        let body = store.device_keys_upload_body("@me:local").unwrap();
        store.mark_one_time_keys_uploaded().unwrap();
        let curve = store.device_curve25519_key().unwrap();
        let ed = store.device_ed25519_key();
        let otk = body["one_time_keys"]
            .as_object()
            .unwrap()
            .values()
            .next()
            .unwrap()["key"]
            .as_str()
            .unwrap();
        let bob = Account::new();
        let mut olm = bob
            .create_outbound_session(
                SessionConfig::version_1(),
                Curve25519PublicKey::from_base64(&curve).unwrap(),
                Curve25519PublicKey::from_base64(otk).unwrap(),
            )
            .unwrap();
        let mut group = GroupSession::new(vodozemac::megolm::SessionConfig::version_1());
        let key = group.session_key().to_base64();
        let room = "!test:local";
        let peer = bob.curve25519_key().to_base64();
        let mut delivery = |recipient: &str| {
            let envelope = json!({"sender":"@bob:local","recipient":recipient,"recipient_keys":{"ed25519":ed},
                "keys":{"ed25519":bob.ed25519_key().to_base64()},"type":"m.room_key",
                "content":{"room_id":room,"session_id":group.session_id(),"algorithm":MEGOLM_ALGORITHM,"session_key":key}});
            json!({"sender":"@bob:local","type":"m.room.encrypted","content":{"algorithm":"m.olm.v1.curve25519-aes-sha2",
                "sender_key":peer,"ciphertext":{curve.clone():olm.encrypt(envelope.to_string()).unwrap()}}})
        };
        assert!(
            store
                .receive_matrix_room_key("@me:local", &delivery("@other:local"))
                .is_none()
        );
        assert_eq!(store.identity.one_time_keys.len(), 49);
        assert!(store.inbound_session(room, &group.session_id()).is_none());
        drop(store);
        let mut store = NativeMatrixCryptoStore::open(&dir, Some("TEST")).unwrap();
        let event = delivery("@me:local");
        assert_eq!(
            store
                .receive_matrix_room_key("@me:local", &event)
                .as_deref(),
            Some(room)
        );
        assert!(store.receive_matrix_room_key("@me:local", &event).is_none());
        let clear = json!({"room_id":room,"type":"m.room.message","content":{"body":"hello"}});
        let mut raw = json!({"sender":"@bob:local","type":"m.room.encrypted","content":{"sender_key":peer,
            "algorithm":MEGOLM_ALGORITHM,"session_id":group.session_id(),"ciphertext":group.encrypt(clear.to_string()).to_base64()}});
        let machines =
            NativeHistoryMachines::new(NativeMatrixCryptoStore::open(&dir, None).unwrap());
        assert_eq!(
            machines.decrypt_event(room, &raw).unwrap()["content"]["body"],
            "hello"
        );
        let original = MegolmInboundSession::from_session_key(&key).unwrap();
        let mut forwarded = || {
            let envelope = json!({"sender":"@bob:local","recipient":"@me:local","recipient_keys":{"ed25519":ed},
                "keys":{"ed25519":bob.ed25519_key().to_base64()},"type":"m.forwarded_room_key",
                "content":{"room_id":room,"session_id":group.session_id(),"algorithm":MEGOLM_ALGORITHM,
                "sender_key":peer,"sender_claimed_ed25519_key":bob.ed25519_key().to_base64(),
                "forwarding_curve25519_key_chain":[],"session_key":original.export_session_key()}});
            json!({"sender":"@bob:local","type":"m.room.encrypted","content":{"algorithm":"m.olm.v1.curve25519-aes-sha2",
                "sender_key":peer,"ciphertext":{curve.clone():olm.encrypt(envelope.to_string()).unwrap()}}})
        };
        assert!(
            store
                .receive_matrix_room_key("@me:local", &forwarded())
                .is_none()
        );
        store
            .mark_key_requested(room, &group.session_id(), "@bob:local", "wrong")
            .unwrap();
        assert!(
            store
                .receive_matrix_room_key("@me:local", &forwarded())
                .is_none()
        );
        store
            .mark_key_requested(room, &group.session_id(), "@bob:local", &peer)
            .unwrap();
        assert_eq!(
            store
                .receive_matrix_room_key("@me:local", &forwarded())
                .as_deref(),
            Some(room)
        );
        raw["sender"] = json!("@other:local");
        assert!(machines.decrypt_event(room, &raw).is_err());

        // The same key can be used on behalf of a contact only when the
        // room identifies the authenticated key owner as its bridge.
        let contact = EncryptedRoomEvent::new(raw.clone()).unwrap();
        assert!(
            store
                .decrypt_room_event_with_bridge(&contact, room, Some("@unrelated:local"))
                .is_err()
        );
        let bridged = store
            .decrypt_room_event_with_bridge(&contact, room, Some("@bob:local"))
            .expect("the declared bridge owns this signed session");
        assert_eq!(bridged["content"]["body"], "hello");
        assert_eq!(bridged["sender"], "@other:local");
        raw["content"]["sender_key"] = json!("wrong");
        let wrong_device = EncryptedRoomEvent::new(raw).unwrap();
        assert!(
            store
                .decrypt_room_event_with_bridge(&wrong_device, room, Some("@bob:local"))
                .is_err()
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn encrypted_media_round_trips_and_rejects_tampering() {
        let plaintext = b"Confidential Matrix attachment payload \x00\xff\x10";
        let encrypted = encrypt_media(plaintext).expect("encrypt media");
        assert_ne!(encrypted.ciphertext, plaintext);
        assert_eq!(encrypted.file["v"], "v2");
        assert_eq!(encrypted.file["key"]["kty"], "oct");
        assert_eq!(encrypted.file["key"]["alg"], "A256CTR");
        assert_eq!(encrypted.file["key"]["ext"], true);
        let iv = decode_matrix_base64_fixed::<16>(encrypted.file["iv"].as_str().unwrap()).unwrap();
        assert_eq!(&iv[8..], &[0u8; 8]);

        let mut decrypted = encrypted.ciphertext.clone();
        decrypt_media(&mut decrypted, &encrypted.file).expect("decrypt media");
        assert_eq!(decrypted, plaintext);

        let mut tampered = encrypted.ciphertext.clone();
        tampered[0] ^= 0xff;
        assert!(decrypt_media(&mut tampered, &encrypted.file).is_err());
    }

    #[test]
    fn first_room_event_needs_the_pre_send_session_and_keeps_sender_metadata() {
        let dir = std::env::temp_dir().join(format!("jait-mx-share-{}", uuid::Uuid::new_v4()));
        let mut sender = NativeMatrixCryptoStore::open(dir.join("from"), Some("FROM")).unwrap();
        let mut receiver = NativeMatrixCryptoStore::open(dir.join("to"), Some("TO")).unwrap();
        let room = "!share:localhost";
        let share = sender.room_key_to_device_content(room).unwrap();
        let claimed = json!({"ed25519": sender.device_ed25519_key()});
        assert_eq!(share["sender_claimed_keys"], claimed);
        assert!(share["sender_key_signatures"]["ed25519"]["ed25519:FROM"].is_string());
        let event = sender
            .encrypt_room_event(room, "m.room.message", &json!({"body":"hello"}), "FROM")
            .unwrap();
        let ciphertext = event["ciphertext"].as_str().unwrap();
        let late =
            MegolmInboundSession::from_session_key(&sender.outbound_session_key(room).unwrap())
                .unwrap();
        assert!(late.decrypt(room, ciphertext).is_err());
        let envelope = sender
            .encrypt_olm_for_device(
                &receiver.device_curve25519_key().unwrap(),
                &share.to_string(),
            )
            .unwrap();
        receiver
            .decrypt_room_key_to_device(&sender.device_curve25519_key().unwrap(), &envelope)
            .unwrap();
        let id = share["session_id"].as_str().unwrap();
        let session = receiver.inbound_session(room, id).unwrap();
        assert_eq!(
            session.decrypt(room, ciphertext).unwrap().1["content"]["body"],
            "hello"
        );
        let forwarded = receiver
            .room_key_response_content(room, id)
            .unwrap()
            .unwrap();
        assert_eq!(forwarded["sender_claimed_keys"], claimed);
        assert_eq!(forwarded["sender_key"], share["sender_key"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn backup_exports_and_signed_shares_use_distinct_matrix_formats() {
        let outbound = MegolmOutboundSession::new().unwrap();
        let exported = outbound.export_session_key();
        let mut legacy = decode_matrix_base64_vec(&exported).unwrap();
        assert_eq!((legacy[0], legacy.len()), (1, 165));
        legacy[0] = 2;
        let old_backup = general_purpose::STANDARD_NO_PAD.encode(&legacy);
        let restored = MegolmInboundSession::decode_session_key(&old_backup, true).unwrap();
        assert_eq!(restored.export_session_key(), exported);
        assert!(MegolmInboundSession::from_session_key(&old_backup).is_err());

        let mut signed = decode_matrix_base64_vec(&outbound.session_key_v1()).unwrap();
        assert_eq!((signed[0], signed.len()), (2, 229));
        let truncated = general_purpose::STANDARD_NO_PAD.encode(&signed[..165]);
        assert!(MegolmInboundSession::from_session_key(&truncated).is_err());
        signed[228] ^= 1;
        let invalid = general_purpose::STANDARD_NO_PAD.encode(&signed);
        assert!(MegolmInboundSession::from_session_key(&invalid).is_err());
        assert!(MegolmInboundSession::decode_session_key(&invalid, true).is_err());
    }

    #[test]
    fn megolm_encrypt_decrypt_handles_ratchet_boundaries_and_reactions() {
        let mut outbound = MegolmOutboundSession::new().unwrap();
        let export_key = outbound.export_session_key();
        let sharing_key = outbound.session_key_v1();
        let exported = MegolmInboundSession::from_session_key(&export_key).unwrap();
        let shared = MegolmInboundSession::from_session_key(&sharing_key).unwrap();
        let decode = |key: &str| decode_matrix_base64_vec(key).unwrap();
        let mut export = decode(&export_key);
        let mut signed = decode(&sharing_key);
        assert_eq!((export[0], export.len()), (1, 165));
        assert_eq!((signed[0], signed.len()), (2, 229));
        let truncated = general_purpose::STANDARD_NO_PAD.encode(&signed[..165]);
        assert!(MegolmInboundSession::from_session_key(&truncated).is_err());
        signed[228] ^= 1;
        assert!(
            MegolmInboundSession::from_session_key(
                &general_purpose::STANDARD_NO_PAD.encode(signed)
            )
            .is_err()
        );
        export[0] = 2;
        let old_backup = general_purpose::STANDARD_NO_PAD.encode(export);
        let restored = MegolmInboundSession::decode_session_key(&old_backup, true).unwrap();
        assert_eq!(restored.export_session_key(), export_key);
        assert_eq!(outbound.session_id(), exported.session_id());
        assert_eq!(outbound.session_id(), shared.session_id());

        // Cross the 256-message ratchet boundary so R[2] and R[3] both advance.
        for expected_idx in 0..=260u32 {
            let content = json!({"msgtype": "m.text", "body": format!("msg-{expected_idx}")});
            let ct = outbound
                .encrypt("!enc:local", "m.room.message", &content)
                .unwrap();
            if expected_idx == 0 || expected_idx == 1 || expected_idx >= 254 {
                let (idx, clear) = exported.decrypt("!enc:local", &ct).unwrap();
                assert_eq!(idx, expected_idx);
                assert_eq!(clear["content"]["body"], format!("msg-{expected_idx}"));
                let (shared_index, _) = shared.decrypt("!enc:local", &ct).unwrap();
                assert_eq!(shared_index, expected_idx);
            }
        }

        // Verify m.reaction lifts m.relates_to into the outer encrypted content.
        let reaction_content = json!({
            "m.relates_to": {
                "rel_type": "m.annotation",
                "event_id": "$msg1",
                "key": "👍"
            }
        });
        let encrypted_reaction = outbound
            .encrypt_room_event(
                "!enc:local",
                "m.reaction",
                &reaction_content,
                "senderCurveKey",
                "DEV1",
            )
            .unwrap();
        assert_eq!(encrypted_reaction["algorithm"], MEGOLM_ALGORITHM);
        assert_eq!(
            encrypted_reaction["m.relates_to"],
            reaction_content["m.relates_to"]
        );

        let (_idx, clear) = exported
            .decrypt(
                "!enc:local",
                encrypted_reaction["ciphertext"].as_str().unwrap(),
            )
            .unwrap();
        assert_eq!(clear["type"], "m.reaction");
        assert_eq!(clear["content"], reaction_content);

        // Wrong room_id must fail decryption.
        assert!(
            exported
                .decrypt(
                    "!other:local",
                    encrypted_reaction["ciphertext"].as_str().unwrap()
                )
                .is_err()
        );
    }

    #[test]
    fn key_requests_are_tracked_once_per_session() {
        let dir = std::env::temp_dir().join(format!("jait-mx-req-{}", uuid::Uuid::new_v4()));
        let mut store = NativeMatrixCryptoStore::open(&dir, Some("TESTDEV")).unwrap();
        assert_eq!(
            store.pending_key_requests("!room:local", &["s1".into(), "s2".into()]),
            vec!["s1".to_string(), "s2".to_string()]
        );
        store
            .mark_key_requested("!room:local", "s1", "@bob:local", "peer")
            .unwrap();
        assert_eq!(
            store.pending_key_requests("!room:local", &["s1".into(), "s2".into()]),
            vec!["s2".to_string()]
        );
        drop(store);
        let mut reopened = NativeMatrixCryptoStore::open(&dir, Some("TESTDEV")).unwrap();
        assert_eq!(
            reopened.pending_key_requests("!room:local", &["s1".into(), "s2".into()]),
            vec!["s2".to_string()]
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn one_time_keys_upload_body_signatures_and_generation() {
        let dir = std::env::temp_dir().join(format!("jait-mx-otk-{}", uuid::Uuid::new_v4()));
        let mut store = NativeMatrixCryptoStore::open(&dir, Some("TESTDEV")).unwrap();
        let body = store.device_keys_upload_body("@me:example.org").unwrap();
        let ed_pub_b64 = store.device_ed25519_key();
        let ed_pub = decode_matrix_base64_fixed::<32>(&ed_pub_b64).unwrap();
        let verifying = VerifyingKey::from_bytes(&ed_pub).unwrap();
        let verify = |value: &Value, signature_b64: &str| {
            let raw = decode_matrix_base64_vec(signature_b64).unwrap();
            let mut sig_bytes = [0u8; 64];
            sig_bytes.copy_from_slice(&raw);
            let signature = Signature::from_bytes(&sig_bytes);
            verifying
                .verify(canonical_json(value).as_bytes(), &signature)
                .is_ok()
        };
        let device_keys = body["device_keys"].clone();
        let mut unsigned_device = device_keys.clone();
        unsigned_device
            .as_object_mut()
            .unwrap()
            .remove("signatures");
        assert!(verify(
            &unsigned_device,
            device_keys["signatures"]["@me:example.org"]["ed25519:TESTDEV"]
                .as_str()
                .unwrap(),
        ));
        let one_time_keys = body["one_time_keys"].as_object().unwrap();
        assert_eq!(one_time_keys.len(), 50);
        assert!(one_time_keys.contains_key("signed_curve25519:0"));
        assert!(one_time_keys.contains_key("signed_curve25519:49"));
        let first = &one_time_keys["signed_curve25519:0"];
        assert!(verify(
            &json!({"key": first["key"].clone()}),
            first["signatures"]["@me:example.org"]["ed25519:TESTDEV"]
                .as_str()
                .unwrap(),
        ));
        assert!(store.one_time_keys_need_upload());
        store.mark_one_time_keys_uploaded().unwrap();
        assert!(!store.one_time_keys_need_upload());

        // A peer encrypting to a claimed one-time key decrypts exactly once:
        // the seed is consumed by the successful import.
        let sender_dir =
            std::env::temp_dir().join(format!("jait-mx-otk-s-{}", uuid::Uuid::new_v4()));
        let mut sender = NativeMatrixCryptoStore::open(&sender_dir, Some("SENDERDEV")).unwrap();
        let encrypted = sender
            .encrypt_room_event(
                "!room:local",
                "m.room.message",
                &json!({"msgtype": "m.text", "body": "hi"}),
                "SENDERDEV",
            )
            .unwrap();
        let room_key_content = json!({
            "room_id": "!room:local",
            "session_id": encrypted["session_id"].clone(),
            "session_key": sender.outbound_session_key("!room:local").unwrap(),
            "algorithm": MEGOLM_ALGORITHM,
            "sender_key": sender.device_curve25519_key().unwrap(),
            "sender_claimed_keys": {},
            "forwarding_curve25519_key_chain": [],
        });
        let sender_pub = sender.device_curve25519_key().unwrap();
        let ciphertext = sender
            .encrypt_olm_for_device(
                first["key"].as_str().unwrap(),
                &room_key_content.to_string(),
            )
            .unwrap();
        store
            .decrypt_room_key_to_device(&sender_pub, &ciphertext)
            .unwrap();
        assert_eq!(store.identity.one_time_keys.len(), 49);
        assert!(
            store
                .decrypt_room_key_to_device(&sender_pub, &ciphertext)
                .is_err()
        );
        std::fs::remove_dir_all(&dir).unwrap();
        std::fs::remove_dir_all(sender_dir).unwrap();
    }

    #[test]
    fn room_key_content_sender_must_match_the_olm_sender() {
        let dir = std::env::temp_dir().join(format!("jait-mx-claim-{}", uuid::Uuid::new_v4()));
        let mut store = NativeMatrixCryptoStore::open(&dir, Some("TESTDEV")).unwrap();
        let recipient_pub = store.device_curve25519_key().unwrap();
        let sender_dir =
            std::env::temp_dir().join(format!("jait-mx-claim-s-{}", uuid::Uuid::new_v4()));
        let mut sender = NativeMatrixCryptoStore::open(&sender_dir, Some("SENDERDEV")).unwrap();
        let encrypted = sender
            .encrypt_room_event(
                "!room:local",
                "m.room.message",
                &json!({"msgtype": "m.text", "body": "hi"}),
                "SENDERDEV",
            )
            .unwrap();
        let sender_pub = sender.device_curve25519_key().unwrap();
        // The Olm message authenticates as the sender device, but the
        // decrypted content claims a different sender key: the SDK crypto
        // machine rejects it, so nothing may be imported.
        let forged_content = json!({
            "room_id": "!room:local",
            "session_id": encrypted["session_id"].clone(),
            "session_key": sender.outbound_session_key("!room:local").unwrap(),
            "algorithm": MEGOLM_ALGORITHM,
            "sender_key": recipient_pub,
            "sender_claimed_keys": {},
            "forwarding_curve25519_key_chain": [],
        });
        let ciphertext = sender
            .encrypt_olm_for_device(&recipient_pub, &forged_content.to_string())
            .unwrap();
        assert!(
            store
                .decrypt_room_key_to_device(&sender_pub, &ciphertext)
                .is_err()
        );
        assert_eq!(store.export_room_keys_json().unwrap(), "[]");

        // A claimed Curve25519 key that disagrees with the authenticated
        // Olm sender is rejected the same way.
        let mut claimed_content = forged_content.clone();
        claimed_content["sender_key"] = json!(sender_pub);
        claimed_content["sender_claimed_keys"] = json!({"curve25519": recipient_pub});
        let claimed_ciphertext = sender
            .encrypt_olm_for_device(&recipient_pub, &claimed_content.to_string())
            .unwrap();
        assert!(
            store
                .decrypt_room_key_to_device(&sender_pub, &claimed_ciphertext)
                .is_err()
        );
        assert_eq!(store.export_room_keys_json().unwrap(), "[]");

        // The honest content still imports.
        let honest_content = json!({
            "room_id": "!room:local",
            "session_id": encrypted["session_id"].clone(),
            "session_key": sender.outbound_session_key("!room:local").unwrap(),
            "algorithm": MEGOLM_ALGORITHM,
            "sender_key": sender_pub,
            "sender_claimed_keys": {},
            "forwarding_curve25519_key_chain": [],
        });
        let honest_ciphertext = sender
            .encrypt_olm_for_device(&recipient_pub, &honest_content.to_string())
            .unwrap();
        store
            .decrypt_room_key_to_device(&sender_pub, &honest_ciphertext)
            .unwrap();
        assert_ne!(store.export_room_keys_json().unwrap(), "[]");

        // Use the real native sender's signed payload, including its device metadata.
        let share = sender.room_key_to_device_content("!shared:local").unwrap();
        let message = sender
            .encrypt_olm_for_device(&recipient_pub, &share.to_string())
            .unwrap();
        store
            .decrypt_room_key_to_device(&sender_pub, &message)
            .unwrap();
        let sessions: Value =
            serde_json::from_str(&store.export_room_keys_json().unwrap()).unwrap();
        assert!(
            sessions
                .as_array()
                .unwrap()
                .iter()
                .any(|session| session["room_id"] == "!shared:local"
                    && session["session_id"] == share["session_id"]
                    && session["sender_claimed_keys"] == share["sender_claimed_keys"])
        );
        std::fs::remove_dir_all(&dir).unwrap();
        std::fs::remove_dir_all(sender_dir).unwrap();
    }

    #[test]
    fn olm_message_round_trips_between_identities() {
        use base64::Engine as _;
        let sender_seed = [3u8; 32];
        let recipient_identity_seed = [5u8; 32];
        let recipient_otk_seed = [7u8; 32];
        let recipient_otk_pub = x25519_public_key(&recipient_otk_seed).unwrap();
        let recipient_otk_b64 = general_purpose::STANDARD_NO_PAD.encode(recipient_otk_pub);
        let ciphertext =
            olm_encrypt_message(&sender_seed, &recipient_otk_b64, br#"{"hello":"olm"}"#).unwrap();
        let sender_pub = x25519_public_key(&sender_seed).unwrap();
        let sender_b64 = general_purpose::STANDARD_NO_PAD.encode(sender_pub);
        let plain = olm_decrypt_message(&recipient_otk_seed, &sender_b64, &ciphertext).unwrap();
        assert_eq!(plain, br#"{"hello":"olm"}"#);
        assert!(olm_decrypt_message(&recipient_identity_seed, &sender_b64, &ciphertext).is_err());
        assert!(olm_decrypt_message(&recipient_otk_seed, &recipient_otk_b64, &ciphertext).is_err());
        // A tampered ciphertext must fail MAC verification, not decrypt.
        let mut raw = general_purpose::STANDARD_NO_PAD
            .decode(&ciphertext)
            .unwrap();
        let last = raw.len() - 1;
        raw[last] ^= 0x01;
        let tampered = general_purpose::STANDARD_NO_PAD.encode(&raw);
        assert!(olm_decrypt_message(&recipient_otk_seed, &sender_b64, &tampered).is_err());
    }

    #[test]
    fn decrypts_reaction_exported_by_the_typescript_gateway_crypto_dependency() {
        // Generated offline with matrix-sdk-crypto-nodejs using an in-memory
        // OlmMachine. The only participant was the fixture device.
        let room_id = "!fixture:localhost";
        let session_key = concat!(
            "AQAAAABdszOgwnK94MPfPnNH6bqPaQ6LmNHgQj94VzGgXEHsiIzJx5o873kOxvS+Bkc2onL1j",
            "//6v/PNlY0mrTtBd7nn2wcP8swuVpmzTU2R/qWAwQqd4P06Y2+92ltR+iX8IAxHuPtPB+Rgae",
            "W9blCgz/BWQoq8PKqchHZq9kMy6dqEcG6Fk0RtreG2ctT6DauzhZoJoKGdGKj3dcS2BhcvTNhX",
        );
        let ciphertext = concat!(
            "AwgAEqABXa5fZHJdG1ftbkwz4UN501oCDuSmHv8DNrGmIYuZApLA3GiJgz/PpOUwm4HZGbXa",
            "zMnZUAGzJKeq0DTwJy9bJJbz7dMznxSZ9318Dw1PimR7OqNxPbQeI8PKT179GWyBgKhnCX1b",
            "SRpQ8Zs5Hl0Da4ls+jPQm2rJTW8BTt2zEO7XvHM8SMY2cHWYhrmcP+R6BdPq90rzs7AG5gJp",
            "1Do1pEIFN4JaBfCYtg53yEFSliASmEC25SfEJJvAyWgZwH7FRdmeRpGzcovgOWz4qfFbSes+w",
            "2wIvgTnQrU1IFUk4ZuqnEk/1W79AQ",
        );
        let relation = json!({
            "event_id": "$fixture-message",
            "key": "👍",
            "rel_type": "m.annotation",
        });
        let exported_id = "boWTRG2t4bZy1PoNq7OFmgmgoZ0YqPd1xLYGFy9M2Fc";
        let dir = std::env::temp_dir().join(format!("jait-mx-crypto-{}", uuid::Uuid::new_v4()));
        let mut store = NativeMatrixCryptoStore::open(&dir, Some("READER")).unwrap();
        let exported_key = json!({
            "algorithm": MEGOLM_ALGORITHM,
            "room_id": room_id,
            "session_id": exported_id,
            "session_key": session_key,
            "sender_key": "92Ku+Nq5OgfeWhXCpd4z4PNqWQp7jEww/TGQkP3klFs",
            "sender_claimed_keys": {},
            "forwarding_curve25519_key_chain": [],
        });
        let mut malformed_key = exported_key.clone();
        malformed_key["sender_key"] = json!(42);
        let malformed_batch = json!([exported_key.clone(), malformed_key]);
        assert!(
            store
                .import_restored_sessions(&malformed_batch.to_string())
                .is_err()
        );
        drop(store);
        let mut store = NativeMatrixCryptoStore::open(&dir, Some("READER")).unwrap();
        assert_eq!(store.export_room_keys_json().unwrap(), "[]");

        let session_id = store.import_inbound_session(room_id, session_key).unwrap();
        let exported_keys = json!([exported_key]);
        store
            .import_restored_sessions(&exported_keys.to_string())
            .unwrap();
        let mut store = NativeMatrixCryptoStore::open(&dir, Some("READER")).unwrap();
        let restored: Value =
            serde_json::from_str(&store.export_room_keys_json().unwrap()).unwrap();
        assert_eq!(restored, exported_keys);
        let event = json!({
            "type": "m.room.encrypted",
            "event_id": "$fixture-reaction",
            "sender": "@fixture:localhost",
            "origin_server_ts": 123,
            "content": {
                "algorithm": MEGOLM_ALGORITHM,
                "ciphertext": ciphertext,
                "device_id": "FIXTURE",
                "session_id": exported_id,
                "sender_key": "92Ku+Nq5OgfeWhXCpd4z4PNqWQp7jEww/TGQkP3klFs",
                "m.relates_to": relation,
            },
        });
        let clear = decrypt_messenger_event(Some(&store), None, room_id, event);
        fs::remove_dir_all(&dir).unwrap();

        assert_eq!(session_id, exported_id);
        assert_eq!(clear["type"], "m.reaction");
        assert_eq!(clear["content"], json!({ "m.relates_to": relation }));
        assert_eq!(clear["event_id"], "$fixture-reaction");
        assert_eq!(clear["sender"], "@fixture:localhost");
        assert_eq!(clear["unsigned"]["jaitEncrypted"], true);
    }

    #[test]
    fn native_crypto_store_persists_sessions_and_decrypts_after_reopen() {
        let dir = std::env::temp_dir().join(format!("jait-mx-crypto-{}", uuid::Uuid::new_v4()));
        let encrypted_event = {
            let mut store = NativeMatrixCryptoStore::open(&dir, Some("DEV1")).unwrap();
            let content = store
                .encrypt_room_event(
                    "!secret:local",
                    "m.room.message",
                    &json!({"msgtype": "m.text", "body": "hello encrypted"}),
                    "DEV1",
                )
                .unwrap();
            json!({
                "type": "m.room.encrypted",
                "event_id": "$e1",
                "sender": "@me:local",
                "origin_server_ts": 1000,
                "content": content,
            })
        };

        // Reopen from disk and decrypt via decrypt_messenger_event.
        let reopened = NativeMatrixCryptoStore::open(&dir, Some("DEV1")).unwrap();
        let clear =
            decrypt_messenger_event(Some(&reopened), None, "!secret:local", encrypted_event);
        assert_eq!(clear["type"], "m.room.message");
        assert_eq!(clear["content"]["body"], "hello encrypted");
        assert_eq!(clear["unsigned"]["jaitEncrypted"], true);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn history_machines_decrypt_event_reports_unknown_sessions() {
        let dir = std::env::temp_dir().join(format!("jait-mx-history-{}", uuid::Uuid::new_v4()));
        let mut store = NativeMatrixCryptoStore::open(&dir, Some("DEV1")).unwrap();
        let content = store
            .encrypt_room_event(
                "!secret:local",
                "m.room.message",
                &json!({"msgtype": "m.text", "body": "history hello"}),
                "DEV1",
            )
            .unwrap();
        let event = json!({
            "type": "m.room.encrypted",
            "event_id": "$history",
            "sender": "@me:local",
            "origin_server_ts": 7,
            "content": content,
        });
        let machines = NativeHistoryMachines::new(store);
        let clear = machines.decrypt_event("!secret:local", &event).unwrap();
        assert_eq!(clear["type"], "m.room.message");
        assert_eq!(clear["content"]["body"], "history hello");
        let unknown = json!({
            "type": "m.room.encrypted",
            "event_id": "$unknown",
            "sender": "@me:local",
            "origin_server_ts": 8,
            "content": {
                "algorithm": MEGOLM_ALGORITHM,
                "ciphertext": "ciphertext",
                "device_id": "DEV1",
                "session_id": "missing-session",
                "sender_key": "sender-key",
            },
        });
        assert!(machines.decrypt_event("!secret:local", &unknown).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn native_backup_crypto_decrypts_curve25519_backup_session() {
        // Construct a valid 35-byte base58check Matrix recovery key (0x8b, 0x01, 32 key bytes, XOR).
        let mut raw = [0u8; 35];
        raw[0] = 0x8b;
        raw[1] = 0x01;
        for (idx, slot) in raw[2..34].iter_mut().enumerate() {
            *slot = (idx as u8).wrapping_mul(7).wrapping_add(3);
        }
        raw[34] = raw[..34].iter().fold(0u8, |acc, b| acc ^ b);
        const ALPHABET: &[u8] = b"123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";
        let mut digits = vec![0u8];
        for &byte in &raw {
            let mut carry = u32::from(byte);
            for d in &mut digits {
                carry += u32::from(*d) << 8;
                *d = (carry % 58) as u8;
                carry /= 58;
            }
            while carry > 0 {
                digits.push((carry % 58) as u8);
                carry /= 58;
            }
        }
        let encoded: String = digits
            .into_iter()
            .rev()
            .map(|d| ALPHABET[d as usize] as char)
            .collect();
        let key = RecoveryKey::decode(&encoded).unwrap();
        let crypto = NativeBackupCrypto;
        let pub_key = crypto.public_key(&key).unwrap();
        let payload = r#"{"algorithm":"m.megolm.v1.aes-sha2","session_key":"abc"}"#;
        let encrypted =
            NativeBackupCrypto::encrypt_session_for_public_key(&pub_key, payload).unwrap();
        let decrypted = crypto.decrypt_session_sync(&key, &encrypted).unwrap();
        assert_eq!(decrypted, payload);
    }
}
