//! `/ws/voice-assistant` through the production binary, relayed to a mock OpenAI
//! Realtime endpoint the test drives frame by frame. The frames match the Node
//! relay in `packages/gateway/src/voice-assistant/service.ts`.
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex, mpsc},
    time::Duration,
};
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream,
    tungstenite::{
        Message,
        handshake::server::{Request, Response},
        protocol::frame::coding::CloseCode,
    },
};

const WAIT: Duration = Duration::from_secs(10);

type Browser = WebSocketStream<MaybeTlsStream<TcpStream>>;
type Upstream = WebSocketStream<TcpStream>;

struct Gateway {
    child: Child,
    directory: PathBuf,
    base: String,
}

impl Gateway {
    fn start(realtime_url: &str) -> Self {
        Self::start_with_env(realtime_url, &[])
    }

    fn start_with_env(realtime_url: &str, extra_env: &[(&str, &str)]) -> Self {
        let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/binary-voice-assistant-ws-tests")
            .join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir_all(&directory).unwrap();
        let directory = directory.canonicalize().unwrap();
        let mut command = Command::new(env!("CARGO_BIN_EXE_jait-gateway"));
        command
            .env_clear()
            .env("HOME", &directory)
            .env("JAIT_RUST_APPLICATION", "1")
            .env("JAIT_RUST_PORT", "0")
            .env("JAIT_RUST_PROJECT_ROOT", &directory)
            .env("JAIT_RUST_DB", directory.join("gateway.sqlite"))
            .env("JWT_SECRET", "isolated-voice-assistant-secret")
            .env("JAIT_RUST_OPENAI_REALTIME_URL", realtime_url)
            .env("LANG", "de_AT.UTF-8");
        for (key, value) in extra_env {
            command.env(key, value);
        }
        let mut child = command
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .unwrap();
        let stdout = child.stdout.take().unwrap();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if let Ok(value) = serde_json::from_str::<Value>(&line)
                    && value["event"] == "gateway.ready"
                {
                    let _ = tx.send(value["address"].as_str().unwrap_or("").to_owned());
                    return;
                }
            }
        });
        let address = match rx.recv_timeout(Duration::from_secs(30)) {
            Ok(address) => address,
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                panic!("gateway failed to become ready: {error}");
            }
        };
        Self {
            child,
            directory,
            base: format!("http://{address}"),
        }
    }
}

impl Drop for Gateway {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}

async fn register(
    client: &reqwest::Client,
    base: &str,
    name: &str,
    invitation: Option<Value>,
) -> String {
    let mut body = json!({"username": name, "password": "voice-pass-123"});
    if let Some(invitation) = invitation {
        body["invitation"] = invitation;
    }
    let response = client
        .post(format!("{base}/api/auth/register"))
        .json(&body)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    response.json::<Value>().await.unwrap()["access_token"]
        .as_str()
        .unwrap()
        .to_owned()
}

/// The handshake the mock Realtime endpoint saw: request target and Authorization.
type Seen = Arc<Mutex<Vec<(String, String)>>>;

/// Accepts upstream connections and hands each socket to the test.
async fn mock_realtime() -> (String, Seen, tokio::sync::mpsc::Receiver<Upstream>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}/v1/realtime", listener.local_addr().unwrap());
    let seen: Seen = Arc::default();
    let (tx, rx) = tokio::sync::mpsc::channel(4);
    let record = seen.clone();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let record = record.clone();
            #[expect(
                clippy::result_large_err,
                reason = "Tungstenite fixes the handshake callback error type"
            )]
            let callback = move |request: &Request, response: Response| {
                let authorization = request
                    .headers()
                    .get("authorization")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("")
                    .to_owned();
                record
                    .lock()
                    .unwrap()
                    .push((request.uri().to_string(), authorization));
                Ok(response)
            };
            if let Ok(socket) = tokio_tungstenite::accept_hdr_async(stream, callback).await {
                let _ = tx.send(socket).await;
            }
        }
    });
    (url, seen, rx)
}

async fn browser(base: &str, token: &str) -> Browser {
    let url = format!(
        "{}/ws/voice-assistant?token={token}",
        base.replace("http://", "ws://")
    );
    tokio_tungstenite::connect_async(url).await.unwrap().0
}

/// Next JSON text frame from either socket kind.
async fn next_json<S>(socket: &mut WebSocketStream<S>) -> Value
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    tokio::time::timeout(WAIT, async {
        loop {
            match socket.next().await {
                Some(Ok(Message::Text(text))) => {
                    let frame: Value = serde_json::from_str(text.as_str()).unwrap();
                    if std::env::var_os("WS_TRACE").is_some() {
                        eprintln!("frame: {frame}");
                    }
                    return frame;
                }
                Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
                other => panic!("expected a JSON frame, got {other:?}"),
            }
        }
    })
    .await
    .expect("frame timed out")
}

/// The close code and reason, after any remaining text frames (returned in order).
async fn closed<S>(socket: &mut WebSocketStream<S>) -> (Vec<Value>, Option<(u16, String)>)
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    tokio::time::timeout(WAIT, async {
        let mut frames = Vec::new();
        loop {
            match socket.next().await {
                Some(Ok(Message::Text(text))) => {
                    frames.push(serde_json::from_str(text.as_str()).unwrap())
                }
                Some(Ok(Message::Close(frame))) => {
                    return (
                        frames,
                        frame.map(|f| (u16::from(f.code), f.reason.as_str().to_owned())),
                    );
                }
                Some(Ok(_)) => {}
                None | Some(Err(_)) => return (frames, None),
            }
        }
    })
    .await
    .expect("close timed out")
}

async fn send(
    socket: &mut WebSocketStream<impl tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin>,
    value: Value,
) {
    socket.send(Message::text(value.to_string())).await.unwrap();
}

