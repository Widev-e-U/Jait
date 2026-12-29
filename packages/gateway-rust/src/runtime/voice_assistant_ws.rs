//! `/ws/voice-assistant`: the browser's GPT Live socket, relayed to the OpenAI
//! Realtime API. Mirrors `packages/gateway/src/voice-assistant/service.ts`:
//! the `token` query JWT names the user, the user's own `OPENAI_API_KEY`
//! setting wins over the server key, and `voice_assistant::RealtimeSession`
//! translates frames in both directions.
//!
//! The host saves finalized turns to an owner-scoped "GPT Live" chat. The
//! host also supports inspecting the active workspace and navigating the browser.
use crate::{
    app_config::AppConfig,
    routes::auth::AuthState,
    security::{
        consent_manager::ConsentManager,
        http_auth::{current_timestamp, verify_auth_token_claims_at},
    },
    services::{
        sessions::{SessionRecord, SessionService},
        users::UserService,
    },
    voice::VoiceFuture,
    voice_assistant::{
        TranscriptMessage,
        config::{self, DEFAULT_REALTIME_URL, Identity, SessionConfig},
        relay::{self, Input, RelayIo},
    },
    ws::{HandshakeRequest, WsHub},
};
use futures_util::{SinkExt, StreamExt};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use std::{collections::BTreeMap, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    sync::watch,
};
use tokio_tungstenite::{
    WebSocketStream, connect_async_with_config,
    tungstenite::{
        Message,
        client::IntoClientRequest,
        http::{HeaderValue, header::AUTHORIZATION},
        protocol::{CloseFrame, Role, WebSocketConfig},
    },
};

mod delegation_host;
mod workspace;

pub const VOICE_ASSISTANT_PATH: &str = "/ws/voice-assistant";
/// The relay refuses frames over 1 MiB; leave room for the JSON envelope.
const MAX_FRAME_BYTES: usize = 2 << 20;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const CLOSE_TIMEOUT: Duration = Duration::from_secs(2);
const TURN_DETECTION_ENV: [&str; 5] = [
    "OPENAI_REALTIME_TURN_DETECTION",
    "OPENAI_REALTIME_SEMANTIC_EAGERNESS",
    "OPENAI_REALTIME_VAD_THRESHOLD",
    "OPENAI_REALTIME_PREFIX_PADDING_MS",
    "OPENAI_REALTIME_SILENCE_DURATION_MS",
];

pub struct VoiceAssistantHost {
    auth: AuthState,
    hub: Arc<WsHub>,
    config: SessionConfig,
    consent: Option<ConsentManager>,
    working_directory: String,
    models_config: crate::services::jait_models::JaitModelsConfig,
    model_fetchers: Option<Arc<dyn crate::services::jait_models::ModelFetchers>>,
    system_one: Option<Arc<crate::services::system_one::SystemOne>>,
    providers: crate::providers::registry::ProviderRegistry,
}

impl VoiceAssistantHost {
    /// `JAIT_RUST_OPENAI_REALTIME_URL` lets the operator point the relay at another
    /// Realtime-compatible `ws`/`wss` endpoint; users cannot change the destination.
    fn registered_providers(&self, owner: &str) -> Vec<String> {
        let mut registered = vec!["jait".to_string()];
        for provider in self.providers.list() {
            let id = provider.id();
            if id != "jait"
                && self.providers.is_visible_to(id, owner)
                && !registered.iter().any(|existing| existing == id)
            {
                registered.push(id.to_string());
            }
        }
        registered
    }

