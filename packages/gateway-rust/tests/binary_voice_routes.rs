//! Voice routes through the production binary.
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::mpsc,
    time::Duration,
};

struct Gateway {
    child: Child,
    directory: PathBuf,
    base: String,
}

impl Gateway {
    fn start() -> Self {
        Self::start_with_env([])
    }

    fn start_with_env<'a>(env: impl IntoIterator<Item = (&'a str, &'a str)>) -> Self {
        let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/binary-voice-routes-tests")
            .join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir_all(&directory).unwrap();
        let directory = directory.canonicalize().unwrap();
        std::fs::write(directory.join("notes.txt"), "binary-policy-marker").unwrap();
        let mut child = Command::new(env!("CARGO_BIN_EXE_jait-gateway"))
            .env_clear()
            .env("HOME", &directory)
            .env("JAIT_RUST_APPLICATION", "1")
            .env("JAIT_RUST_PORT", "0")
            .env("JAIT_RUST_PROJECT_ROOT", &directory)
            .env("JAIT_RUST_DB", directory.join("gateway.sqlite"))
            .env("JWT_SECRET", "isolated-repos-secret")
            .envs(env)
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
        assert!(address.starts_with("127.0.0.1:"));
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
#[tokio::test]
async fn voice_routes_through_the_binary() {
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let url = |path: &str| format!("{}{path}", gateway.base);
    let register = |name: &'static str, invitation: Option<Value>| {
        let client = client.clone();
        let target = url("/api/auth/register");
        async move {
            let mut body = json!({"username":name, "password":"owner-pass-123"});
            if let Some(invitation) = invitation {
                body["invitation"] = invitation;
            }
            let response = client.post(target).json(&body).send().await.unwrap();
            assert_eq!(response.status(), 200);
            response.json::<Value>().await.unwrap()["access_token"]
                .as_str()
                .unwrap()
                .to_owned()
        }
    };
    let owner = register("owner", None).await;
    for path in ["/api/voice/state/s1", "/api/voice-assistant/status"] {
        let forbidden = client
            .get(url(path))
            .header(reqwest::header::ORIGIN, "https://untrusted.example")
            .header(reqwest::header::COOKIE, format!("jait_token={owner}"))
            .send()
            .await
            .unwrap();
        assert_eq!(forbidden.status(), 403, "{path}");
    }
    let invite = client
        .post(url("/api/auth/invitations"))
        .bearer_auth(&owner)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let other = register("other", Some(invite["invitation"].clone())).await;
    let call = |method: reqwest::Method, path: String, token: String, body: Option<Value>| {
        let client = client.clone();
        let target = url(&path);
        async move {
            let mut request = client.request(method, target).bearer_auth(token);
            if let Some(body) = body {
                request = request.json(&body);
            }
            let response = request.send().await.unwrap();
            let status = response.status().as_u16();
            let text = response.text().await.unwrap();
            (
                status,
                serde_json::from_str::<Value>(&text).unwrap_or(Value::String(text)),
            )
        }
    };
    use reqwest::Method as M;

    // Authenticated owner paths; the Node server authenticates these globally.
    let (st, _) = call(
        M::POST,
        "/api/voice/wake-candidate".into(),
        String::new(),
        Some(json!({"transcript":"hey"})),
    )
    .await;
    assert_eq!(st, 401);
    let (st, b) = call(
        M::POST,
        "/api/voice/wake-candidate".into(),
        owner.clone(),
        Some(json!({"transcript":"hey jait"})),
    )
    .await;
    assert!(st == 200 && b["activate"] == false, "{b}");
    let (st, b) = call(
        M::POST,
        "/api/voice/wake-candidate".into(),
        owner.clone(),
        Some(json!({})),
    )
    .await;
    assert!(st == 200 && b["activate"] == false, "{b}");

    let (st, b) = call(M::GET, "/api/voice/state/s1".into(), owner.clone(), None).await;
    assert!(
        st == 200 && b["state"]["sessionId"] == "s1" && b["state"]["wakeWordEnabled"] == true,
        "{b}"
    );
    let (st, b) = call(
        M::PATCH,
        "/api/voice/state/s1".into(),
        owner.clone(),
        Some(json!({"wakeWordEnabled":false,"talkModeEnabled":true,"listening":"nope"})),
    )
    .await;
    assert!(
        st == 200
            && b["state"]["wakeWordEnabled"] == false
            && b["state"]["talkModeEnabled"] == true
            && b["state"]["listening"] == false,
        "{b}"
    );
    let (_, b) = call(M::GET, "/api/voice/state/s1".into(), owner.clone(), None).await;
    assert_eq!(b["state"]["wakeWordEnabled"], false, "{b}");