/// Opens a relayed session and returns both ends once the browser is listening.
async fn open_session(
    base: &str,
    token: &str,
    upstreams: &mut tokio::sync::mpsc::Receiver<Upstream>,
) -> (Browser, Upstream, Value) {
    let mut client = browser(base, token).await;
    // Frames sent before the provider confirms the session are dropped, as in Node.
    send(&mut client, json!({"type": "commit"})).await;
    let mut upstream = tokio::select! {
        upstream = tokio::time::timeout(WAIT, upstreams.recv()) => {
            upstream.expect("gateway dialed the realtime endpoint").unwrap()
        }
        // A refusal closes the browser socket instead of dialing; report why.
        refused = closed(&mut client) => panic!("browser closed before the provider was dialed: {refused:?}"),
    };
    let update = next_json(&mut upstream).await;
    assert_eq!(update["type"], "session.update");
    send(&mut upstream, json!({"type": "session.updated"})).await;
    assert_eq!(
        next_json(&mut client).await,
        json!({"type": "session.started"})
    );
    assert_eq!(
        next_json(&mut client).await,
        json!({"type": "status", "status": "listening"})
    );
    (client, upstream, update)
}

#[tokio::test]
async fn voice_assistant_transcription_prompt_requires_explicit_configuration() {
    for (hint, expected) in [
        (None, None),
        (Some("  "), None),
        (Some("  Server vocabulary  "), Some("Server vocabulary")),
    ] {
        let (realtime_url, _seen, mut upstreams) = mock_realtime().await;
        let mut env = vec![("OPENAI_API_KEY", "fixture-key")];
        if let Some(value) = hint {
            env.push(("JAIT_STT_PROMPT", value));
        }
        let gateway = Gateway::start_with_env(&realtime_url, &env);
        let http = reqwest::Client::new();
        let owner = register(&http, &gateway.base, "owner", None).await;
        let (_client, _upstream, update) =
            open_session(&gateway.base, &owner, &mut upstreams).await;
        let transcription = &update["session"]["audio"]["input"]["transcription"];
        assert_eq!(transcription["model"], "gpt-4o-transcribe");
        assert_eq!(
            transcription.get("prompt"),
            expected.map(Value::from).as_ref()
        );
    }
}