    pub fn from_lookup(
        auth: AuthState,
        hub: Arc<WsHub>,
        lookup: impl Fn(&str) -> Option<String>,
        consent: Option<ConsentManager>,
        providers: crate::providers::registry::ProviderRegistry,
    ) -> Self {
        let app: AppConfig = crate::app_config::load_with(&lookup);
        let nonempty = |key: &str| lookup(key).filter(|v| !v.trim().is_empty());
        let environment = TURN_DETECTION_ENV
            .iter()
            .filter_map(|key| lookup(key).map(|value| ((*key).to_owned(), value)))
            .collect();
        let mut models_config = crate::services::jait_models::JaitModelsConfig::default();
        if let Some(value) = nonempty("OPENAI_API_KEY") {
            models_config.openai_api_key = value.trim().to_owned();
        }
        if let Some(value) = nonempty("OPENAI_BASE_URL") {
            models_config.openai_base_url = value.trim().to_owned();
        }
        if let Some(value) = nonempty("OLLAMA_URL") {
            models_config.ollama_url = value.trim().to_owned();
        }
        if let Some(value) = nonempty("OMNIROUTE_BASE_URL") {
            models_config.omniroute_base_url = value.trim().to_owned();
        }
        if let Some(value) = nonempty("OMNIROUTE_API_KEY") {
            models_config.omniroute_api_key = value.trim().to_owned();
        }
        let model_fetchers: Option<Arc<dyn crate::services::jait_models::ModelFetchers>> =
            crate::providers::model_fetchers::SystemCatalogueHttp::new()
                .ok()
                .map(|http| {
                    Arc::new(crate::providers::model_fetchers::ModelFetchers::new(
                        Arc::new(http),
                        None,
                    )) as Arc<dyn crate::services::jait_models::ModelFetchers>
                });
        let system_one = crate::services::system_one::HttpDecisionTransport::new(1 << 20)
            .ok()
            .map(|transport| {
                Arc::new(crate::services::system_one::SystemOne::new(Arc::new(
                    transport,
                )))
            });
        Self {
            auth,
            hub,
            consent,
            working_directory: lookup("JAIT_RUST_PROJECT_ROOT").unwrap_or_else(|| {
                std::env::current_dir()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned()
            }),
            models_config,
            model_fetchers,
            system_one,
            providers,
            config: SessionConfig {
                model: app.realtime_model,
                transcribe_model: app.realtime_transcribe_model,
                voice: app.realtime_voice,
                stt_prompt: app.realtime_stt_prompt.unwrap_or_default(),
                server_api_key: app.openai_api_key.trim().to_owned(),
                locale: locale(
                    ["LC_ALL", "LC_MESSAGES", "LANG"]
                        .iter()
                        .find_map(|k| nonempty(k)),
                ),
                realtime_url: nonempty("JAIT_RUST_OPENAI_REALTIME_URL")
                    .map(|v| v.trim().to_owned())
                    .unwrap_or_else(|| DEFAULT_REALTIME_URL.to_owned()),
                environment,
            },
        }
    }

    /// The live user named by an unexpired token, with their saved API keys.
    async fn authenticate(
        &self,
        token: Option<String>,
    ) -> Option<(Identity, BTreeMap<String, String>, u64)> {
        let (user, expires_at) =
            verify_auth_token_claims_at(&token?, &self.auth.signing_secret(), current_timestamp())?;
        let expires_at = expires_at?;
        let id = user.id.clone();
        let keys = self
            .auth
            .with_database(move |db| {
                let users = UserService::new(db);
                if users.find_by_id(&id)?.is_none() {
                    return Ok(None);
                }
                Ok(Some(users.get_settings(&id)?.api_keys))
            })
            .await
            .ok()??;
        Some((
            Identity {
                id: user.id,
                username: user.username,
            },
            keys,
            expires_at,
        ))
    }

    pub async fn serve(
        self: Arc<Self>,
        io: TokioIo<hyper::upgrade::Upgraded>,
        handshake: HandshakeRequest,
        mut stop: watch::Receiver<bool>,
    ) {
        let mut client =
            WebSocketStream::from_raw_socket(io, Role::Server, Some(socket_config())).await;
        let Some((user, keys, expires_at)) = self.authenticate(handshake.bearer_token()).await
        else {
            return reject(&mut client, "Unauthorized", 4001, "Unauthorized").await;
        };
        let owner = user.id.clone();
        let registered = self.registered_providers(&owner);
        let consent = self.consent.clone().unwrap_or_default();
        let provisional = delegation_host::LiveVoiceHost::new(
            self.auth.clone(),
            consent.clone(),
            owner.clone(),
            format!("voice-pending-{}", uuid::Uuid::new_v4()),
            self.working_directory.clone(),
            keys.clone(),
            registered.clone(),
            self.models_config.clone(),
            self.model_fetchers.clone(),
            self.system_one.clone(),
            self.providers.clone(),
        );
        let schemas = workspace::tool_schemas(&provisional);
        let connection = match config::authorize(Some(user), keys.clone(), &self.config, &schemas) {
            Ok(connection) => connection,
            Err((4002, message)) => {
                return reject(&mut client, message, 4002, "Not configured").await;
            }
            Err((code, message)) => return reject(&mut client, message, code, message).await,
        };
        let Some(provider) = connect(&connection.provider_url, &connection.api_key).await else {
            return reject(
                &mut client,
                "OpenAI connection error",
                4003,
                "OpenAI connection failed",
            )
            .await;
        };
        let remaining = expires_at.saturating_sub(current_timestamp());
        let owner = connection.user.id.clone();
        let voice_session = match self
            .auth
            .with_database({
                let owner = owner.clone();
                move |db| Ok(SessionService::new(db).create_voice_chat(&owner)?)
            })
            .await
        {
            Ok(session) => session,
            Err(_) => {
                return reject(
                    &mut client,
                    "Unable to start voice session",
                    1011,
                    "Voice session creation failed",
                )
                .await;
            }
        };
        let session_id = voice_session.id.clone();
        let live_host = delegation_host::LiveVoiceHost::new(
            self.auth.clone(),
            consent,
            owner.clone(),
            session_id.clone(),
            self.working_directory.clone(),
            keys,
            registered,
            self.models_config.clone(),
            self.model_fetchers.clone(),
            self.system_one.clone(),
            self.providers.clone(),
        );
        let tools = workspace::ConnectionTools::new(&self.auth, &connection.user.id, live_host);
        let mut io = Io {
            client,
            provider,
            transcript: TranscriptWriter {
                host: &self,
                owner: connection.user.id.clone(),
                chat_id: Some(session_id),
                pending_session: Some(voice_session),
                announced: false,
            },
            expires: tokio::time::Instant::now() + Duration::from_secs(remaining),
            expired: false,
            close: None,
        };
        let outcome = tokio::select! {
            result = relay::run(&mut io, &tools, connection.session_update) => Some(result),
            _ = stopped(&mut stop) => None,
        };
        let (code, reason, error) = match outcome {
            None => (1001, "Gateway shutting down", None),
            Some(Err(_)) if io.expired => (4001, "Unauthorized", Some("Session expired".into())),
            Some(Err(error)) => (1011, "Voice relay error", Some(error)),
            Some(Ok(())) => {
                let (code, reason) = io.close.unwrap_or((1000, "Voice relay ended"));
                (code, reason, None)
            }
        };
        if let Some(message) = error {
            let frame = json!({"type":"error","message":message});
            let _ = tokio::time::timeout(
                CLOSE_TIMEOUT,
                io.client.send(Message::text(frame.to_string())),
            )
            .await;
        }
        let provider_reason = if code == 1000 {
            reason
        } else {
            "Voice relay ended"
        };
        let _ = tokio::join!(
            close(&mut io.client, code, reason),
            close(&mut io.provider, 1000, provider_reason),
        );
    }
}

