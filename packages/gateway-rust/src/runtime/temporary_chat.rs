//! Live state for temporary conversations. No durable session or turn owns these handles.
use super::{
    chat_attachments::Uploads,
    chat_sessions::{SessionTurnStore, TurnStoreKey},
    chat_turn::{TurnEvent, TurnHistory, TurnPersistence},
};
use crate::{
    routes::auth::AuthState,
    services::{projects::ProjectService, sessions::SessionRecord, users::UserService},
};
use futures_util::future::BoxFuture;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{Arc, LazyLock, Mutex},
};
use tokio::sync::watch;

const MAX_SESSIONS: usize = 32;
const MAX_OWNER_SESSIONS: usize = 4;
const MAX_TURNS: usize = 64;
const MAX_FRAMES: usize = 16_384;
const MAX_BYTES: usize = 8 * 1024 * 1024;
const TERMINAL_RESERVE: usize = 4096;
const CLOSED: &str = "Temporary Chat is no longer active";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Context {
    Provided,
    LanguagePreference,
    #[default]
    Authorized,
}

impl Context {
    pub(crate) fn for_turn(self, requested: Option<Self>, prompt: &str) -> Self {
        static LANGUAGE: LazyLock<regex::Regex> = LazyLock::new(|| {
            regex::Regex::new(
                r"(?i)\b(?:only|solely)\s+(?:(?:my|the|saved)\s+)*language preference\b",
            )
            .expect("language restriction")
        });
        static PROVIDED: LazyLock<regex::Regex> = LazyLock::new(|| {
            regex::Regex::new(concat!(
                r"(?i)\b(?:(?:only|solely|exclusively)\s+(?:on\s+|from\s+)?",
                r"(?:this|the (?:attached|provided|supplied)|what i (?:provided|supplied))\b",
                r"|(?:without (?:using )?|(?:do not|don't|never) use )(?:any |my |the )?",
                r"(?:saved |earlier |previous |personal )?(?:memories?|personal context|history|previous chats?)\b)",
            ))
            .expect("provided-material restriction")
        });
        let explicit = if PROVIDED.is_match(prompt) {
            Self::Provided
        } else if LANGUAGE.is_match(prompt) {
            Self::LanguagePreference
        } else {
            Self::Authorized
        };
        self.min(requested.unwrap_or_default()).min(explicit)
    }
}

pub(crate) fn is_temporary(id: &str) -> bool {
    id.starts_with("temporary-")
}

#[derive(Clone, Default)]
pub(crate) struct Chats(Arc<Mutex<Registry>>);

#[derive(Default)]
struct Registry {
    closed: bool,
    by_id: HashMap<String, Arc<LiveChat>>,
}

impl Chats {
    pub(crate) fn insert(
        &self,
        auth: AuthState,
        record: SessionRecord,
        context: Context,
    ) -> Option<Arc<LiveChat>> {
        let mut registry = self.0.lock().unwrap();
        let owner = record.user_id.as_deref()?;
        if registry.closed
            || registry.by_id.contains_key(&record.id)
            || registry.by_id.len() >= MAX_SESSIONS
            || registry
                .by_id
                .values()
                .filter(|chat| chat.owner() == owner)
                .count()
                >= MAX_OWNER_SESSIONS
        {
            return None;
        }
        let chat = Arc::new(LiveChat {
            auth,
            record,
            context,
            contents: Mutex::new(Some(Contents::default())),
            changed: watch::channel(()).0,
        });
        registry.by_id.insert(chat.record.id.clone(), chat.clone());
        Some(chat)
    }

    pub(crate) fn get(&self, owner: &str, id: &str) -> Option<Arc<LiveChat>> {
        self.0
            .lock()
            .unwrap()
            .by_id
            .get(id)
            .filter(|chat| chat.owner() == owner)
            .cloned()
    }

    pub(crate) fn end(&self, owner: &str, id: &str) -> bool {
        let mut registry = self.0.lock().unwrap();
        if registry
            .by_id
            .get(id)
            .is_none_or(|chat| chat.owner() != owner)
        {
            return false;
        }
        if let Some(chat) = registry.by_id.remove(id) {
            chat.end();
        }
        true
    }