    let (st, b) = call(
        M::POST,
        "/api/voice/speak".into(),
        owner.clone(),
        Some(json!({})),
    )
    .await;
    assert!(st == 400 && b["error"] == "VALIDATION_ERROR", "{b}");
    let (st, b) = call(
        M::POST,
        "/api/voice/transcribe".into(),
        owner.clone(),
        Some(json!({})),
    )
    .await;
    assert!(st == 400 && b["error"] == "VALIDATION_ERROR", "{b}");
    for (provider, error, details) in [
        (
            None,
            "NOT_CONFIGURED",
            "WHISPER_URL must be set in Settings → Voice or environment (default: http://localhost:8178)",
        ),
        (
            Some("gpt"),
            "NOT_CONFIGURED",
            "OPENAI_API_KEY must be set in Settings → API keys or environment",
        ),
        (
            Some("elevenlabs"),
            "NOT_CONFIGURED",
            "ELEVENLABS_API_KEY must be set in Settings → Voice or environment",
        ),
        (
            Some("wyoming"),
            "NOT_CONFIGURED",
            "HA_URL and HA_TOKEN must be set in Settings → API keys",
        ),
        (
            Some("unknown"),
            "VALIDATION_ERROR",
            "Unsupported STT provider",
        ),
    ] {
        let mut request = json!({"audioBase64":"AAAA"});
        if let Some(provider) = provider {
            request["provider"] = json!(provider);
        }
        let (st, body) = call(
            M::POST,
            "/api/voice/transcribe-audio".into(),
            owner.clone(),
            Some(request),
        )
        .await;
        assert_eq!((st, body), (400, json!({"error":error,"details":details})));
    }
    let (st, b) = call(
        M::GET,
        "/api/voice-assistant/status".into(),
        owner.clone(),
        None,
    )
    .await;
    assert!(
        st == 200
            && b["available"] == false
            && b["model"] == "gpt-realtime-2.1-mini"
            && b["voice"] == "marin",
        "{b}"
    );
    use axum::{Json, Router, body::Bytes, http::HeaderMap, response::IntoResponse, routing::post};
    use std::sync::Arc;
    use tokio::sync::Notify;

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (arrived, release) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
    let stub = Router::new()
        .route(
            "/transcribe",
            post({
                let (arrived, release) = (arrived.clone(), release.clone());
                move |headers: HeaderMap, audio: Bytes| {
                    let (arrived, release) = (arrived.clone(), release.clone());
                    async move {
                        assert_eq!(headers["content-type"], "audio/wav");
                        assert!(!headers.contains_key("authorization"));
                        match audio.as_ref() {
                            [0, 0, 0] => {
                                arrived.notify_one();
                                release.notified().await;
                                Json(json!({"segments":[
                                    {"start":0,"text":" Call  Sam "},
                                    {"start":1,"text":"  "},
                                    {"start":2,"text":"today"},
                                ]}))
                                .into_response()
                            }
                            [1, 1, 1] => axum::http::StatusCode::BAD_GATEWAY.into_response(),
                            [2, 2, 2] => {
                                axum::response::Redirect::temporary("/silence").into_response()
                            }
                            [3, 3, 3] => Json(json!({"segments":[]})).into_response(),
                            [4, 4, 4] => Json(json!({
                                "segments": vec![json!({"start":0,"text":"word"}); 4001],
                            }))
                            .into_response(),
                            [byte @ 5..=8, _, _] => {
                                assert_eq!(headers["x-jait-speaker-enroll"], "1");
                                assert!(!headers.contains_key("x-jait-speaker-reference"));
                                if *byte == 5 {
                                    arrived.notify_one();
                                    release.notified().await;
                                }
                                let mut vector = [0.0; 16];
                                vector[usize::from(*byte == 8)] = 2.0;
                                Json(json!({
                                    "segments": [{"start":0,"text":"Sample"}],
                                    "embedding":{"model":"a".repeat(64),"vector":vector},
                                }))
                                .into_response()
                            }
                            _ => panic!("unexpected dictation payload"),
                        }
                    }
                }
            }),
        )
        .route("/silence", post(|| async { Json(json!({"segments":[]})) }));
    let speech = tokio::spawn(async move { axum::serve(listener, stub).await.unwrap() });
    let (st, b) = call(
        M::PUT,
        "/api/meeting-recordings/settings".into(),
        owner.clone(),
        Some(json!({
            "parakeetUrl":format!("http://{address}"), "nemotronUrl":"", "nemotronModel":"nemotron",
            "obsidianUrl":"", "obsidianVault":"",
        })),
    )
    .await;
    assert_eq!(st, 200, "{b}");