/// Node resolves the locale from ICU, which follows the POSIX locale variables.
fn locale(raw: Option<String>) -> String {
    raw.as_deref()
        .and_then(|value| value.split(['.', '@']).next())
        .filter(|value| !value.is_empty() && *value != "C" && *value != "POSIX")
        .map(|value| value.replace('_', "-"))
        .unwrap_or_else(|| "en-US".into())
}

fn socket_config() -> WebSocketConfig {
    WebSocketConfig::default()
        .max_message_size(Some(MAX_FRAME_BYTES))
        .max_frame_size(Some(MAX_FRAME_BYTES))
}

type Provider = WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// Socket errors can include the request URL, so failures are reported statically.
async fn connect(url: &str, api_key: &str) -> Option<Provider> {
    let mut request = url.into_client_request().ok()?;
    request.headers_mut().insert(
        AUTHORIZATION,
        HeaderValue::from_str(&format!("Bearer {api_key}")).ok()?,
    );
    let (socket, _) = tokio::time::timeout(
        CONNECT_TIMEOUT,
        connect_async_with_config(request, Some(socket_config()), false),
    )
    .await
    .ok()?
    .ok()?;
    Some(socket)
}

async fn stopped(stop: &mut watch::Receiver<bool>) {
    while !*stop.borrow_and_update() {
        if stop.changed().await.is_err() {
            std::future::pending::<()>().await;
        }
    }
}

async fn reject<S: AsyncRead + AsyncWrite + Unpin>(
    client: &mut WebSocketStream<S>,
    message: &str,
    code: u16,
    reason: &str,
) {
    let frame = json!({"type":"error","message":message});
    let _ =
        tokio::time::timeout(CLOSE_TIMEOUT, client.send(Message::text(frame.to_string()))).await;
    close(client, code, reason).await;
}

async fn close<S: AsyncRead + AsyncWrite + Unpin>(
    socket: &mut WebSocketStream<S>,
    code: u16,
    reason: &str,
) {
    let frame = CloseFrame {
        code: code.into(),
        reason: reason.to_owned().into(),
    };
    let _ = tokio::time::timeout(CLOSE_TIMEOUT, socket.close(Some(frame))).await;
}

struct TranscriptWriter<'a> {
    host: &'a VoiceAssistantHost,
    owner: String,
    chat_id: Option<String>,
    pending_session: Option<SessionRecord>,
    announced: bool,
}