    pub(crate) fn close(&self) {
        let mut registry = self.0.lock().unwrap();
        registry.closed = true;
        for (_, chat) in registry.by_id.drain() {
            chat.end();
        }
    }
}

pub(crate) struct LiveChat {
    auth: AuthState,
    pub(crate) record: SessionRecord,
    pub(crate) context: Context,
    contents: Mutex<Option<Contents>>,
    changed: watch::Sender<()>,
}

#[derive(Default)]
struct Contents {
    turns: Vec<Turn>,
    active: Option<usize>,
    frames: Vec<Frame>,
    bytes: usize,
}

struct Turn {
    id: String,
    message_id: String,
    created: String,
    display: Option<String>,
    uploads: Uploads,
    events: Vec<TurnEvent>,
    history_bytes: usize,
    provider_history: bool,
    streamed_text: String,
    cancellation: crate::execution::process_runner::ProcessCancellation,
}

#[derive(Clone)]
pub(crate) struct Frame {
    pub(crate) data: Arc<str>,
    pub(crate) terminal: bool,
}

pub(crate) enum BeginError {
    Closed,
    Busy,
    Duplicate,
    Capacity,
}

impl LiveChat {
    pub(crate) fn owner(&self) -> &str {
        self.record.user_id.as_deref().expect("authenticated owner")
    }

    pub(crate) fn describe(&self) -> Value {
        let mut value = json!(&self.record);
        value["contextMode"] = json!("temporary");
        value["temporaryContext"] = json!(self.context);
        value["retention"] = json!({
            "gateway": "Conversation data stays in memory until you end the chat or the gateway restarts.",
            "memory": if self.context == Context::Provided { "disabled" } else { "read-only" },
            "provider": "The selected model backend receives the request. Its retention policy applies separately.",
        });
        value
    }

    pub(crate) fn authorized_on(&self, db: &rusqlite::Connection) -> rusqlite::Result<bool> {
        if self.contents.lock().unwrap().is_none()
            || !UserService::new(db).exists(self.owner())?
            || !self.record.allows_local_execution(db, self.owner())?
        {
            return Ok(false);
        }
        let Some(id) = self.record.project_id.as_deref() else {
            return Ok(true);
        };
        Ok(ProjectService::new(db)
            .get(id, Some(self.owner()))?
            .is_some_and(|project| {
                project.root_path.as_deref() == self.record.project_path.as_deref()
            }))
    }

    pub(crate) async fn authorized(self: &Arc<Self>) -> Result<bool, String> {
        let chat = self.clone();
        self.auth
            .with_read_database(move |db| Ok(chat.authorized_on(db)?))
            .await
            .map_err(|_| "Temporary Chat access could not be verified".into())
    }

    fn end(&self) {
        if let Some(contents) = self.contents.lock().unwrap().take() {
            if let Some(index) = contents.active {
                contents.turns[index].cancellation.cancel();
            }
            self.changed.send_replace(());
        }
    }

    pub(crate) fn cancel(&self) -> bool {
        let guard = self.contents.lock().unwrap();
        guard
            .as_ref()
            .and_then(|contents| contents.active.map(|index| &contents.turns[index]))
            .is_some_and(|turn| {
                turn.cancellation.cancel();
                true
            })
    }

    pub(crate) fn subscribe(&self) -> watch::Receiver<()> {
        self.changed.subscribe()
    }

    pub(crate) fn frame(&self, offset: usize) -> Option<Option<Frame>> {
        let guard = self.contents.lock().unwrap();
        Some(guard.as_ref()?.frames.get(offset).cloned())
    }