    let dictation = |token: &str, flag: Value, audio: &str| {
        call(
            M::POST,
            "/api/voice/transcribe-audio".into(),
            token.to_owned(),
            Some(json!({
                "chatDictation":flag,"audioBase64":audio,"provider":"whisper",
            })),
        )
    };
    for (token, flag) in [
        (&other, json!(true)),
        (&owner, json!("true")),
        (&owner, json!(false)),
    ] {
        let (st, b) = dictation(token, flag, "AAAA").await;
        assert_eq!(st, 400, "{b}");
        assert_eq!(b["error"], "NOT_CONFIGURED");
    }
    let (st, b) = dictation(&owner, json!(true), "AA!A").await;
    assert_eq!(st, 400, "{b}");
    assert_eq!(
        b["details"],
        "Parakeet dictation requires valid audio up to five minutes long"
    );

    let first = tokio::spawn(dictation(&owner, json!(true), "AAAA"));
    tokio::time::timeout(Duration::from_secs(10), arrived.notified())
        .await
        .unwrap();
    let (st, b) = dictation(&owner, json!(true), "AwMD").await;
    assert_eq!(st, 429, "{b}");
    assert_eq!(b["error"], "TRANSCRIPTION_BUSY");
    release.notify_one();
    assert_eq!(
        first.await.unwrap(),
        (200, json!({"text":"Call Sam today"}))
    );
    for audio in ["AQEB", "AgIC", "BAQE"] {
        let (st, b) = dictation(&owner, json!(true), audio).await;
        assert_eq!(st, 502, "{b}");
        assert_eq!(b["details"], "Parakeet could not transcribe this dictation");
    }
    assert_eq!(
        dictation(&owner, json!(true), "AwMD").await,
        (200, json!({"text":""}))
    );
    let settings = "/api/meeting-recordings/settings";
    let profile = |label: &str| {
        call(
            M::PATCH,
            settings.into(),
            owner.clone(),
            Some(json!({"dictationVoiceLabel":label})),
        )
    };
    let setup = || call(M::GET, settings.into(), owner.clone(), None);
    assert_eq!(profile("Owner").await.0, 200);
    for (audio, samples) in [("BgYG", 1), ("BgYG", 1), ("BwcH", 2), ("CAgI", 2)] {
        assert_eq!(
            dictation(&owner, json!(true), audio).await,
            (200, json!({"text":"Sample"}))
        );
        assert_eq!(setup().await.1["voiceProfileSamples"], samples);
    }
    assert_eq!(profile("Renamed").await.1["voiceProfileSamples"], 2);
    let in_flight = tokio::spawn(dictation(&owner, json!(true), "BQUF"));
    tokio::time::timeout(Duration::from_secs(10), arrived.notified())
        .await
        .unwrap();
    assert_eq!(profile("").await.0, 200);
    assert_eq!(profile("New enrollment").await.0, 200);
    release.notify_one();
    assert_eq!(in_flight.await.unwrap(), (200, json!({"text":"Sample"})));
    let (_, current) = setup().await;
    assert_eq!(current["dictationVoiceLabel"], "New enrollment");
    assert_eq!(current["voiceProfileSamples"], 0);
    assert!(current.get("voiceProfile").is_none());

    let whisper_url = format!("http://{address}");
    let (st, body) = call(
        M::PATCH,
        "/api/auth/settings".into(),
        owner.clone(),
        Some(json!({"api_keys":{"WHISPER_URL":whisper_url}})),
    )
    .await;
    assert_eq!(st, 200, "{body}");
    assert_eq!(body["api_keys"]["WHISPER_URL"], whisper_url);
    assert_eq!(
        dictation(&owner, json!(false), "AAAA").await,
        (
            501,
            json!({
                "error":"NOT_CONFIGURED",
                "details":"Voice audio transcription not available",
            })
        )
    );
    speech.abort();
}

