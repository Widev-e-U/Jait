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
    use base64::{Engine, engine::general_purpose::STANDARD};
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
                                "segments": vec![json!({"start":0,"text":"word"}); 6001],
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
                            [9, 9, 9] | [10, 10, 10] => {
                                assert!(!headers.contains_key("x-jait-speaker-enroll"));
                                if audio[0] == 9 {
                                    assert!(!headers.contains_key("x-jait-speaker-reference"));
                                    assert!(!headers.contains_key("x-jait-speaker-model"));
                                } else {
                                    assert_eq!(headers["x-jait-speaker-model"], "a".repeat(64));
                                    let reference = STANDARD.decode(headers["x-jait-speaker-reference"].as_bytes()).unwrap();
                                    assert_eq!(reference.len(), 16 * 4);
                                    assert_eq!(&reference[..4], &1.0_f32.to_le_bytes());
                                    assert!(reference[4..].iter().all(|byte| *byte == 0));
                                }
                                Json(json!({"segments":[
                                    {"start":0,"text":"Recognized", "ownerMatch":true},
                                    {"start":1,"text":"Other", "ownerMatch":false,"speaker":"untrusted label"},
                                ]}))
                                .into_response()
                            }
                            _ => panic!("unexpected speech payload"),
                        }
                    }
                }
            }),
        )
        .route("/silence", post(|| async { Json(json!({"segments":[]})) }))
        .route("/speaker-candidates", post(|headers: HeaderMap, audio: Bytes| async move {
            assert_eq!(headers["x-jait-speaker-model"], "a".repeat(64));
            assert!(headers.contains_key("x-jait-speaker-reference"));
            assert!(!headers.contains_key("authorization"));
            assert_eq!(audio.as_ref(), [10, 10, 10]);
            let embedding = |axis| {
                let mut vector = [0;16];
                vector[axis] = 1;
                json!({"model":"a".repeat(64),"vector":vector})
            };
            let pcm = STANDARD.encode(vec![0;128_000]);
            Json(json!([
                {"start":1,"embeddings":[embedding(0),embedding(0)],"pcm":pcm},
                {"start":2,"embeddings":[embedding(1)],"pcm":pcm},
                {"start":3,"embeddings":[embedding(1),embedding(1)],"pcm":"AAAA"},
                {"start":4,"embeddings":[embedding(1),embedding(1)],"pcm":pcm},
                {"start":5,"embeddings":[embedding(1),embedding(1)],"pcm":pcm},
            ]))
        }))
        .route("/chat/completions", post(|| async {
            Json(json!({"choices":[{"message":{"content":"## Summary"},"finish_reason":"stop"}]}))
        }))
        .route(
            "/vault/Meetings/{file}",
            axum::routing::put(|headers: axum::http::HeaderMap| async move {
                assert_eq!(headers["authorization"], "Bearer fixture-token");
                axum::http::StatusCode::OK
            }),
        );
    let speech = tokio::spawn(async move { axum::serve(listener, stub).await.unwrap() });
    let (st, b) = call(
        M::PUT,
        "/api/meeting-recordings/settings".into(),
        owner.clone(),
        Some(json!({
            "parakeetUrl":format!("http://{address}"), "nemotronUrl":format!("http://{address}"),
            "nemotronModel":"nemotron", "obsidianUrl":format!("http://{address}"),
            "obsidianVault":"Fixture Vault", "obsidianToken":"fixture-token",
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

    let profiles = "/api/meeting-recordings/speaker-profiles";
    let collection = |value| {
        call(
            M::PUT,
            format!("{profiles}/collection"),
            owner.clone(),
            Some(value),
        )
    };
    assert_eq!(collection(json!({"enabled":true})).await.0, 409);
    assert_eq!(collection(json!({"enabled":true,"unknown":0})).await.0, 400);
    assert_eq!(
        call(M::GET, profiles.into(), owner.clone(), None).await,
        (200, json!([]))
    );

    let preview = |audio: &str, identify_speaker: Value| {
        call(
            M::POST,
            "/api/meeting-recordings/preview".into(),
            owner.clone(),
            Some(json!({"audio":audio,"mimeType":"audio/wav","identifySpeaker":identify_speaker})),
        )
    };
    let unidentified = json!([{"start":0,"text":"Recognized"},{"start":1,"text":"Other"}]);
    assert_eq!(
        preview("CQkJ", json!(true)).await,
        (200, unidentified.clone())
    );
    for audio in ["BgYG", "BwcH", "BgYH"] {
        assert_eq!(dictation(&owner, json!(true), audio).await.0, 200);
    }
    assert_eq!(setup().await.1["voiceProfileSamples"], 3);
    assert_eq!(preview("CQkJ", json!(false)).await, (200, unidentified));
    assert_eq!(preview("CQkJ", Value::Null).await.0, 400);
    assert_eq!(
        preview("CgoK", json!(true)).await,
        (
            200,
            json!([
                {"start":0,"text":"Recognized","speaker":"New enrollment"},
                {"start":1,"text":"Other"},
            ])
        ),
    );
    assert_eq!(
        collection(json!({"enabled":true})).await.1["learnMeetingVoices"],
        true
    );
    let jobs = "/api/meeting-recordings/jobs";
    let id = uuid::Uuid::new_v4();
    assert_eq!(
        call(
            M::POST,
            jobs.into(),
            owner.clone(),
            Some(json!({
                "id":id.to_string(), "startedAt":"2026-01-02T03:04:05.000Z",
                "totalBytes":3,"mimeType":"audio/wav",
            }))
        )
        .await
        .0,
        200
    );
    assert_eq!(
        call(
            M::PUT,
            format!("{jobs}/{id}/audio"),
            owner.clone(),
            Some(json!({
                "offset":0,"audio":"CgoK",
            }))
        )
        .await
        .0,
        200
    );
    assert_eq!(
        call(
            M::POST,
            format!("{jobs}/{id}/submit"),
            owner.clone(),
            Some(json!({
                "complete":false,"transcript":"Corrections",
            }))
        )
        .await
        .0,
        200
    );
    let review = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let (status, job) = call(M::GET, jobs.into(), owner.clone(), None).await;
            assert_eq!(status, 200, "{job}");
            assert_ne!(job["stage"], "failed", "{job}");
            if job["stage"] == "reviewing" {
                break job;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(
        review["transcript"],
        "[00:00:00] New enrollment: Recognized\n[00:00:01] Other\n\nLive edits and speaker assignments\nCorrections"
    );

    assert_eq!(
        call(M::GET, profiles.into(), owner.clone(), None).await,
        (200, json!([]))
    );
    assert_eq!(
        call(
            M::POST,
            format!("{jobs}/{id}/save"),
            owner.clone(),
            Some(json!({"transcript":"Corrections"}))
        )
        .await
        .0,
        200
    );
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let (status, job) = call(M::GET, jobs.into(), owner.clone(), None).await;
            assert_eq!(status, 200, "{job}");
            assert_ne!(job["stage"], "failed", "{job}");
            if job["stage"] == "complete" {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .unwrap();
    let (status, list) = call(M::GET, profiles.into(), owner.clone(), None).await;
    assert_eq!(status, 200);
    assert_eq!(list.as_array().unwrap().len(), 1, "{list}");
    let profile_id = list[0]["id"].as_str().unwrap();
    assert_eq!(
        list[0],
        json!({"id":profile_id,"name":null,"recordedAt":"2026-01-02T03:04:05.000Z","start":4})
    );
    let profile_path = format!("{profiles}/{profile_id}");
    let sample = || {
        client
            .get(url(&format!("{profile_path}/sample")))
            .bearer_auth(&owner)
            .send()
    };
    let wav = sample().await.unwrap();
    assert_eq!(wav.status(), 200);
    assert_eq!(wav.headers()["cache-control"], "no-store");
    assert_eq!(wav.headers()["content-type"], "audio/wav");
    let wav = wav.bytes().await.unwrap();
    assert_eq!(&wav[..4], b"RIFF");
    assert_eq!(&wav[36..44], b"data\x00\xf4\x01\x00");
    assert_eq!(wav.len(), 128_044);
    assert_eq!(
        call(
            M::PATCH,
            profile_path.clone(),
            owner.clone(),
            Some(json!({"name":" "}))
        )
        .await
        .0,
        400
    );
    assert_eq!(
        call(
            M::PATCH,
            profile_path.clone(),
            owner.clone(),
            Some(json!({"name":" Guest "}))
        )
        .await,
        (200, json!({"ok":true}))
    );
    assert_eq!(sample().await.unwrap().status(), 404);
    assert_eq!(
        call(M::GET, profiles.into(), owner.clone(), None).await.1[0]["name"],
        "Guest"
    );
    assert_eq!(
        call(M::DELETE, profile_path, owner.clone(), None).await,
        (200, json!({"ok":true}))
    );
    assert_eq!(
        call(M::GET, profiles.into(), owner.clone(), None).await,
        (200, json!([]))
    );
    assert_eq!(
        collection(json!({"enabled":false})).await.1["learnMeetingVoices"],
        false
    );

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

async fn reference_transcripts(fixture: &str, providers: &[&str]) -> Vec<String> {
    // The isolated image can execute Node but does not contain the source
    // checkout. The runner mounts a bundle of this same reference read-only.
    let mut command = if let Some(script) = std::env::var_os("JAIT_TEST_VOICE_REFERENCE") {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("voice-reference.mjs");
        assert_eq!(PathBuf::from(script), path);
        let mut command = tokio::process::Command::new("/usr/local/bin/node");
        command.arg(path);
        command
    } else {
        let mut command = tokio::process::Command::new("bun");
        command.args([
            "--no-env-file",
            "--no-install",
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/fixtures/voice-reference.ts"
            ),
        ]);
        command
    };
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let output = tokio::time::timeout(
        Duration::from_secs(10),
        command
            .current_dir(root)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("__JAIT_CLI", "1")
            .arg(fixture)
            .args(providers)
            .kill_on_drop(true)
            .output(),
    )
    .await
    .expect("TypeScript transcription fixture timed out")
    .expect("The TypeScript transcription comparison needs the configured runtime");
    assert!(
        output.status.success(),
        "TypeScript transcription fixture failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).expect("TypeScript fixture must return transcripts")
}

#[tokio::test]
async fn whisper_transcribes_raw_and_prompted_audio_through_the_binary() {
    use axum::{Router, body::Bytes, http::HeaderMap, response::IntoResponse, routing::post};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let whisper_url = format!("http://{}", listener.local_addr().unwrap());
    let upstream = Router::new().route(
        "/transcribe",
        post(|headers: HeaderMap, audio: Bytes| async move {
            let content_type = headers["content-type"].to_str().unwrap();
            if content_type == "audio/wav" {
                assert_eq!(audio.as_ref(), b"raw audio");
                return axum::Json(json!({"text":"raw transcript"})).into_response();
            }
            assert!(content_type.starts_with("multipart/form-data; boundary="));
            let body = std::str::from_utf8(&audio).unwrap();
            assert!(body.contains("name=\"audio\"; filename=\"audio.wav\""));
            if body.contains("\r\n\r\ndefault audio\r\n") {
                assert!(body.contains(&format!(
                    "name=\"prompt\"\r\n\r\n{}\r\n",
                    jait_gateway::app_config::DEFAULT_STT_PROMPT
                )));
                return axum::Json(json!({"text":"default transcript"})).into_response();
            }
            assert!(body.contains("\r\n\r\nprompted audio\r\n"));
            assert!(body.contains("name=\"prompt\"\r\n\r\nJait\r\n"));
            axum::Json(json!({"text":"prompted transcript"})).into_response()
        }),
    );
    let upstream = tokio::spawn(async move { axum::serve(listener, upstream).await.unwrap() });
    let reference = reference_transcripts(
        &whisper_url,
        &["whisper-default", "whisper-raw", "whisper-prompted"],
    )
    .await;
    assert_eq!(
        reference,
        [
            "default transcript",
            "raw transcript",
            "prompted transcript"
        ]
    );
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    for explicit_blank in [false, true] {
        let mut env = vec![("WHISPER_URL", whisper_url.as_str())];
        if explicit_blank {
            env.push(("JAIT_STT_PROMPT", ""));
        }
        let gateway = Gateway::start_with_env(env);
        let registration = client
            .post(format!("{}/api/auth/register", gateway.base))
            .json(&json!({"username":"owner","password":"owner-pass-123"}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        let token = registration["access_token"].as_str().unwrap();
        let transcribe = |audio: &str| {
            client
                .post(format!("{}/api/voice/transcribe-audio", gateway.base))
                .bearer_auth(token)
                .json(&json!({"provider":"whisper","audioBase64":audio}))
                .send()
        };
        let (audio, text) = if explicit_blank {
            ("cmF3IGF1ZGlv", &reference[1])
        } else {
            ("ZGVmYXVsdCBhdWRpbw==", &reference[0])
        };
        let response = transcribe(audio).await.unwrap();
        assert_eq!(response.status(), 200);
        assert_eq!(
            response.json::<Value>().await.unwrap(),
            json!({"text":text})
        );

        // The account hint overrides the default even when the operator disabled it.
        client
            .patch(format!("{}/api/auth/settings", gateway.base))
            .bearer_auth(token)
            .json(&json!({"api_keys":{"STT_PROMPT":"  Jait  "}}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
        let response = transcribe("cHJvbXB0ZWQgYXVkaW8=").await.unwrap();
        assert_eq!(response.status(), 200);
        assert_eq!(
            response.json::<Value>().await.unwrap(),
            json!({"text":reference[2]})
        );
    }
    upstream.abort();
}

#[tokio::test]
async fn gpt_and_elevenlabs_transcribe_configured_audio_through_the_binary() {
    use axum::{
        Router,
        body::Bytes,
        http::{HeaderMap, StatusCode},
        response::IntoResponse,
        routing::post,
    };

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let fixture = format!("http://{}", listener.local_addr().unwrap());
    let upstream = Router::new()
        .route(
            "/v1/audio/transcriptions",
            post(|headers: HeaderMap, body: Bytes| async move {
                assert_eq!(headers["authorization"], "Bearer gpt-key");
                assert!(
                    headers["content-type"]
                        .to_str()
                        .unwrap()
                        .starts_with("multipart/form-data; boundary=")
                );
                let body = std::str::from_utf8(&body).unwrap();
                assert!(body.contains("name=\"file\"; filename=\"audio.wav\""));
                assert!(body.contains("\r\n\r\nhi\r\n"));
                assert!(body.contains("name=\"model\"\r\n\r\ngpt-4o-mini-transcribe\r\n"));
                assert!(body.contains("name=\"prompt\"\r\n\r\nJait\r\n"));
                axum::Json(json!({"text":"gpt transcript"})).into_response()
            }),
        )
        .route(
            "/v1/speech-to-text",
            post(|headers: HeaderMap, body: Bytes| async move {
                assert_eq!(headers["xi-api-key"], "el-key");
                assert!(
                    headers["content-type"]
                        .to_str()
                        .unwrap()
                        .starts_with("multipart/form-data; boundary=")
                );
                let body = std::str::from_utf8(&body).unwrap();
                assert!(body.contains("name=\"file\"; filename=\"audio.wav\""));
                assert!(body.contains("\r\n\r\nhi\r\n"));
                assert!(body.contains("name=\"model_id\"\r\n\r\nscribe_v2\r\n"));
                assert!(
                    body.contains("name=\"language_code\"\r\n\r\nde\r\n"),
                    "elevenlabs body: {body}"
                );
                assert!(!body.contains("name=\"prompt\""));
                (
                    StatusCode::OK,
                    axum::Json(json!({"text":"elevenlabs transcript"})),
                )
                    .into_response()
            }),
        );
    let upstream = tokio::spawn(async move { axum::serve(listener, upstream).await.unwrap() });
    let openai_base = format!("{fixture}/v1/");
    let elevenlabs_url = format!("{fixture}/v1/speech-to-text/");
    let gateway = Gateway::start_with_env([
        ("OPENAI_API_KEY", "gpt-key"),
        ("OPENAI_BASE_URL", openai_base.as_str()),
        ("ELEVENLABS_API_KEY", "el-key"),
        ("ELEVENLABS_STT_URL", elevenlabs_url.as_str()),
        ("ELEVENLABS_LANGUAGE_CODE", "de"),
        ("JAIT_STT_PROMPT", "  Jait  "),
    ]);
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let registration = client
        .post(format!("{}/api/auth/register", gateway.base))
        .json(&json!({"username":"owner","password":"owner-pass-123"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let token = registration["access_token"].as_str().unwrap();
    let providers = ["gpt", "elevenlabs"];
    let reference = reference_transcripts(&fixture, &providers).await;
    assert_eq!(reference, ["gpt transcript", "elevenlabs transcript"]);
    for (provider, expected) in providers.into_iter().zip(reference) {
        let response = client
            .post(format!("{}/api/voice/transcribe-audio", gateway.base))
            .bearer_auth(token)
            .json(&json!({"provider":provider,"audioBase64":"aGk="}))
            .send()
            .await
            .unwrap();
        let status = response.status();
        let body = response.text().await.unwrap();
        assert_eq!(status, 200, "provider {provider}: {body}");
        assert_eq!(
            serde_json::from_str::<Value>(&body).unwrap(),
            json!({"text":expected})
        );
    }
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

#[tokio::test]
async fn wake_review_honors_account_settings_and_rate_limit_through_binary() {
    use axum::{Json, Router, http::StatusCode, routing::post};
    use std::sync::{Arc, Mutex};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let reviews = Arc::new(Mutex::new(Vec::new()));
    let stub_reviews = reviews.clone();
    let stub = Router::new().route(
        "/chat/completions",
        post(move |Json(request): Json<Value>| {
            let stub_reviews = stub_reviews.clone();
            async move {
                let unavailable = request["model"] == "unavailable";
                stub_reviews.lock().unwrap().push(request);
                if unavailable {
                    return (StatusCode::SERVICE_UNAVAILABLE, Json(json!({})));
                }
                let answer =
                    json!({"address": {"type": "choice", "choice": "yes", "confidence": 0.85}});
                (
                    StatusCode::OK,
                    Json(json!({"choices": [{"message": {"content": answer.to_string()}}]})),
                )
            }
        }),
    );
    let server = tokio::spawn(async move { axum::serve(listener, stub).await.unwrap() });
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let register = |body: Value| {
        let pending = client
            .post(format!("{}/api/auth/register", gateway.base))
            .json(&body)
            .send();
        async move {
            let registered = pending
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .json::<Value>()
                .await
                .unwrap();
            registered["access_token"].as_str().unwrap().to_owned()
        }
    };
    let token = register(json!({"username":"owner", "password":"owner-pass-123"})).await;
    let wake_url = format!("{}/api/voice/wake-candidate", gateway.base);
    for (media_type, body, status, code) in [
        (
            "application/json",
            "{".to_owned(),
            400,
            "FST_ERR_CTP_INVALID_JSON_BODY",
        ),
        (
            "application/json",
            json!({"transcript": "a".repeat(4096)}).to_string(),
            413,
            "FST_ERR_CTP_BODY_TOO_LARGE",
        ),
        (
            "application/octet-stream",
            "{}".to_owned(),
            415,
            "FST_ERR_CTP_INVALID_MEDIA_TYPE",
        ),
    ] {
        let response = client
            .post(&wake_url)
            .bearer_auth(&token)
            .header(reqwest::header::CONTENT_TYPE, media_type)
            .body(body)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), status);
        assert_eq!(response.json::<Value>().await.unwrap()["code"], code);
    }
    let settings = |token: &str, model: &str, disabled_tools: Value| {
        client
            .patch(format!("{}/api/auth/settings", gateway.base))
            .bearer_auth(token)
            .json(&json!({
                "api_keys": {
                    "SYSTEM_ONE_BASE_URL": format!("http://{address}"),
                    "SYSTEM_ONE_MODEL": model,
                },
                "disabled_tools": disabled_tools,
            }))
            .send()
    };
    let reviewed = |token: &str, transcript: &str| {
        let pending = client
            .post(&wake_url)
            .bearer_auth(token)
            .json(&json!({"transcript": transcript}))
            .send();
        async move {
            pending
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .json::<Value>()
                .await
                .unwrap()
        }
    };

    assert_eq!(
        settings(&token, "reviewer", json!(["decision.evaluate"]))
            .await
            .unwrap()
            .status(),
        200
    );
    assert_eq!(reviewed(&token, "Hey Jay").await, json!({"activate":false}));
    assert!(reviews.lock().unwrap().is_empty());

    assert_eq!(
        settings(&token, "reviewer", json!([]))
            .await
            .unwrap()
            .status(),
        200
    );
    let boundary = format!("Hey Jay {}", "🦀".repeat(496));
    assert_eq!(boundary.encode_utf16().count(), 1000);
    assert_eq!(
        reviewed(&token, &format!("{boundary}.")).await,
        json!({"activate":false})
    );
    assert!(reviews.lock().unwrap().is_empty());
    assert_eq!(
        reviewed(&token, &format!(" \u{feff}{boundary}\t")).await,
        json!({"activate":true})
    );
    assert_eq!(
        reviewed(&token, "Hey Jay, are you there?").await,
        json!({"activate":false})
    );
    assert_eq!(reviews.lock().unwrap().len(), 1);

    // A separate account exercises the provider failure without waiting for the cooldown.
    let invitation = client
        .post(format!("{}/api/auth/invitations", gateway.base))
        .bearer_auth(&token)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let other = register(json!({
        "username": "other",
        "password": "other-pass-123",
        "invitation": invitation["invitation"],
    }))
    .await;
    assert_eq!(
        settings(&other, "unavailable", json!([]))
            .await
            .unwrap()
            .status(),
        200
    );
    let failed_transcript = "Hey Jay, can you help?";
    assert_eq!(
        reviewed(&other, failed_transcript).await,
        json!({"activate":false})
    );

    let reviews = reviews.lock().unwrap();
    assert_eq!(reviews.len(), 2);
    for (request, (model, transcript)) in reviews.iter().zip([
        ("reviewer", boundary.as_str()),
        ("unavailable", failed_transcript),
    ]) {
        assert_eq!(request["model"], model);
        let state = json!({"transcript": transcript}).to_string();
        let content = request["messages"][1]["content"].as_str().unwrap();
        assert!(content.starts_with(&state));
    }
    server.abort();
}