    pub(crate) fn snapshot(&self, limit: usize, before: Option<usize>) -> Option<Value> {
        let guard = self.contents.lock().unwrap();
        let contents = guard.as_ref()?;
        let mut rows = Vec::new();
        for (index, turn) in contents.turns.iter().enumerate() {
            if let Some(message) = turn.events.first() {
                let content = match message {
                    TurnEvent::User { content } | TurnEvent::UploadedUser { content, .. } => {
                        content
                    }
                    _ => continue,
                };
                rows.push(json!({
                    "id":turn.message_id,"role":"user","content":content,"createdAt":turn.created,
                    "authorUserId":self.owner(),"segments":turn.display,
                }));
                if !turn.streamed_text.is_empty()
                    || index < contents.turns.len().saturating_sub(1)
                    || contents.active == Some(index)
                {
                    rows.push(json!({
                        "id":turn.id,"role":"assistant","content":turn.streamed_text,"createdAt":turn.created,
                    }));
                }
            }
        }
        let total = rows.len();
        let end = before.unwrap_or(total).min(total);
        let start = end.saturating_sub(limit);
        let turn_id = contents.active.map(|index| &contents.turns[index].id);
        Some(json!({
            "messages": &rows[start..end], "total":total,"hasMore":start > 0,"limit":limit,
            "seq":contents.frames.len(),"streaming":turn_id.is_some(),"turnId":turn_id,
        }))
    }

    pub(crate) fn begin(
        self: &Arc<Self>,
        message_id: Option<String>,
        display: Option<String>,
        uploads: Uploads,
        context: Context,
        cancellation: crate::execution::process_runner::ProcessCancellation,
    ) -> Result<(TurnLease, usize), BeginError> {
        let mut guard = self.contents.lock().unwrap();
        let contents = guard.as_mut().ok_or(BeginError::Closed)?;
        if contents.active.is_some() {
            return Err(BeginError::Busy);
        }
        if message_id
            .as_ref()
            .is_some_and(|id| contents.turns.iter().any(|turn| &turn.message_id == id))
        {
            return Err(BeginError::Duplicate);
        }
        let bytes =
            uploads.encoded_bytes() + display.as_ref().map_or(0, String::len) + TERMINAL_RESERVE;
        if contents.turns.len() == MAX_TURNS
            || contents.frames.len() >= MAX_FRAMES
            || contents.bytes.saturating_add(bytes) > MAX_BYTES
        {
            return Err(BeginError::Capacity);
        }
        let id = crate::db::identifiers::uuidv7().to_string();
        let index = contents.turns.len();
        contents.turns.push(Turn {
            id: id.clone(),
            message_id: message_id.unwrap_or_else(|| format!("user-{id}")),
            created: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            display,
            uploads,
            events: Vec::new(),
            history_bytes: 0,
            provider_history: false,
            streamed_text: String::new(),
            cancellation,
        });
        contents.active = Some(index);
        contents.bytes += bytes;
        Ok((
            TurnLease {
                store: TurnStore {
                    chat: self.clone(),
                    index,
                    id,
                    context,
                },
                reserved: bytes,
            },
            contents.frames.len(),
        ))
    }
}

pub(crate) struct TurnLease {
    pub(crate) store: TurnStore,
    reserved: usize,
}

impl Drop for TurnLease {
    fn drop(&mut self) {
        let mut guard = self.store.chat.contents.lock().unwrap();
        if let Some(contents) = guard.as_mut()
            && self.store.is_active(contents)
        {
            let turn = &contents.turns[self.store.index];
            turn.cancellation.cancel();
            if turn.events.is_empty() {
                contents.turns.pop();
                contents.bytes -= self.reserved;
            }
            contents.active = None;
            self.store.chat.changed.send_replace(());
        }
    }
}

#[derive(Clone)]
pub(crate) struct TurnStore {
    pub(crate) chat: Arc<LiveChat>,
    index: usize,
    id: String,
    pub(crate) context: Context,
}

impl TurnStore {
    fn is_active(&self, contents: &Contents) -> bool {
        contents.active == Some(self.index) && contents.turns[self.index].id == self.id
    }