impl TranscriptWriter<'_> {
    async fn open(&mut self) -> Result<String, String> {
        if let Some(id) = &self.chat_id {
            if let Some(session) = self.pending_session.take() {
                return Ok(self.publish_session(session, false));
            }
            return Ok(id.clone());
        }
        let owner = self.owner.clone();
        let session = self
            .host
            .auth
            .with_database(move |db| Ok(SessionService::new(db).create_voice_chat(&owner)?))
            .await
            .map_err(|_| "Could not open the call chat.".to_owned())?;
        Ok(self.publish_session(session, false))
    }

    async fn save(&mut self, message: TranscriptMessage) -> Result<Option<String>, String> {
        let owner = self.owner.clone();
        let chat_id = self.chat_id.clone();
        let session = self
            .host
            .auth
            .with_database(move |db| {
                Ok(SessionService::new(db).append_voice_transcript(
                    chat_id.as_deref(),
                    &owner,
                    message,
                )?)
            })
            .await
            .map_err(|_| "GPT Live message persistence failed".to_owned())?;
        Ok(session.map(|session| self.publish_session(session, true)))
    }

    fn publish_session(&mut self, session: SessionRecord, transcript_updated: bool) -> String {
        let kind = if self.announced {
            "chat.updated"
        } else {
            "chat.created"
        };
        self.pending_session = None;
        self.announced = true;
        self.chat_id = Some(session.id.clone());
        self.host.hub.broadcast_user_event(&self.owner, json!({
            "type": kind,
            "sessionId": session.id,
            "timestamp": session.last_active_at,
            "payload": {"session": session, "projectId": session.project_id, "transcriptUpdated": transcript_updated},
        }));
        session.id
    }
}

struct Io<'a, C> {
    client: WebSocketStream<C>,
    provider: Provider,
    transcript: TranscriptWriter<'a>,
    expires: tokio::time::Instant,
    expired: bool,
    close: Option<(u16, &'static str)>,
}

enum Frame {
    Data(Vec<u8>),
    Closed,
    Control,
}
fn frame(message: Option<Result<Message, tokio_tungstenite::tungstenite::Error>>) -> Frame {
    match message {
        Some(Ok(Message::Text(text))) => Frame::Data(text.as_str().as_bytes().to_vec()),
        Some(Ok(Message::Binary(bytes))) => Frame::Data(bytes.to_vec()),
        Some(Ok(Message::Ping(_) | Message::Pong(_) | Message::Frame(_))) => Frame::Control,
        Some(Ok(Message::Close(_)) | Err(_)) | None => Frame::Closed,
    }
}

impl<C: AsyncRead + AsyncWrite + Unpin + Send> RelayIo for Io<'_, C> {
    fn open_chat(&mut self) -> VoiceFuture<'_, String> {
        Box::pin(self.transcript.open())
    }

    fn save_transcript(&mut self, message: TranscriptMessage) -> VoiceFuture<'_, Option<String>> {
        Box::pin(self.transcript.save(message))
    }

    fn next(&mut self) -> VoiceFuture<'_, Input> {
        Box::pin(async move {
            loop {
                tokio::select! {
                    _ = tokio::time::sleep_until(self.expires) => {
                        self.expired = true;
                        return Ok(Input::TransportError("Voice session expired".into()));
                    }
                    message = self.client.next() => match frame(message) {
                        Frame::Data(bytes) => return Ok(Input::Client(bytes)),
                        Frame::Closed => return Ok(Input::ClientClosed),
                        Frame::Control => {}
                    },
                    message = self.provider.next() => match frame(message) {
                        Frame::Data(bytes) => return Ok(Input::Provider(bytes)),
                        Frame::Closed => return Ok(Input::ProviderClosed),
                        Frame::Control => {}
                    },
                }
            }
        })
    }
    fn client(&mut self, message: Value) -> VoiceFuture<'_, ()> {
        Box::pin(async move {
            self.client
                .send(Message::text(message.to_string()))
                .await
                .map_err(|_| "Voice client write failed".to_owned())
        })
    }
    fn provider(&mut self, message: Value) -> VoiceFuture<'_, ()> {
        Box::pin(async move {
            self.provider
                .send(Message::text(message.to_string()))
                .await
                .map_err(|_| "Voice provider write failed".to_owned())
        })
    }
    /// The first reason wins; `serve` sends both close frames once the relay returns.
    fn close(&mut self, code: u16, reason: &str) {
        if self.close.is_none() {
            self.close = Some((code, static_reason(reason)));
        }
    }
}

fn static_reason(reason: &str) -> &'static str {
    [
        "OpenAI disconnected",
        "Client disconnected",
        "Voice stopped by assistant",
        "OpenAI rejected session configuration",
    ]
    .into_iter()
    .find(|known| *known == reason)
    .unwrap_or("Voice relay ended")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn locale_follows_posix_variables_like_icu() {
        assert_eq!(locale(Some("de_AT.UTF-8".into())), "de-AT");
        assert_eq!(locale(Some("C.UTF-8".into())), "en-US");
        assert_eq!(locale(None), "en-US");
    }
}