/// One owner's voice session is relayed both ways with the owner's own key and model,
/// a second account without a key is refused with 4002, and a bad token with 4001.
#[tokio::test]
async fn voice_assistant_relays_realtime_frames_with_the_owners_settings() {
    let (realtime_url, seen, mut upstreams) = mock_realtime().await;
    let gateway = Gateway::start(&realtime_url);
    let http = reqwest::Client::new();
    let owner = register(&http, &gateway.base, "owner", None).await;
    let invite = http
        .post(format!("{}/api/auth/invitations", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let other = register(
        &http,
        &gateway.base,
        "other",
        Some(invite["invitation"].clone()),
    )
    .await;
    let saved = http
        .patch(format!("{}/api/auth/settings", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({"api_keys": {
            "OPENAI_API_KEY": "owner-key",
            "OPENAI_REALTIME_MODEL": "owner-model",
            "OPENAI_REALTIME_VOICE": "cedar",
        }}))
        .send()
        .await
        .unwrap();
    assert_eq!(saved.status(), 200);

    // A forged token and an account without any OpenAI key never reach the provider.
    let mut forged = browser(&gateway.base, "not-a-token").await;
    let (frames, close) = closed(&mut forged).await;
    assert_eq!(
        frames,
        vec![json!({"type": "error", "message": "Unauthorized"})]
    );
    assert_eq!(close, Some((4001, "Unauthorized".into())));
    let mut keyless = browser(&gateway.base, &other).await;
    let (frames, close) = closed(&mut keyless).await;
    assert_eq!(
        frames,
        vec![
            json!({"type": "error", "message": "OpenAI API key not configured. Set it in Settings → API Keys."})
        ]
    );
    assert_eq!(close, Some((4002, "Not configured".into())));
    assert!(
        seen.lock().unwrap().is_empty(),
        "refused sockets dialed the provider"
    );

    let (mut client, mut upstream, update) =
        open_session(&gateway.base, &owner, &mut upstreams).await;
    assert_eq!(
        seen.lock().unwrap().as_slice(),
        [(
            "/v1/realtime?model=owner-model".to_owned(),
            "Bearer owner-key".to_owned()
        )]
    );
    let session = &update["session"];
    assert_eq!(session["type"], "realtime");
    assert_eq!(session["output_modalities"], json!(["audio"]));
    assert_eq!(session["audio"]["output"]["voice"], "cedar");
    assert_eq!(
        session["audio"]["input"]["format"],
        json!({"type": "audio/pcm", "rate": 24000})
    );
    assert_eq!(
        session["audio"]["input"]["turn_detection"]["type"],
        "semantic_vad"
    );
    assert_eq!(session["tools"][0]["name"], "stop_voice");
    let tools = session["tools"].as_array().unwrap();
    assert!(
        tools
            .iter()
            .any(|tool| tool["name"] == "get_workspace_context")
    );
    for name in [
        "list_sessions",
        "list_projects",
        "list_threads",
        "search_memory",
    ] {
        assert!(!tools.iter().any(|tool| tool["name"] == name), "{name}");
    }
    let instructions = session["instructions"].as_str().unwrap();
    assert!(instructions.contains("Only report an empty result after a successful search"));
    assert!(!instructions.contains("You have one function call"));
    assert!(
        instructions.contains("The user's name is owner."),
        "{instructions}"
    );
    assert!(
        instructions.contains("locale is \"de-AT\""),
        "{instructions}"
    );

    // Browser audio reaches the provider; the early commit above was dropped.
    send(&mut client, json!({"type": "audio", "data": "AAAA"})).await;
    assert_eq!(
        next_json(&mut upstream).await,
        json!({"type": "input_audio_buffer.append", "audio": "AAAA"})
    );
    send(&mut client, json!({"type": "commit"})).await;
    assert_eq!(
        next_json(&mut upstream).await,
        json!({"type": "input_audio_buffer.commit"})
    );

    // Provider audio and transcripts reach the browser.
    send(&mut upstream, json!({"type": "response.created"})).await;
    let pcm = "A".repeat(128); // 96 bytes of PCM16: 2 ms at 24 kHz.
    send(
        &mut upstream,
        json!({"type": "response.output_audio.delta", "delta": pcm, "item_id": "item_1", "content_index": 0}),
    )
    .await;
    assert_eq!(
        next_json(&mut client).await,
        json!({"type": "audio", "data": pcm, "itemId": "item_1", "contentIndex": 0})
    );
    assert_eq!(
        next_json(&mut client).await,
        json!({"type": "status", "status": "speaking"})
    );
    send(
        &mut upstream,
        json!({"type": "response.output_audio_transcript.delta", "delta": "Hal"}),
    )
    .await;
    let partial = next_json(&mut client).await;
    assert_eq!(partial["type"], "transcript");
    assert_eq!(partial["role"], "assistant");
    assert_eq!(partial["text"], "Hal");
    assert_eq!(partial["final"], false);
    send(
        &mut upstream,
        json!({"type": "response.output_audio_transcript.done", "transcript": "Hallo"}),
    )
    .await;
    let chat = next_json(&mut client).await;
    assert_eq!(chat["type"], "chat.session");
    assert!(chat["sessionId"].as_str().is_some());
    assert_eq!(
        next_json(&mut client).await,
        json!({"type": "transcript", "role": "assistant", "text": "Hallo", "final": true, "message": partial["message"]})
    );

    // Truncation is bounded by the audio actually relayed for that item.
    send(
        &mut client,
        json!({"type": "audio.truncate", "itemId": "item_1", "contentIndex": 0, "audioEndMs": 3}),
    )
    .await;
    send(
        &mut client,
        json!({"type": "audio.truncate", "itemId": "item_1", "contentIndex": 0, "audioEndMs": 2}),
    )
    .await;
    assert_eq!(
        next_json(&mut upstream).await,
        json!({"type": "conversation.item.truncate", "item_id": "item_1", "content_index": 0, "audio_end_ms": 2})
    );

    // A browser interrupt cancels the live response and silences its late audio.
    send(&mut client, json!({"type": "interrupt"})).await;
    assert_eq!(
        next_json(&mut upstream).await,
        json!({"type": "response.cancel"})
    );
    assert_eq!(
        next_json(&mut client).await,
        json!({"type": "audio.interrupt"})
    );
    assert_eq!(
        next_json(&mut client).await,
        json!({"type": "status", "status": "listening"})
    );
    send(
        &mut upstream,
        json!({"type": "response.output_audio.delta", "delta": "AAAA"}),
    )
    .await;
    send(&mut upstream, json!({"type": "response.output_audio.done"})).await;
    assert_eq!(next_json(&mut client).await, json!({"type": "audio.done"}));
    send(&mut upstream, json!({"type": "response.done"})).await;
    assert_eq!(
        next_json(&mut client).await,
        json!({"type": "status", "status": "listening"})
    );

    // User speech: the provider's VAD interrupts playback and the transcript is normalized.
    send(
        &mut upstream,
        json!({"type": "input_audio_buffer.speech_started"}),
    )
    .await;
    assert_eq!(
        next_json(&mut client).await,
        json!({"type": "audio.interrupt"})
    );
    assert_eq!(
        next_json(&mut client).await,
        json!({"type": "status", "status": "listening"})
    );
    send(
        &mut upstream,
        json!({"type": "input_audio_buffer.speech_stopped"}),
    )
    .await;
    send(
        &mut upstream,
        json!({"type": "conversation.item.input_audio_transcription.completed", "transcript": "hey jade"}),
    )
    .await;
    let speech = next_json(&mut client).await;
    assert_eq!(speech["type"], "transcript");
    assert_eq!(speech["role"], "user");
    assert_eq!(speech["text"], "hey Jait");
    assert_eq!(speech["final"], true);
    send(&mut upstream, json!({"type": "response.done"})).await;
    assert_eq!(
        next_json(&mut client).await,
        json!({"type": "status", "status": "listening"})
    );

    // Typed initial text starts one response; an announcement waits until it is done.
    send(
        &mut client,
        json!({"type": "initial_text", "text": "  wie spät ist es  "}),
    )
    .await;
    assert_eq!(
        next_json(&mut upstream).await,
        json!({"type": "conversation.item.create", "item": {"type": "message", "role": "user", "content": [{"type": "input_text", "text": "wie spät ist es"}]}})
    );
    assert_eq!(
        next_json(&mut upstream).await,
        json!({"type": "response.create"})
    );
    assert_eq!(
        next_json(&mut client).await,
        json!({"type": "status", "status": "thinking"})
    );
    send(
        &mut client,
        json!({"type": "announce", "text": "Build finished"}),
    )
    .await;
    // Observe the next browser frame upstream before completing the response.
    send(&mut client, json!({"type": "audio", "data": "AAA="})).await;
    assert_eq!(
        next_json(&mut upstream).await,
        json!({"type": "input_audio_buffer.append", "audio": "AAA="})
    );
    send(&mut upstream, json!({"type": "response.done"})).await;
    let announcement = next_json(&mut upstream).await;
    assert_eq!(
        announcement["item"]["content"][0]["text"],
        "System update. Speak this update to the user in one short sentence: Build finished"
    );
    assert_eq!(
        next_json(&mut upstream).await,
        json!({"type": "response.create"})
    );
    send(&mut upstream, json!({"type": "response.done"})).await;
    assert_eq!(
        next_json(&mut client).await,
        json!({"type": "status", "status": "listening"})
    );

    // Unknown tool names answer as unknown and the model continues.
    send(
        &mut upstream,
        json!({"type": "response.function_call_arguments.done", "call_id": "call_1", "name": "no_such_voice_tool", "arguments": "{\"query\":\"x\"}"}),
    )
    .await;
    assert_eq!(
        next_json(&mut client).await,
        json!({"type": "tool_call", "name": "no_such_voice_tool", "status": "running"})
    );
    assert_eq!(
        next_json(&mut client).await,
        json!({"type": "status", "status": "thinking"})
    );
    assert_eq!(
        next_json(&mut client).await,
        json!({"type": "tool_call", "name": "no_such_voice_tool", "status": "completed", "result": "Unknown tool: no_such_voice_tool"})
    );
    assert_eq!(
        next_json(&mut upstream).await,
        json!({"type": "conversation.item.create", "item": {"type": "function_call_output", "call_id": "call_1", "output": "Unknown tool: no_such_voice_tool"}})
    );
    assert_eq!(
        next_json(&mut upstream).await,
        json!({"type": "response.create"})
    );

    // stop_voice ends the session on both sockets.
    send(
        &mut upstream,
        json!({"type": "response.function_call_arguments.done", "call_id": "call_2", "name": "stop_voice", "arguments": "{}"}),
    )
    .await;
    let (frames, close) = closed(&mut client).await;
    assert_eq!(
        frames,
        vec![
            json!({"type": "tool_call", "name": "stop_voice", "status": "running"}),
            json!({"type": "status", "status": "thinking"}),
            json!({"type": "tool_call", "name": "stop_voice", "status": "completed", "result": "Ending session."}),
            json!({"type": "status", "status": "disconnected"}),
        ]
    );
    assert_eq!(close, Some((1000, "Voice stopped by assistant".into())));
    let (_, upstream_close) = closed(&mut upstream).await;
    assert_eq!(
        upstream_close.map(|c| c.0),
        Some(u16::from(CloseCode::Normal))
    );
}

/// The browser's stop clears the provider buffer and closes both sockets the way the
/// Node relay does once the provider socket closes.
#[tokio::test]
async fn voice_assistant_stop_closes_the_provider_and_browser() {
    let (realtime_url, _seen, mut upstreams) = mock_realtime().await;
    let gateway = Gateway::start(&realtime_url);
    let http = reqwest::Client::new();
    let owner = register(&http, &gateway.base, "owner", None).await;
    let saved = http
        .patch(format!("{}/api/auth/settings", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({"api_keys": {"OPENAI_API_KEY": "owner-key"}}))
        .send()
        .await
        .unwrap();
    assert_eq!(saved.status(), 200);
    let (mut client, mut upstream, _) = open_session(&gateway.base, &owner, &mut upstreams).await;
    send(&mut client, json!({"type": "stop"})).await;
    let (frames, close) = closed(&mut upstream).await;
    assert_eq!(frames, vec![json!({"type": "input_audio_buffer.clear"})]);
    assert_eq!(close.map(|c| c.0), Some(1000));
    let (frames, close) = closed(&mut client).await;
    assert_eq!(
        frames,
        vec![json!({"type": "error", "message": "OpenAI session ended"})]
    );
    assert_eq!(close, Some((1000, "OpenAI disconnected".into())));

    // The provider closing on its own ends the browser session the same way.
    let (mut client, upstream, _) = open_session(&gateway.base, &owner, &mut upstreams).await;
    drop(upstream);
    let (frames, close) = closed(&mut client).await;
    assert_eq!(
        frames,
        vec![json!({"type": "error", "message": "OpenAI session ended"})]
    );
    assert_eq!(close, Some((1000, "OpenAI disconnected".into())));
}

#[tokio::test]
async fn voice_assistant_wake_idle_prompts_once_when_silent() {
    let (realtime_url, _seen, mut upstreams) = mock_realtime().await;
    let gateway = Gateway::start(&realtime_url);
    let http = reqwest::Client::new();
    let owner = register(&http, &gateway.base, "owner", None).await;
    let saved = http
        .patch(format!("{}/api/auth/settings", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({"api_keys": {"OPENAI_API_KEY": "owner-key"}}))
        .send()
        .await
        .unwrap();
    assert_eq!(saved.status(), 200);
    let (mut client, mut upstream, _) = open_session(&gateway.base, &owner, &mut upstreams).await;

    // Duplicate wake_idle frames produce only a single prompt upstream.
    send(&mut client, json!({"type": "wake_idle"})).await;
    send(&mut client, json!({"type": "wake_idle"})).await;
    let prompt = next_json(&mut upstream).await;
    assert_eq!(prompt["type"], "response.create");
    assert_eq!(prompt["response"]["tool_choice"], "none");
    assert!(
        prompt["response"]["instructions"]
            .as_str()
            .unwrap_or("")
            .contains("Yes?")
    );
    assert_eq!(
        next_json(&mut client).await,
        json!({"type": "status", "status": "thinking"})
    );

    // Follow-up frame confirms no duplicate response.create was queued.
    send(&mut client, json!({"type": "commit"})).await;
    assert_eq!(
        next_json(&mut upstream).await,
        json!({"type": "input_audio_buffer.commit"})
    );
}

#[tokio::test]
async fn voice_assistant_persists_ordered_transcripts_for_the_owner() {
    let (realtime_url, _, mut upstreams) = mock_realtime().await;
    let gateway = Gateway::start(&realtime_url);
    let http = reqwest::Client::new();
    let owner = register(&http, &gateway.base, "owner", None).await;
    let invite: Value = http
        .post(format!("{}/api/auth/invitations", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let other = register(
        &http,
        &gateway.base,
        "other",
        Some(invite["invitation"].clone()),
    )
    .await;
    http.patch(format!("{}/api/auth/settings", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({"api_keys":{"OPENAI_API_KEY":"owner-key"}}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();

    let ws_base = gateway.base.replace("http://", "ws://");
    let mut owner_events = tokio_tungstenite::connect_async(format!("{ws_base}/ws?token={owner}"))
        .await
        .unwrap()
        .0;
    let mut other_events = tokio_tungstenite::connect_async(format!("{ws_base}/ws?token={other}"))
        .await
        .unwrap()
        .0;
    for events in [&mut owner_events, &mut other_events] {
        let welcome = next_json(events).await;
        assert_eq!(welcome["type"], "session.created");
        assert_eq!(welcome["payload"]["authenticated"], true);
    }

    let (mut client, mut upstream, _) = open_session(&gateway.base, &owner, &mut upstreams).await;
    send(&mut client, json!({"type":"chat.open"})).await;
    let opened = next_json(&mut client).await;
    assert_eq!(opened["type"], "chat.session");
    let id = opened["sessionId"].as_str().unwrap();
    send(&mut client, json!({"type":"chat.open"})).await;
    assert_eq!(next_json(&mut client).await, opened);
    let created = next_json(&mut owner_events).await;
    assert_eq!(created["type"], "chat.created");
    assert_eq!(created["payload"]["transcriptUpdated"], false);
    let session = &created["payload"]["session"];
    assert_eq!(session["id"], id);
    assert_eq!(session["name"], "GPT Live");
    assert_eq!(session["projectId"], Value::Null);
    assert_eq!(session["sharedWithProject"], false);
    assert_eq!(
        serde_json::from_str::<Value>(session["metadata"].as_str().unwrap()).unwrap(),
        json!({"source":"gpt-live"})
    );
    assert_eq!(created["sessionId"], id);

    send(
        &mut client,
        json!({"type":"initial_text", "text":"  Hallo  "}),
    )
    .await;
    assert_eq!(
        next_json(&mut upstream).await["item"]["content"][0]["text"],
        "Hallo"
    );
    assert_eq!(next_json(&mut upstream).await["type"], "response.create");
    assert_eq!(next_json(&mut client).await["status"], "thinking");
    let opening_message = next_json(&mut owner_events).await;
    assert_eq!(opening_message["type"], "chat.updated");
    assert_eq!(opening_message["sessionId"], id);
    assert_eq!(opening_message["payload"]["transcriptUpdated"], true);

    send(
        &mut upstream,
        json!({"type":"input_audio_buffer.committed", "item_id":"speech"}),
    )
    .await;
    send(&mut upstream, json!({"type":"conversation.item.input_audio_transcription.delta", "item_id":"speech", "delta":"hey"})).await;
    let question_draft = next_json(&mut client).await;
    assert_eq!(question_draft["role"], "user");
    assert_eq!(question_draft["text"], "hey");
    assert_eq!(question_draft["final"], false);
    send(
        &mut upstream,
        json!({"type":"response.output_audio_transcript.delta", "item_id":"answer", "delta":"Hi"}),
    )
    .await;
    let answer_draft = next_json(&mut client).await;
    assert_eq!(answer_draft["role"], "assistant");
    assert_eq!(answer_draft["text"], "Hi");
    assert_eq!(answer_draft["final"], false);
    for kind in [
        "response.output_audio_transcript.done",
        "response.audio_transcript.done",
    ] {
        send(
            &mut upstream,
            json!({"type":kind, "item_id":"answer", "transcript":"Hi!"}),
        )
        .await;
    }
    assert_eq!(
        next_json(&mut client).await,
        json!({"type":"transcript", "role":"assistant", "text":"Hi!", "final":true, "message":answer_draft["message"]})
    );
    let answer = next_json(&mut owner_events).await;
    assert_eq!(answer["type"], "chat.updated");
    assert_eq!(answer["sessionId"], id);
    assert_eq!(answer["payload"]["transcriptUpdated"], true);
    send(&mut upstream, json!({"type":"conversation.item.input_audio_transcription.completed", "item_id":"speech", "transcript":"hey jade"})).await;
    assert_eq!(
        next_json(&mut client).await,
        json!({"type":"transcript", "role":"user", "text":"hey Jait", "final":true, "message":question_draft["message"]})
    );
    let speech = next_json(&mut owner_events).await;
    assert_eq!(speech["type"], "chat.updated");
    assert_eq!(speech["sessionId"], id);
    assert!(speech["timestamp"].as_str().unwrap() > answer["timestamp"].as_str().unwrap());

    send(&mut upstream, json!({"type":"response.output_audio_transcript.delta", "item_id":"interrupted", "delta":"Inter"})).await;
    let interrupted = next_json(&mut client).await;
    send(
        &mut upstream,
        json!({"type":"input_audio_buffer.speech_started"}),
    )
    .await;
    assert_eq!(next_json(&mut client).await["type"], "audio.interrupt");
    assert_eq!(next_json(&mut client).await["status"], "listening");
    send(&mut upstream, json!({"type":"response.output_audio_transcript.done", "item_id":"interrupted", "transcript":"Interrupted"})).await;
    assert_eq!(
        next_json(&mut client).await,
        json!({
            "type":"transcript", "role":"assistant", "text":"", "final":true, "message":interrupted["message"],
        })
    );

    let messages_url = format!("{}/api/sessions/{id}/messages", gateway.base);
    let persisted: Value = http
        .get(&messages_url)
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let messages = persisted["messages"].as_array().unwrap();
    assert_eq!(
        messages
            .iter()
            .map(|message| (
                message["role"].as_str().unwrap(),
                message["content"].as_str().unwrap()
            ))
            .collect::<Vec<_>>(),
        [
            ("user", "Hallo"),
            ("user", "hey Jait"),
            ("assistant", "Hi!")
        ]
    );
    assert_eq!(messages[0]["authorUserId"], session["userId"]);
    assert_eq!(messages[1]["authorUserId"], session["userId"]);
    assert_eq!(messages[2]["authorUserId"], Value::Null);
    assert_eq!(messages[1]["historyRowId"], question_draft["message"]["id"]);
    assert_eq!(
        messages[1]["createdAt"],
        question_draft["message"]["createdAt"]
    );
    assert_eq!(messages[2]["historyRowId"], answer_draft["message"]["id"]);
    assert_eq!(
        messages[2]["createdAt"],
        answer_draft["message"]["createdAt"]
    );
    assert_eq!(
        http.get(&messages_url)
            .bearer_auth(&other)
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    let project: Value = http
        .post(format!("{}/api/projects", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({"title":"Project"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let moved: Value = http
        .post(format!("{}/api/sessions/{id}/move", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({"projectId":project["id"]}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(moved["moved"], true);
    send(&mut upstream, json!({"type":"conversation.item.input_audio_transcription.completed", "item_id":"after-move", "transcript":"Still live"})).await;
    assert_eq!(next_json(&mut client).await["text"], "");
    let moved_messages: Value = http
        .get(&messages_url)
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(moved_messages["messages"].as_array().unwrap().len(), 3);
    for events in [&mut owner_events, &mut other_events] {
        let unexpected = tokio::time::timeout(Duration::from_millis(350), async {
            loop {
                let event = next_json(events).await;
                if event["payload"]["transcriptUpdated"] == true {
                    return event;
                }
            }
        })
        .await;
        assert!(
            unexpected.is_err(),
            "unexpected transcript event: {unexpected:?}"
        );
    }
}

#[tokio::test]
async fn voice_assistant_scopes_workspace_context_and_navigation_to_the_calling_browser() {
    let (realtime_url, _, mut upstreams) = mock_realtime().await;
    let gateway = Gateway::start(&realtime_url);
    let http = reqwest::Client::builder().timeout(WAIT).build().unwrap();
    let owner = register(&http, &gateway.base, "owner", None).await;
    let post = |path: &str, token: &str, body: Value| {
        http.post(format!("{}{path}", gateway.base))
            .bearer_auth(token)
            .json(&body)
            .send()
    };
    let invite: Value = post("/api/auth/invitations", &owner, json!({}))
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let other = register(
        &http,
        &gateway.base,
        "other",
        Some(invite["invitation"].clone()),
    )
    .await;
    http.patch(format!("{}/api/auth/settings", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({"api_keys":{"OPENAI_API_KEY":"owner-key"}}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();

    let project: Value = post(
        "/api/projects",
        &owner,
        json!({"title":"Owner project","rootPath":gateway.directory,"nodeId":"gateway"}),
    )
    .await
    .unwrap()
    .error_for_status()
    .unwrap()
    .json()
    .await
    .unwrap();
    let session: Value = post(
        "/api/sessions",
        &owner,
        json!({"name":"Owner chat","projectId":project["id"],"projectPath":gateway.directory}),
    )
    .await
    .unwrap()
    .error_for_status()
    .unwrap()
    .json()
    .await
    .unwrap();
    let other_project: Value = post(
        "/api/projects",
        &other,
        json!({"title":"Private project","rootPath":gateway.directory,"nodeId":"gateway"}),
    )
    .await
    .unwrap()
    .error_for_status()
    .unwrap()
    .json()
    .await
    .unwrap();
    let other_session: Value = post("/api/sessions", &other, json!({"name":"Private chat","projectId":other_project["id"],"projectPath":gateway.directory}))
        .await.unwrap().error_for_status().unwrap().json().await.unwrap();
    http.patch(format!(
        "{}/api/sessions/{}/state",
        gateway.base,
        session["id"].as_str().unwrap()
    ))
    .bearer_auth(&owner)
    .json(&json!({"chat.provider":"codex","chat.cliModels":{"codex":"test-model"}}))
    .send()
    .await
    .unwrap()
    .error_for_status()
    .unwrap();

    let (mut client, mut upstream, update) =
        open_session(&gateway.base, &owner, &mut upstreams).await;
    let tools = update["session"]["tools"].as_array().unwrap();
    assert!(
        tools
            .iter()
            .any(|tool| tool["name"] == "get_workspace_context")
    );
    assert!(
        tools
            .iter()
            .any(|tool| tool["name"] == "navigate_workspace")
    );
    let current_workspace =
        json!({"page":"chat","projectId":project["id"],"sessionId":session["id"]});
    let owned_context = json!({"page":"chat","title":"Chat",
        "project":{"id":project["id"],"title":"Owner project"},
        "chat":{"id":session["id"],"title":"Owner chat","providerId":"codex","model":"test-model"}})
    .to_string();
    let cannot_navigate = "This page cannot be opened in the calling client.";
    for (index, (context, name, arguments, navigation, result)) in [
        (None, "get_workspace_context", json!({}), None, "This client did not share its current Jait page.".to_owned()),
        (None, "navigate_workspace", json!({"page":"settings"}), None, cannot_navigate.to_owned()),
        (Some(current_workspace.clone()), "get_workspace_context", json!({}), None, owned_context.clone()),
        (Some(json!({"page":"https://example.test","projectId":null,"sessionId":null})), "get_workspace_context", json!({}), None, owned_context),
        (Some(json!({"page":"chat","projectId":other_project["id"],"sessionId":other_session["id"]})), "get_workspace_context", json!({}), None, json!({"page":"chat","title":"Chat","project":null,"chat":null}).to_string()),
        (Some(json!({"page":"agents","projectId":null,"sessionId":session["id"]})), "get_workspace_context", json!({}), None, json!({"page":"agents","title":"Agents","project":null,"chat":null}).to_string()),
        (None, "navigate_workspace", json!({"page":"https://example.test"}), None, cannot_navigate.to_owned()),
        (None, "navigate_workspace", json!({"page":"settings"}), Some("settings"), "Requested navigation to Settings.".to_owned()),
    ].into_iter().enumerate() {
        if let Some(context) = context {
            send(&mut client, json!({"type":"workspace.context","context":context})).await;
            // Fence the browser input before using it from the independent provider socket.
            send(&mut client, json!({"type":"audio","data":"AAA="})).await;
            assert_eq!(next_json(&mut upstream).await, json!({"type":"input_audio_buffer.append","audio":"AAA="}));
        }
        let call_id = format!("workspace-{index}");
        send(&mut upstream, json!({"type":"response.function_call_arguments.done","call_id":call_id,"name":name,"arguments":arguments.to_string()})).await;
        assert_eq!(next_json(&mut client).await, json!({"type":"tool_call","name":name,"status":"running"}));
        assert_eq!(next_json(&mut client).await, json!({"type":"status","status":"thinking"}));
        if let Some(page) = navigation {
            assert_eq!(next_json(&mut client).await, json!({"type":"workspace.navigate","page":page}));
        }
        let completion = next_json(&mut client).await;
        assert_eq!(completion["type"], "tool_call");
        assert_eq!(completion["name"], name);
        assert_eq!(completion["status"], "completed");
        let actual_result = completion["result"].as_str().unwrap();
        if result.starts_with('{') {
            assert_eq!(serde_json::from_str::<Value>(actual_result).unwrap(), serde_json::from_str::<Value>(&result).unwrap());
        } else {
            assert_eq!(actual_result, result);
        }
        assert_eq!(next_json(&mut upstream).await, json!({"type":"conversation.item.create","item":{"type":"function_call_output","call_id":call_id,"output":actual_result}}));
        assert_eq!(next_json(&mut upstream).await, json!({"type":"response.create"}));
        send(&mut upstream, json!({"type":"response.done"})).await;
        assert_eq!(next_json(&mut client).await, json!({"type":"status","status":"listening"}));
    }
}

async fn mock_openai(answer: &'static str) -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/v1", listener.local_addr().unwrap());
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut chunk = [0u8; 4096];
                let header_end = loop {
                    let read = socket.read(&mut chunk).await.unwrap_or(0);
                    if read == 0 {
                        return;
                    }
                    buf.extend_from_slice(&chunk[..read]);
                    if let Some(position) = buf.windows(4).position(|window| window == b"\r\n\r\n")
                    {
                        break position + 4;
                    }
                };
                let head = String::from_utf8_lossy(&buf[..header_end]).to_string();
                let content_length = head
                    .lines()
                    .find_map(|line| {
                        line.to_ascii_lowercase()
                            .strip_prefix("content-length:")
                            .and_then(|value| value.trim().parse::<usize>().ok())
                    })
                    .unwrap_or(0);
                while buf.len() < header_end + content_length {
                    let read = socket.read(&mut chunk).await.unwrap_or(0);
                    if read == 0 {
                        break;
                    }
                    buf.extend_from_slice(&chunk[..read]);
                }
                let first = head.lines().next().unwrap_or("");
                let (status, body) = if first.starts_with("GET /v1/models ") {
                    (
                        "200 OK",
                        json!({
                            "object": "list",
                            "data": [{
                                "id": "mock-voice-model",
                                "object": "model",
                                "created": 0,
                                "owned_by": "test"
                            }]
                        })
                        .to_string(),
                    )
                } else if first.starts_with("POST /v1/chat/completions ") {
                    (
                        "200 OK",
                        json!({
                            "id": "chatcmpl-test",
                            "object": "chat.completion",
                            "created": 0,
                            "model": "mock-voice-model",
                            "choices": [{
                                "index": 0,
                                "message": {"role": "assistant", "content": answer},
                                "finish_reason": "stop"
                            }],
                            "usage": {"prompt_tokens": 1, "completion_tokens": 1, "total_tokens": 2}
                        })
                        .to_string(),
                    )
                } else {
                    ("404 Not Found", json!({"error": "not found"}).to_string())
                };
                let response = format!(
                    "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(response.as_bytes()).await;
            });
        }
    });
    base
}

#[tokio::test]
async fn ask_agent_about_request_starts_approved_thread_and_streams_mock_answer() {
    let (realtime_url, _, mut upstreams) = mock_realtime().await;
    let openai_base = mock_openai("42 from mock").await;
    let gateway = Gateway::start_with_env(
        &realtime_url,
        &[
            ("OPENAI_API_KEY", "owner-key"),
            ("OPENAI_BASE_URL", &openai_base),
        ],
    );
    let http = reqwest::Client::builder().timeout(WAIT).build().unwrap();
    let owner = register(&http, &gateway.base, "owner", None).await;
    http.patch(format!("{}/api/auth/settings", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({"api_keys":{"OPENAI_API_KEY":"owner-key"}}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let (mut client, mut upstream, _) = open_session(&gateway.base, &owner, &mut upstreams).await;
    send(
        &mut upstream,
        json!({
            "type": "response.function_call_arguments.done",
            "call_id": "delegate-1",
            "name": "ask_agent_about_request",
            "arguments": json!({
                "question": "Why is the sky blue?",
                "provider": "jait",
                "model": "mock-voice-model"
            })
            .to_string()
        }),
    )
    .await;
    assert_eq!(
        next_json(&mut client).await,
        json!({"type":"tool_call","name":"ask_agent_about_request","status":"running"})
    );
    assert_eq!(
        next_json(&mut client).await,
        json!({"type":"status","status":"thinking"})
    );

    let mut approved = false;
    for _ in 0..200 {
        let listed: Value = http
            .get(format!("{}/api/consent/pending", gateway.base))
            .bearer_auth(&owner)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        if let Some(request) = listed["requests"]
            .as_array()
            .and_then(|requests| {
                requests
                    .iter()
                    .find(|request| request["toolName"] == "ask_agent_about_request")
            })
            .cloned()
        {
            assert_eq!(request["preview"]["providerId"], "jait");
            assert_eq!(request["preview"]["model"], "mock-voice-model");
            assert_eq!(request["preview"]["question"], "Why is the sky blue?");
            let id = request["id"].as_str().unwrap();
            let decided = http
                .post(format!("{}/api/consent/{id}/approve", gateway.base))
                .bearer_auth(&owner)
                .json(&json!({}))
                .send()
                .await
                .unwrap();
            assert_eq!(decided.status(), 200);
            approved = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(approved, "timed out waiting for delegation consent request");

    let completion = next_json(&mut client).await;
    assert_eq!(completion["type"], "tool_call");
    assert_eq!(completion["name"], "ask_agent_about_request");
    assert_eq!(completion["status"], "completed");
    assert_eq!(completion["result"], "42 from mock");
    assert_eq!(
        next_json(&mut upstream).await,
        json!({
            "type": "conversation.item.create",
            "item": {
                "type": "function_call_output",
                "call_id": "delegate-1",
                "output": "42 from mock"
            }
        })
    );
    assert_eq!(
        next_json(&mut upstream).await,
        json!({"type": "response.create"})
    );
    send(&mut upstream, json!({"type": "response.done"})).await;
    assert_eq!(
        next_json(&mut client).await,
        json!({"type": "status", "status": "listening"})
    );
}

const DELEGATED_ACP_AGENT: &str = r#"
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  case "$line" in
    *'"method":"initialize"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":1}}\n' "$id" ;;
    *'"method":"session/new"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"sessionId":"agent"}}\n' "$id" ;;
    *'"method":"session/prompt"'*)
      printf '%s\n' '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"agent","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Delegated provider reply"}}}}'
      printf '{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"end_turn"}}\n' "$id" ;;
    *)
      printf '{"jsonrpc":"2.0","id":%s,"result":{}}\n' "$id" ;;
  esac
done
"#;

#[tokio::test]
async fn ask_agent_about_request_executes_registered_acp_provider() {
    let (realtime_url, _, mut upstreams) = mock_realtime().await;
    let openai_base = mock_openai("42 from mock").await;
    let providers = json!([{
        "id": "fake-acp",
        "name": "Fake ACP",
        "command": "/bin/sh",
        "args": ["-c", DELEGATED_ACP_AGENT, "fake-acp"],
        "providerType": "fake-acp",
    }])
    .to_string();
    let gateway = Gateway::start_with_env(
        &realtime_url,
        &[
            ("OPENAI_API_KEY", "owner-key"),
            ("OPENAI_BASE_URL", &openai_base),
            ("JAIT_ACP_PROVIDERS", &providers),
        ],
    );
    let http = reqwest::Client::builder().timeout(WAIT).build().unwrap();
    let owner = register(&http, &gateway.base, "owner", None).await;
    http.patch(format!("{}/api/auth/settings", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({"api_keys":{"OPENAI_API_KEY":"owner-key"}}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let (mut client, mut upstream, _) = open_session(&gateway.base, &owner, &mut upstreams).await;
    send(
        &mut upstream,
        json!({
            "type": "response.function_call_arguments.done",
            "call_id": "delegate-acp-1",
            "name": "ask_agent_about_request",
            "arguments": json!({
                "question": "Why is the sky blue?",
                "provider": "fake-acp"
            })
            .to_string()
        }),
    )
    .await;
    assert_eq!(
        next_json(&mut client).await,
        json!({"type":"tool_call","name":"ask_agent_about_request","status":"running"})
    );
    assert_eq!(
        next_json(&mut client).await,
        json!({"type":"status","status":"thinking"})
    );

    let mut approved = false;
    for _ in 0..200 {
        let listed: Value = http
            .get(format!("{}/api/consent/pending", gateway.base))
            .bearer_auth(&owner)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        if let Some(request) = listed["requests"]
            .as_array()
            .and_then(|requests| {
                requests
                    .iter()
                    .find(|request| request["toolName"] == "ask_agent_about_request")
            })
            .cloned()
        {
            assert_eq!(request["preview"]["providerId"], "fake-acp");
            assert_eq!(request["preview"]["question"], "Why is the sky blue?");
            let id = request["id"].as_str().unwrap();
            let decided = http
                .post(format!("{}/api/consent/{id}/approve", gateway.base))
                .bearer_auth(&owner)
                .json(&json!({}))
                .send()
                .await
                .unwrap();
            assert_eq!(decided.status(), 200);
            approved = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(
        approved,
        "timed out waiting for provider delegation consent"
    );

    let completion = next_json(&mut client).await;
    assert_eq!(completion["type"], "tool_call");
    assert_eq!(completion["name"], "ask_agent_about_request");
    assert_eq!(completion["status"], "completed");
    assert_eq!(completion["result"], "Delegated provider reply");
    assert_eq!(
        next_json(&mut upstream).await,
        json!({
            "type": "conversation.item.create",
            "item": {
                "type": "function_call_output",
                "call_id": "delegate-acp-1",
                "output": "Delegated provider reply"
            }
        })
    );
    assert_eq!(
        next_json(&mut upstream).await,
        json!({"type": "response.create"})
    );
    send(&mut upstream, json!({"type": "response.done"})).await;
    assert_eq!(
        next_json(&mut client).await,
        json!({"type": "status", "status": "listening"})
    );
}