    pub(crate) fn push(&self, mut event: Value, event_limit: usize) -> Result<(), String> {
        let mut guard = self.chat.contents.lock().unwrap();
        let contents = guard.as_mut().filter(|c| self.is_active(c)).ok_or(CLOSED)?;
        // A provider can report errors through the returned turn result. Only the
        // host emits the terminal event, after settling the in-memory history.
        if matches!(event["type"].as_str(), Some("done" | "error")) {
            return Ok(());
        }
        let offset = contents.frames.len() + 1;
        event["seq"] = json!(offset);
        event["turnId"] = json!(self.id);
        let frame = event.to_string();
        let token = (event["type"] == "token")
            .then(|| event["content"].as_str())
            .flatten();
        let bytes = frame.len() + token.map_or(0, str::len);
        if frame.len() > event_limit
            || contents.frames.len() >= MAX_FRAMES
            || contents.bytes.saturating_add(bytes) > MAX_BYTES
        {
            return Err("Temporary Chat capacity exhausted".into());
        }
        if let Some(token) = token {
            contents.turns[self.index].streamed_text.push_str(token);
        }
        contents.bytes += bytes;
        contents.frames.push(Frame {
            data: frame.into(),
            terminal: false,
        });
        self.chat.changed.send_replace(());
        Ok(())
    }

    pub(crate) fn finish(&self, outcome: bool, mut terminal: Value) {
        let mut guard = self.chat.contents.lock().unwrap();
        if let Some(contents) = guard.as_mut()
            && self.is_active(contents)
        {
            contents.turns[self.index].provider_history = outcome;
            contents.active = None;
            terminal["seq"] = json!(contents.frames.len() + 1);
            terminal["turnId"] = json!(self.id);
            contents.frames.push(Frame {
                data: terminal.to_string().into(),
                terminal: true,
            });
            self.chat.changed.send_replace(());
        }
    }

    pub(crate) fn attachments(&self, name: &str, input: &Value) -> Result<Value, String> {
        let guard = self.chat.contents.lock().unwrap();
        let contents = guard.as_ref().filter(|c| self.is_active(c)).ok_or(CLOSED)?;
        let first = if self.context == Context::Authorized {
            0
        } else {
            self.index
        };
        let turns = &contents.turns[first..=self.index];
        if name == super::chat_attachments::LIST {
            let offset = input
                .get("offset")
                .map_or(Some(0), Value::as_u64)
                .and_then(|n| usize::try_from(n).ok())
                .ok_or("Invalid attachment offset")?;
            let mut rows = turns
                .iter()
                .rev()
                .flat_map(|turn| turn.uploads.attachment_rows(&turn.message_id))
                .skip(offset)
                .take(11)
                .collect::<Vec<_>>();
            let next = (rows.len() > 10).then_some(offset.saturating_add(10));
            rows.truncate(10);
            return Ok(json!({
                "ok":true,"message":"Uploaded files in this conversation.",
                "data":{"attachments":rows,"nextOffset":next}
            }));
        }
        let message = input["messageId"]
            .as_str()
            .ok_or("Invalid attachment message")?;
        let index = input["index"]
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .ok_or("Invalid attachment index")?;
        let turn = turns
            .iter()
            .find(|turn| turn.message_id == message)
            .ok_or("Chat attachment unavailable in this turn")?;
        Ok(turn.uploads.read_attachment(index, input))
    }
}

impl TurnPersistence for TurnStore {
    fn check_authority(&self) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async move {
            if self.chat.authorized().await?
                && self
                    .chat
                    .contents
                    .lock()
                    .unwrap()
                    .as_ref()
                    .is_some_and(|c| self.is_active(c))
            {
                Ok(())
            } else {
                Err(CLOSED.into())
            }
        })
    }

    fn check_capacity(
        &self,
        events: usize,
        bytes: usize,
        _: usize,
    ) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async move {
            let guard = self.chat.contents.lock().unwrap();
            let contents = guard.as_ref().filter(|c| self.is_active(c)).ok_or(CLOSED)?;
            if contents.frames.len().saturating_add(events) >= MAX_FRAMES
                || contents.bytes.saturating_add(bytes) > MAX_BYTES
            {
                return Err("Temporary Chat capacity exhausted".into());
            }
            Ok(())
        })
    }

    fn append(&self, event: TurnEvent) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async move {
            let bytes = event.to_message().to_string().len();
            let mut guard = self.chat.contents.lock().unwrap();
            let contents = guard.as_mut().filter(|c| self.is_active(c)).ok_or(CLOSED)?;
            if contents.bytes.saturating_add(bytes) > MAX_BYTES {
                return Err("Temporary Chat capacity exhausted".into());
            }
            let turn = &mut contents.turns[self.index];
            if let TurnEvent::Assistant { content, .. } = &event
                && turn.streamed_text.is_empty()
                && !content.is_empty()
            {
                if contents
                    .bytes
                    .saturating_add(bytes)
                    .saturating_add(content.len())
                    > MAX_BYTES
                {
                    return Err("Temporary Chat capacity exhausted".into());
                }
                turn.streamed_text.push_str(content);
                contents.bytes += content.len();
            }
            turn.history_bytes += bytes + 1;
            turn.events.push(event);
            contents.bytes += bytes;
            Ok(())
        })
    }
}