#[tokio::test]
async fn wyoming_requires_matching_operator_destination_and_credential() {
    use axum::{Json, Router, body::Bytes, http::HeaderMap, response::IntoResponse, routing::post};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let ha_url = format!("http://{}/", listener.local_addr().unwrap());
    let upstream = Router::new().route(
        "/api/stt/stt.configured",
        post(|headers: HeaderMap, audio: Bytes| async move {
            assert_eq!(headers["authorization"], "Bearer fixture-ha-token");
            assert_eq!(headers["content-type"], "audio/wav");
            assert_eq!(
                headers["x-speech-content"],
                "language=de, format=wav, codec=pcm, bit_rate=16, sample_rate=16000, channel=1"
            );
            match audio.as_ref() {
                [0, 0, 0] => {
                    Json(json!({"result":"success","text":"fixture transcript"})).into_response()
                }
                [1, 1, 1] => axum::http::StatusCode::SERVICE_UNAVAILABLE.into_response(),
                _ => panic!("unexpected Wyoming upload"),
            }
        }),
    );
    let upstream = tokio::spawn(async move { axum::serve(listener, upstream).await.unwrap() });
    let gateway = Gateway::start_with_env([
        ("HA_URL", ha_url.as_str()),
        ("HA_TOKEN", "fixture-ha-token"),
        ("HA_STT_ENTITY", "stt.configured"),
    ]);
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let response = client
        .post(format!("{}/api/auth/register", gateway.base))
        .json(&json!({"username":"owner","password":"owner-pass-123"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let registration = response.json::<Value>().await.unwrap();
    let token = registration["access_token"].as_str().unwrap();
    let transcribe = |audio: &str| {
        client
            .post(format!("{}/api/voice/transcribe-audio", gateway.base))
            .bearer_auth(token)
            .json(&json!({"provider":"wyoming","audioBase64":audio}))
            .send()
    };
    assert_eq!(transcribe("AAAA").await.unwrap().status(), 400);
    let save_settings = |ha_token: &str, entity: &str| {
        client
            .patch(format!("{}/api/auth/settings", gateway.base))
            .bearer_auth(token)
            .json(&json!({"api_keys":{"HA_URL":ha_url,"HA_TOKEN":ha_token,"HA_STT_ENTITY":entity}}))
            .send()
    };
    for (ha_token, entity, detail) in [
        (
            "other-token",
            "stt.configured",
            "STT credential differs from configured authority",
        ),
        (
            "fixture-ha-token",
            "stt.other",
            "STT endpoint has no destination grant",
        ),
    ] {
        assert_eq!(save_settings(ha_token, entity).await.unwrap().status(), 200);
        let response = transcribe("AAAA").await.unwrap();
        assert_eq!(response.status(), 502);
        assert_eq!(
            response.json::<Value>().await.unwrap(),
            json!({
                "error":"TRANSCRIPTION_FAILED", "details":detail,
            })
        );
    }
    assert_eq!(
        save_settings("fixture-ha-token", "stt.configured")
            .await
            .unwrap()
            .status(),
        200
    );
    let response = transcribe("AAAA").await.unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(
        response.json::<Value>().await.unwrap(),
        json!({"text":"fixture transcript"})
    );
    let response = transcribe("AQEB").await.unwrap();
    assert_eq!(response.status(), 502);
    assert_eq!(
        response.json::<Value>().await.unwrap(),
        json!({
            "error":"TRANSCRIPTION_FAILED", "details":"No text returned from Wyoming STT",
        })
    );
    upstream.abort();
}

#[tokio::test]
async fn voice_endpoints_require_authentication_through_binary() {
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    for (method, path) in [
        (reqwest::Method::GET, "/api/voice-assistant/status"),
        (reqwest::Method::GET, "/api/voice/state/example"),
        (reqwest::Method::PATCH, "/api/voice/state/example"),
        (reqwest::Method::POST, "/api/voice/speak"),
        (reqwest::Method::POST, "/api/voice/transcribe"),
        (reqwest::Method::POST, "/api/voice/transcribe-audio"),
        (reqwest::Method::POST, "/api/voice/wake-candidate"),
    ] {
        let response = client
            .request(method.clone(), format!("{}{path}", gateway.base))
            .json(&json!({}))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 401, "{method} {path}");
    }
}