impl SessionTurnStore for TurnStore {
    fn identity(&self) -> (&str, &str) {
        (self.chat.owner(), &self.chat.record.id)
    }

    fn admission_key(&self) -> TurnStoreKey {
        TurnStoreKey::Chat(self.chat.record.id.clone())
    }

    fn owned_handle(&self) -> Arc<dyn SessionTurnStore> {
        Arc::new(self.clone())
    }

    fn load(&self) -> BoxFuture<'_, Result<Vec<TurnEvent>, String>> {
        Box::pin(async move { Ok(self.load_for_turn(MAX_BYTES).await?.messages) })
    }

    fn load_for_turn(
        &self,
        max_history_bytes: usize,
    ) -> BoxFuture<'_, Result<TurnHistory<TurnEvent>, String>> {
        Box::pin(async move {
            let guard = self.chat.contents.lock().unwrap();
            let contents = guard.as_ref().filter(|c| self.is_active(c)).ok_or(CLOSED)?;
            let mut bytes = 0usize;
            let prior = &contents.turns[..self.index];
            let mut retained = Vec::new();
            if self.context == Context::Authorized {
                for turn in prior.iter().rev().filter(|turn| turn.provider_history) {
                    bytes += turn.history_bytes;
                    if bytes > max_history_bytes / 2 {
                        break;
                    }
                    retained.push(turn);
                }
            }
            let messages = retained
                .into_iter()
                .rev()
                .flat_map(|turn| turn.events.iter().cloned())
                .collect();
            Ok(TurnHistory::new(messages))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{db, execution::process_runner::ProcessCancellation};

    fn fixture() -> (AuthState, SessionRecord) {
        let db = db::open_database(std::path::Path::new(":memory:")).unwrap();
        db::migrate_database(&db).unwrap();
        db.execute_batch("
            INSERT INTO users(id,username,password_hash,created_at,updated_at)
              VALUES ('owner','owner','fixture','old','old'),('other','other','fixture','old','old');
            INSERT INTO projects(id,user_id,title,root_path,created_at,last_active_at,status)
              VALUES ('a','owner','A','/a','old','old','active');
            INSERT INTO project_members(project_id,user_id,created_at) VALUES ('a','other','old');
        ").unwrap();
        (
            AuthState::new(db, "temporary-chat-test-secret".into()).unwrap(),
            SessionRecord {
                id: "temporary-test".into(),
                user_id: Some("owner".into()),
                project_id: Some("a".into()),
                shared_with_project: false,
                name: None,
                project_path: Some("/a".into()),
                created_at: "2026-01-01".into(),
                last_active_at: "2026-01-01".into(),
                viewed_at: None,
                status: Some("active".into()),
                metadata: None,
            },
        )
    }

    #[tokio::test]
    async fn temporary_end_revokes_live_history_and_discards_late_frames() {
        let (auth, record) = fixture();
        let chats = Chats::default();
        let chat = chats
            .insert(auth.clone(), record, Context::Authorized)
            .unwrap();
        assert!(chat.authorized().await.unwrap());
        assert!(chats.get("other", "temporary-test").is_none());
        assert!(!chats.end("other", "temporary-test"));
        let cancellation = ProcessCancellation::default();
        let (active, _) = chat
            .begin(
                None,
                None,
                Uploads::default(),
                Context::Authorized,
                cancellation.clone(),
            )
            .ok()
            .unwrap();
        let event = TurnEvent::User {
            content: "temporary-marker".into(),
        };
        active.store.append(event.clone()).await.unwrap();
        active
            .store
            .push(json!({"type":"token","content":"live response"}), 4096)
            .unwrap();
        assert_eq!(
            chat.snapshot(10, None).unwrap()["messages"][1]["content"],
            "live response"
        );
        assert!(chat.frame(0).unwrap().is_some());
        assert!(chats.end("owner", "temporary-test"));
        assert!(cancellation.is_cancelled());
        assert!(active.store.append(event).await.is_err());
        assert!(
            active
                .store
                .push(json!({"type":"token","content":"late"}), 4096)
                .is_err()
        );
        active.store.finish(true, json!({"type":"done"}));
        assert!(chat.frame(0).is_none());
        assert!(chat.snapshot(10, None).is_none());
        assert!(!chat.authorized().await.unwrap());
        assert!(Chats::default().get("owner", "temporary-test").is_none());
        let counts = auth
            .with_read_database(|db| {
                Ok((
                    db.query_row("SELECT count(*) FROM sessions", [], |row| {
                        row.get::<_, i64>(0)
                    })?,
                    db.query_row("SELECT count(*) FROM messages", [], |row| {
                        row.get::<_, i64>(0)
                    })?,
                ))
            })
            .await
            .unwrap();
        assert_eq!(counts, (0, 0));
        auth.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn temporary_restricted_turn_excludes_live_history_and_old_attachments() {
        let (auth, record) = fixture();
        let chats = Chats::default();
        let chat = chats
            .insert(auth.clone(), record, Context::Authorized)
            .unwrap();
        let uploads = Uploads::parse(&json!({"attachments":[
            {"name":"old.txt","mimeType":"text/plain","data":"b2xk"}
        ]}))
        .unwrap();
        let (active, _) = chat
            .begin(
                Some("old".into()),
                None,
                uploads,
                Context::Authorized,
                ProcessCancellation::default(),
            )
            .ok()
            .unwrap();
        let event = TurnEvent::User {
            content: "an earlier request".into(),
        };
        active.store.append(event.clone()).await.unwrap();
        active.store.finish(true, json!({"type":"done"}));
        drop(active);

        let scope = chat
            .context
            .for_turn(None, "Give me a second opinion using only this document");
        assert_eq!(scope, Context::Provided);
        let uploads = Uploads::parse(&json!({"attachments":[
            {"name":"new.txt","mimeType":"text/plain","data":"bmV3"}
        ]}))
        .unwrap();
        let (restricted, _) = chat
            .begin(
                Some("current".into()),
                None,
                uploads,
                scope,
                ProcessCancellation::default(),
            )
            .ok()
            .unwrap();
        assert!(restricted.store.load().await.unwrap().is_empty());
        assert!(
            restricted
                .store
                .attachments(
                    "chat.attachment.read",
                    &json!({
                        "messageId":"old","index":0
                    })
                )
                .is_err()
        );
        let result = restricted
            .store
            .attachments(
                "chat.attachment.read",
                &json!({
                    "messageId":"current","index":0
                }),
            )
            .unwrap();
        assert_eq!(result["data"]["content"], "new");
        drop(restricted);

        let (ordinary, _) = chat
            .begin(
                None,
                None,
                Uploads::default(),
                Context::Authorized,
                ProcessCancellation::default(),
            )
            .ok()
            .unwrap();
        assert_eq!(ordinary.store.load().await.unwrap(), [event]);
        assert_eq!(
            Context::Provided.for_turn(Some(Context::Authorized), "Use saved context"),
            Context::Provided
        );
        assert_eq!(
            chat.context
                .for_turn(None, "Use only my language preference"),
            Context::LanguagePreference
        );
        auth.with_database(|db| {
            db.execute(
                "UPDATE projects SET root_path='/elsewhere' WHERE id='a'",
                [],
            )?;
            Ok(())
        })
        .await
        .unwrap();
        assert!(ordinary.store.check_authority().await.is_err());
        auth.shutdown().await.unwrap();
    }
}
