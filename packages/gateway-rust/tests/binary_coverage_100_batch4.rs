//! Composed gateway black-box coverage for Batch 4 (final 26 entries -> 100%):
//! - Messenger HTTP (17 routes): GET/POST/DELETE `/api/messenger`,
//!   GET/POST `/api/messenger/bridge-status`, GET/PUT `/api/messenger/presence`,
//!   GET/POST/DELETE `/api/messenger/bridge-reauth/teams`,
//!   DELETE `/api/messenger/bridge-accounts/teams`,
//!   GET `/api/messenger/search`, POST `/api/messenger/keys`,
//!   POST `/api/messenger/notification-avatar`, POST `/api/messenger/notification-image`,
//!   POST `/api/messenger/media`, POST `/api/messenger/command`
//! - Messenger WS (3): `messenger.register`, `messenger.result`, `messenger.request`
//! - Microsoft Teams HTTP + service: `POST /api/messages`, `teamsWebhookListener`
//! - WhatsApp service: `whatsappConnection`
//! - Messenger/Teams background services: `messengerConnection`, `messengerPresence`,
//!   `teamsReauthFlowPoll`

use axum::{
    Router,
    extract::Path as AxumPath,
    response::IntoResponse,
    routing::{get, post, put},
};
use base64::Engine as _;
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::{
    net::TcpListener,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, connect_async,
    tungstenite::{Message, client::IntoClientRequest, http::HeaderValue},
};

fn reserve_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn scratch_dir(prefix: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../.jait/artifacts/disposable")
        .join(format!("{prefix}-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    dir.canonicalize().unwrap()
}

struct Gateway {
    child: Child,
    base: String,
    port: u16,
    directory: PathBuf,
}

impl Gateway {
    async fn spawn(prefix: &str, extra_env: &[(&str, String)]) -> Self {
        Self::spawn_in(scratch_dir(prefix), extra_env).await
    }

    async fn spawn_in(directory: PathBuf, extra_env: &[(&str, String)]) -> Self {
        let state_dir = directory.join(".jait");
        std::fs::create_dir_all(&state_dir).unwrap();
        let db_path = state_dir.join("gateway.sqlite");
        let port = reserve_port();
        let base = format!("http://127.0.0.1:{port}");

        let base_path = std::env::var_os("PATH").unwrap_or_default();
        let binary = std::env::var_os("SMOKE_GATEWAY_BIN")
            .unwrap_or_else(|| env!("CARGO_BIN_EXE_jait-gateway").into());
        let mut cmd = Command::new(binary);
        cmd.env_clear()
            .env("HOME", &directory)
            .env("PATH", base_path)
            .env("JAIT_STATE_DIR", &state_dir)
            .env("JAIT_RUST_APPLICATION", "1")
            .env("JAIT_RUST_PORT", port.to_string())
            .env("JWT_SECRET", "coverage-100-batch4-secret-012345678")
            .env("JAIT_RUST_DB", &db_path)
            .env("JAIT_RUST_PROJECT_ROOT", &directory)
            .stdout(Stdio::null())
            .stderr(Stdio::inherit());
        for (k, v) in extra_env {
            cmd.env(k, v);
        }
        let mut gateway = Self {
            child: cmd.spawn().expect("spawn jait-gateway"),
            base,
            port,
            directory,
        };

        let client = reqwest::Client::builder()
            .timeout(Duration::from_millis(500))
            .build()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(15);
        while Instant::now() < deadline {
            if let Some(status) = gateway.child.try_wait().unwrap() {
                panic!("jait-gateway exited early with {status}");
            }
            if client
                .get(format!("{}/health", gateway.base))
                .send()
                .await
                .is_ok_and(|r| r.status().is_success())
            {
                return gateway;
            }
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
        panic!("jait-gateway did not become healthy");
    }
}

impl Drop for Gateway {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}

async fn register_two_users(client: &reqwest::Client, base: &str) -> (String, String) {
    let owner: Value = client
        .post(format!("{base}/api/auth/register"))
        .json(&json!({
            "username": "owner",
            "password": "owner-password-1234",
            "displayName": "Owner"
        }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let owner_token = owner["access_token"].as_str().unwrap().to_owned();

    let invite: Value = client
        .post(format!("{base}/api/auth/invitations"))
        .bearer_auth(&owner_token)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let invite_code = invite["invitation"].as_str().unwrap();

    let other: Value = client
        .post(format!("{base}/api/auth/register"))
        .json(&json!({
            "username": "other",
            "password": "other-password-1234",
            "displayName": "Other",
            "invitation": invite_code
        }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let other_token = other["access_token"].as_str().unwrap().to_owned();
    (owner_token, other_token)
}

fn artwork_fixture(format: image::ImageFormat, width: u32, height: u32) -> Vec<u8> {
    let image = image::RgbImage::from_pixel(width, height, image::Rgb([120, 35, 40]));
    let mut buffer = std::io::Cursor::new(Vec::new());
    image::DynamicImage::from(image)
        .write_to(&mut buffer, format)
        .unwrap();
    buffer.into_inner()
}

fn encrypt_matrix_artwork(plain: &[u8]) -> (Vec<u8>, Value) {
    use aws_lc_rs::cipher::{AES_256, EncryptingKey, UnboundCipherKey};
    use base64::engine::general_purpose::{STANDARD_NO_PAD, URL_SAFE_NO_PAD};
    use sha2::{Digest, Sha256};

    let key = [0x77; 32];
    let mut encrypted = plain.to_vec();
    let context = EncryptingKey::ctr(UnboundCipherKey::new(&AES_256, &key).unwrap())
        .unwrap()
        .encrypt(&mut encrypted)
        .unwrap();
    let iv: &[u8] = (&context).try_into().unwrap();
    let file = json!({
        "url": "mxc://local/img1",
        "v": "v2",
        "key": { "kty": "oct", "alg": "A256CTR", "k": URL_SAFE_NO_PAD.encode(key) },
        "iv": STANDARD_NO_PAD.encode(iv),
        "hashes": { "sha256": STANDARD_NO_PAD.encode(Sha256::digest(&encrypted)) },
    });
    (encrypted, file)
}

async fn assert_notification_jpeg(
    response: reqwest::Response,
    dimensions: (u32, u32),
) -> image::DynamicImage {
    assert_eq!(response.status(), 200);
    assert_eq!(response.headers()["content-type"], "image/jpeg");
    assert_eq!(response.headers()["cache-control"], "no-store");
    let bytes = response.bytes().await.unwrap();
    assert!(bytes.len() <= 256 * 1024);
    let image = image::load_from_memory_with_format(&bytes, image::ImageFormat::Jpeg).unwrap();
    assert_eq!((image.width(), image.height()), dimensions);
    image
}

#[path = "support/messenger_backup.rs"]
mod messenger_backup;

#[tokio::test]
async fn messenger_http_sync_presence_media_keys_and_commands_through_the_binary() {
    let reactions = Arc::new(AtomicUsize::new(0));
    let reaction_calls = reactions.clone();
    let redaction_calls = reactions.clone();
    let attachment_uploads = Arc::new(AtomicUsize::new(0));
    let upload_fixture = attachment_uploads.clone();
    let upload_before_send = attachment_uploads.clone();
    let sync_calls = Arc::new(AtomicUsize::new(0));
    let create_room_calls = Arc::new(AtomicUsize::new(0));
    let create_room_fixture = create_room_calls.clone();
    let show_created_room = Arc::new(AtomicBool::new(false));
    let created_room_fixture = show_created_room.clone();
    let unrelated_sends = Arc::new(AtomicUsize::new(0));
    let unrelated_sends_fixture = unrelated_sends.clone();
    let read_marker_posts = Arc::new(AtomicUsize::new(0));
    let read_marker_fixture = read_marker_posts.clone();
    let projection_read_posts = Arc::new(AtomicUsize::new(0));
    let projection_read_fixture = projection_read_posts.clone();
    let marked_unread_writes = Arc::new(AtomicUsize::new(0));
    let marked_unread_fixture = marked_unread_writes.clone();
    let mark_remotely = Arc::new(AtomicBool::new(false));
    let remote_mark_fixture = mark_remotely.clone();
    let hidden_writes = Arc::new(AtomicUsize::new(0));
    let hidden_writes_fixture = hidden_writes.clone();
    let hide_remotely = Arc::new(AtomicBool::new(false));
    let hide_remotely_fixture = hide_remotely.clone();
    let history_calls = Arc::new(AtomicUsize::new(0));
    let history_fixture = history_calls.clone();
    let presence_calls = Arc::new(AtomicUsize::new(0));
    let peer_presence_calls = Arc::new(AtomicUsize::new(0));
    let peer_presence_fixture = peer_presence_calls.clone();
    let pause_peer_presence = Arc::new(tokio::sync::Notify::new());
    let pause_peer_presence_fixture = pause_peer_presence.clone();
    let sync_phase = Arc::new(AtomicUsize::new(0));
    let sync_phase_fixture = sync_phase.clone();
    let publish_typing = Arc::new(AtomicBool::new(false));
    let typing_fixture = publish_typing.clone();
    let release_restart_sync = Arc::new(tokio::sync::Notify::new());
    let release_restart_fixture = release_restart_sync.clone();
    let engineering_joined = Arc::new(AtomicBool::new(true));
    let sync_engineering_joined = engineering_joined.clone();
    let leave_engineering = engineering_joined.clone();
    let membership_requests = Arc::new(std::sync::Mutex::new(Vec::new()));
    let join_requests = membership_requests.clone();
    let teams_joins = Arc::new(std::sync::Mutex::new(Vec::new()));
    let teams_join_fixture = teams_joins.clone();
    let room_membership_requests = membership_requests.clone();
    let unread_projection_phase = Arc::new(AtomicUsize::new(0));
    let unread_projection_fixture = unread_projection_phase.clone();
    let unread_clock = chrono::Utc::now().timestamp_millis();
    let teams_profiles = Arc::new(AtomicUsize::new(0));
    let teams_profile_fixture = teams_profiles.clone();
    let blue_avatar = Arc::new({
        let mut buffer = std::io::Cursor::new(Vec::new());
        image::RgbImage::from_pixel(100, 100, image::Rgb([30, 45, 205]))
            .write_to(&mut buffer, image::ImageFormat::Png)
            .unwrap();
        buffer.into_inner()
    });
    let avatar_requests = Arc::new(AtomicUsize::new(0));
    let stale_avatar = Arc::new(AtomicBool::new(false));
    let member_requests = avatar_requests.clone();
    let profile_requests = avatar_requests.clone();
    let stale_avatar_fixture = stale_avatar.clone();
    let malformed_image = Arc::new(AtomicBool::new(false));
    let malformed_image_fixture = malformed_image.clone();
    let artwork = Arc::new([
        artwork_fixture(image::ImageFormat::Png, 300, 150),
        artwork_fixture(image::ImageFormat::WebP, 96, 48),
        artwork_fixture(image::ImageFormat::Tiff, 64, 32),
        artwork_fixture(image::ImageFormat::Jpeg, 900, 600),
    ]);
    let (encrypted_image, encryption_file) = encrypt_matrix_artwork(&artwork[3]);
    let sync_encryption_file = encryption_file.clone();
    let encrypted_fixture = Arc::new(encrypted_image);
    let artwork_fixture = artwork.clone();
    let send_started = Arc::new(tokio::sync::Notify::new());
    let release_send = Arc::new(tokio::sync::Notify::new());
    let send_started_fixture = send_started.clone();
    let release_send_fixture = release_send.clone();
    let edit_redaction = Arc::new(AtomicUsize::new(0));
    let edit_redaction_fixture = edit_redaction.clone();
    let logout_calls = Arc::new(AtomicUsize::new(0));
    let new_message = Arc::new(AtomicBool::new(false));
    let delay_sync = Arc::new(AtomicBool::new(false));
    let sync_delayed = Arc::new(tokio::sync::Notify::new());
    let release_sync = Arc::new(tokio::sync::Notify::new());
    let sync_c = sync_calls.clone();
    let message_fixture = new_message.clone();
    let delay_fixture = delay_sync.clone();
    let delayed_fixture = sync_delayed.clone();
    let release_fixture = release_sync.clone();
    let pres_c = presence_calls.clone();
    let log_c = logout_calls.clone();

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let hs_port = listener.local_addr().unwrap().port();
    let homeserver = format!("http://127.0.0.1:{hs_port}");

    let (backup, backup_routes, recoverable) = messenger_backup::Backup::fixture();
    let app = Router::new()
        .merge(backup_routes)
        .route(
            "/_matrix/client/v3/login",
            post(|| async {
                axum::Json(json!({
                    "access_token": "syt_mock_matrix_token",
                    "user_id": "@alice:local",
                    "device_id": "DEV1"
                }))
            }),
        )
        .route(
            "/_matrix/client/v3/sync",
            get(move || {
                let c = sync_c.clone();
                let recoverable = recoverable.clone();
                let encryption_file = sync_encryption_file.clone();
                let phase = sync_phase_fixture.load(Ordering::SeqCst);
                let edit_redaction = edit_redaction_fixture.load(Ordering::SeqCst);
                let typing_fixture = typing_fixture.clone();
                let release_restart_fixture = release_restart_fixture.clone();
                let joined = sync_engineering_joined.load(Ordering::SeqCst);
                let unread_phase = unread_projection_fixture.load(Ordering::SeqCst);
                let show_created_room = created_room_fixture.load(Ordering::SeqCst);
                let mark_remotely = remote_mark_fixture.load(Ordering::SeqCst);
                let hide_remotely = hide_remotely_fixture.load(Ordering::SeqCst);
                let message_fixture = message_fixture.clone();
                let delay_fixture = delay_fixture.clone();
                let delayed_fixture = delayed_fixture.clone();
                let release_fixture = release_fixture.clone();
                async move {
                    let n = c.fetch_add(1, Ordering::SeqCst);
                    if phase == 10 {
                        return axum::http::StatusCode::SERVICE_UNAVAILABLE.into_response();
                    }
                    if phase == 11 {
                        release_restart_fixture.notified().await;
                        return axum::Json(json!({"next_batch":"after-restart"})).into_response();
                    }
                    let event_id = if delay_fixture.swap(false, Ordering::SeqCst) {
                        delayed_fixture.notify_one();
                        release_fixture.notified().await;
                        "$stale-sync"
                    } else if message_fixture.swap(false, Ordering::SeqCst) {
                        "$new-sync"
                    } else {
                        "$ev1"
                    };
                    let mut response = json!({
                        "next_batch": format!("batch-{n}"),
                        "rooms": {
                            "join": {
                                "!room1:local": {
                                    "state": {
                                        "events": [
                                            { "type": "m.room.name", "state_key": "", "content": { "name": "Engineering" } },
                                            { "type": "m.room.avatar", "state_key": "", "content": { "url": "mxc://local/room-avatar" } }
                                        ]
                                    },
                                    "timeline": {
                                        "prev_batch": "older&first",
                                        "events": [
                                            {
                                                "event_id": event_id,
                                                "type": "m.room.message",
                                                "sender": "@bob:local",
                                                "origin_server_ts": 1700000001000i64,
                                                "content": {
                                                    "msgtype": "m.image",
                                                    "body": "Hello matrix deploy photo",
                                                    "file": encryption_file,
                                                    "info": { "mimetype": "image/jpeg" },
                                                    "avatar_url": "mxc://local/avatar1"
                                                }
                                            },
                                            {
                                                "event_id": "$unsupported-image",
                                                "type": "m.room.message",
                                                "sender": "@bob:local",
                                                "origin_server_ts": 1700000000000i64,
                                                "content": {
                                                    "msgtype": "m.image",
                                                    "url": "mxc://local/room-avatar",
                                                    "info": { "mimetype": "image/tiff" }
                                                }
                                            }
                                        ]
                                    }
                                }
                            }
                        }
                    });
                    let timeline = response["rooms"]["join"]["!room1:local"]["timeline"]["events"]
                        .as_array_mut().unwrap();
                    for index in 0..52 {
                        timeline.push(json!({
                            "event_id": format!("$search-{index}"),
                            "type": "m.room.message", "sender": "@bob:local",
                            "origin_server_ts": 5000 + index,
                            "content": { "msgtype": "m.text", "body": "CAFÉ timeline" }
                        }));
                    }
                    timeline.push(json!({
                        "event_id": "$search-state", "type": "m.room.topic", "sender": "@bob:local",
                        "origin_server_ts": 6000, "content": { "body": "CAFÉ timeline" }
                    }));
                    for (id, sender, timestamp, body) in [
                        ("$latest-edit", "@bob:local", 3000, "Latest replacement"),
                        ("$older-edit", "@bob:local", 2000, "Older replacement"),
                        ("$foreign-edit", "@mallory:local", 4000, "Foreign replacement"),
                    ] {
                        timeline.push(json!({
                            "event_id": id, "type": "m.room.message", "sender": sender,
                            "origin_server_ts": timestamp,
                            "content": {
                                "msgtype": "m.text", "body": format!("* {body}"),
                                "m.new_content": {
                                    "msgtype": "m.text", "body": body,
                                    "format": "org.matrix.custom.html",
                                    "formatted_body": format!("<a href=\"https://example.test/\">{body}</a>")
                                },
                                "m.relates_to": { "rel_type": "m.replace", "event_id": "$bob-text" },
                            },
                        }));
                    }
                    timeline.push(json!({
                        "event_id": "$replacement-reply", "type": "m.room.message",
                        "sender": "@alice:local", "origin_server_ts": 4610,
                        "content": {
                            "msgtype": "m.text", "body": "Reply to the edit event",
                            "m.relates_to": { "m.in_reply_to": { "event_id": "$latest-edit" } }
                        },
                    }));
                    timeline.push(json!({
                        "event_id": "$thread-reply", "type": "m.room.message",
                        "sender": "@bob:local", "origin_server_ts": 900,
                        "content": {
                            "msgtype": "m.text", "body": "Thread-only reply",
                            "m.relates_to": {
                                "rel_type": "m.thread", "event_id": "$unloaded-root",
                                "is_falling_back": true,
                                "m.in_reply_to": { "event_id": "$bob-text" }
                            }
                        },
                    }));
                    timeline.push(json!({
                        "event_id": "$explicit-reply", "type": "m.room.message",
                        "sender": "@carol:local", "origin_server_ts": 910,
                        "content": {
                            "msgtype": "m.text", "body": "Explicit quoted reply",
                            "m.relates_to": { "m.in_reply_to": { "event_id": "$bob-text" } }
                        },
                    }));
                    timeline.push(json!({
                        "event_id": "$bob-text", "type": "m.room.message", "sender": "@bob:local",
                        "origin_server_ts": 1000,
                        "content": { "msgtype": "m.text", "body": "Original text" },
                    }));
                    if phase == 0 {
                        response["rooms"]["join"]["!attachment-preview:local"] = json!({
                            "state": { "events": [{
                                "type": "m.room.member", "state_key": "@bob:local",
                                "content": {
                                    "membership": "join", "displayname": "Bob Example",
                                    "avatar_url": "mxc://local/member-avatar"
                                }
                            }] },
                            "timeline": { "events": [
                                {
                                    "event_id": "$before-preview", "type": "m.room.message",
                                    "sender": "@bob:local", "origin_server_ts": 1700000002000i64,
                                    "content": {
                                        "msgtype": "m.text", "body": "Before the attachment",
                                        "format": "unknown.format", "formatted_body": "<b>Ignored</b>"
                                    }
                                },
                                {
                                    "event_id": "$preview-photo", "type": "m.room.message",
                                    "sender": "@bob:local", "origin_server_ts": 1700000001500i64,
                                    "content": {
                                        "msgtype": "m.image", "body": "Deployment photo",
                                        "filename": "  Deployment\t photo  ", "url": "mxc://local/img1",
                                        "info": { "mimetype": "image/jpeg" }
                                    }
                                }
                            ] }
                        });
                        response["rooms"]["invite"]["!invited:local"] = json!({
                            "invite_state": { "events": [
                                { "type": "m.room.name", "state_key": "", "content": { "name": "Pending invitation" } },
                                { "type": "m.room.member", "state_key": "@alice:local", "sender": "@bob:local",
                                    "content": { "membership": "invite" } }
                            ] }
                        });
                        response["rooms"]["invite"]["!declined:local"] = json!({
                            "invite_state": { "events": [
                                { "type": "m.room.name", "state_key": "", "content": { "name": "Decline invitation" } }
                            ] }
                        });
                        response["rooms"]["join"]["!encrypted:local"] = json!({
                            "timeline": { "events": [{
                                "event_id": "$search-encrypted", "type": "m.room.encrypted",
                                "sender": "@bob:local", "origin_server_ts": 6000,
                                "content": { "body": "CAFÉ timeline" }
                            }, {
                                "event_id": "$unreadable-parent", "type": "m.room.encrypted",
                                "sender": "@bob:local", "origin_server_ts": 6010,
                                "content": { "algorithm": "m.megolm.v1.aes-sha2" }
                            }, {
                                "event_id": "$unreadable-parent-reply", "type": "m.room.message",
                                "sender": "@alice:local", "origin_server_ts": 6020,
                                "content": {
                                    "msgtype": "m.text", "body": "Quote without source text",
                                    "m.relates_to": { "m.in_reply_to": { "event_id": "$unreadable-parent" } }
                                }
                            }, {
                                "event_id": "$hidden-parent", "type": "m.room.encrypted",
                                "sender": "@bob:local", "origin_server_ts": 6030,
                                "content": {
                                    "algorithm": "m.megolm.v1.aes-sha2",
                                    "m.relates_to": { "rel_type": "m.reference", "event_id": "$search-encrypted" }
                                }
                            }, {
                                "event_id": "$plaintext-reference", "type": "m.room.message",
                                "sender": "@bob:local", "origin_server_ts": 6035,
                                "content": {
                                    "msgtype": "m.text", "body": "Excluded Matrix reference",
                                    "m.relates_to": { "rel_type": "m.reference", "event_id": "$search-encrypted" }
                                }
                            }, {
                                "event_id": "$hidden-parent-reply", "type": "m.room.message",
                                "sender": "@alice:local", "origin_server_ts": 6040,
                                "content": {
                                    "msgtype": "m.text", "body": "Quote for a hidden relation",
                                    "m.relates_to": { "m.in_reply_to": { "event_id": "$hidden-parent" } }
                                }
                            }] }
                        });
                        // Only the initial sync carries this event. A later sync must not
                        // be able to supply a decrypted copy in place of backup recovery.
                        if n == 0 {
                            response["rooms"]["join"]["!encrypted:local"]["timeline"]["events"]
                                .as_array_mut().unwrap().push(recoverable);
                        }
                        response["rooms"]["join"]["!unicode-reply:local"] = json!({
                            "timeline": { "events": [{
                                "event_id": "$unicode-parent", "type": "m.room.message",
                                "sender": "@bob:local", "origin_server_ts": 6050,
                                "content": { "msgtype": "m.text", "body": format!("{}😀 trailing", "a".repeat(299)) }
                            }, {
                                "event_id": "$unicode-reply", "type": "m.room.message",
                                "sender": "@alice:local", "origin_server_ts": 6060,
                                "content": {
                                    "msgtype": "m.text", "body": "Unicode boundary reply",
                                    "m.relates_to": { "m.in_reply_to": { "event_id": "$unicode-parent" } }
                                }
                            }] }
                        });
                        response["rooms"]["join"]["!teams:local"] = json!({
                            "state": { "events": [
                                { "type": "m.bridge", "state_key": "teams", "content": {
                                    "protocol": { "id": "msteams" }, "bridgebot": "@helper:local"
                                } },
                                { "type": "m.room.member", "state_key": "@helper:local", "content": { "membership": "join" } },
                                { "type": "m.room.member", "state_key": "@Beta:local", "content": {
                                    "membership": "join", "avatar_url": "mxc://local/blue-avatar"
                                } },
                                { "type": "m.room.member", "state_key": "@alpha:local", "content": {
                                    "membership": "join", "avatar_url": "mxc://local/avatar1"
                                } },
                                { "type": "m.room.member", "state_key": "@zeta:local", "content": { "membership": "join" } }
                            ] },
                            "timeline": { "events": [{
                                "event_id": "$teams-event", "type": "m.room.message", "sender": "@alpha:local",
                                "content": { "msgtype": "m.text", "body": "Teams group message" }
                            }] }
                        });
                    } else if phase >= 3 {
                        response["rooms"]["leave"] = json!({ "!teams:local": {} });
                        let rooms = &mut response["rooms"]["join"];
                        let timeline = &mut rooms["!room1:local"]["timeline"]["events"];
                        if phase == 4 {
                            let original = timeline[0].clone();
                            let mut marked = original.clone();
                            marked["event_id"] = json!("$redacted-original");
                            marked["unsigned"] = json!({"redacted_because": {}});
                            *timeline = json!([
                                {
                                    "event_id": "$late-redaction",
                                    "type": "m.room.redaction",
                                    "content": { "redacts": "$ev1" }
                                },
                                marked,
                            ]);
                            rooms["!other:local"] = json!({ "timeline": { "events": [original] } });
                        } else if phase == 5 {
                            timeline.as_array_mut().unwrap().push(json!({
                                "event_id": "$after-redaction",
                                "type": "m.room.message",
                                "content": { "msgtype": "m.text", "body": "After redaction" }
                            }));
                        } else if phase == 6 {
                            let events = timeline.as_array_mut().unwrap();
                            events.push(json!({
                                "event_id":"$edit-target", "type":"m.room.message",
                                "sender":"@alice:local", "origin_server_ts":6100,
                                "content":{"body":"Before edit","msgtype":"m.text"}
                            }));
                            if edit_redaction >= 1 {
                                events.push(json!({"event_id":"$remove-edit",
                                    "type":"m.room.redaction","redacts":"$pending-edit"}));
                            }
                            if edit_redaction >= 2 {
                                events.push(json!({"event_id":"$remove-target",
                                    "type":"m.room.redaction","redacts":"$edit-target"}));
                            }
                            timeline.as_array_mut().unwrap().push(json!({
                                "event_id": "$redact-send",
                                "type": "m.room.redaction",
                                "redacts": "$redacted-send"
                            }));
                            timeline.as_array_mut().unwrap().push(json!({
                                "event_id": "$redact-edit",
                                "type": "m.room.redaction",
                                "redacts": "$latest-edit"
                            }));
                        }
                    } else {
                        let content = if phase == 1 {
                            json!({ "@alpha:local": ["!teams:local"] })
                        } else {
                            json!({})
                        };
                        response["account_data"] = json!({ "events": [{ "type": "m.direct", "content": content }] });
                    }
                    if phase >= 7 {
                        response["rooms"]["join"]["!room1:local"]["state"]["events"] = json!([
                            { "type": "m.room.name", "state_key": "", "content": { "name": "Engineering Direct" } },
                            { "type": "m.room.member", "state_key": "@alice:local", "content": { "membership": "join" } },
                            { "type": "m.room.member", "state_key": "@bob:local", "content": { "membership": "join" } }
                        ]);
                    }
                    if show_created_room {
                        response["rooms"]["join"]["!server-generated:local"] = json!({
                            "state": {"events": [
                                { "type": "m.room.name", "state_key": "", "content": { "name": "Carol" } },
                                { "type": "m.room.encryption", "state_key": "", "content": {
                                    "algorithm": "m.megolm.v1.aes-sha2"
                                } }
                            ]}
                        });
                    }
                    if unread_phase > 0 {
                        let mut events = vec![
                            json!({"type":"m.room.message","sender":"@bob:local","event_id":"$older","origin_server_ts":unread_clock - 660_000,"content":{"body":"Backfill"}}),
                            json!({"type":"m.room.message","sender":"@bob:local","event_id":"$first-unread","origin_server_ts":unread_clock,"content":{"body":"First recent message"}}),
                            json!({"type":"m.room.encrypted","sender":"@bob:local","event_id":"$second-unread","origin_server_ts":unread_clock + 1,"content":{"algorithm":"m.megolm.v1.aes-sha2"}}),
                            json!({"type":"m.room.encrypted","sender":"@bob:local","event_id":"$encrypted-relation","origin_server_ts":unread_clock + 2,"content":{"m.relates_to":{"rel_type":"m.annotation"}}}),
                            json!({"type":"m.room.message","sender":"@bob:local","event_id":"$removed-unread","origin_server_ts":unread_clock + 3,"content":{"body":"Removed"}}),
                            json!({"type":"m.room.redaction","sender":"@bob:local","event_id":"$redaction","origin_server_ts":unread_clock + 4,"redacts":"$removed-unread"}),
                        ];
                        if unread_phase >= 4 {
                            events.push(json!({"type":"m.room.message","sender":"@alice:local","event_id":"$own-reply","origin_server_ts":unread_clock + 5,"content":{"body":"Acknowledged"}}));
                        }
                        let mut ephemeral = Vec::new();
                        if unread_phase >= 2 {
                            ephemeral.push(json!({"type":"m.receipt","content":{
                                "$second-unread":{"m.read":{"@bob:local":{"ts":unread_clock + 4}}}
                            }}));
                        }
                        if unread_phase >= 3 {
                            ephemeral.push(json!({"type":"m.receipt","content":{
                                "$first-unread":{"m.read":{"@alice:local":{"ts":unread_clock}}}
                            }}));
                        }
                        response["rooms"]["join"]["!unread:local"] = json!({
                            "state":{"events":[{"type":"m.room.name","state_key":"","content":{"name":format!("Unread phase {unread_phase}")}}]},
                            "timeline":{"events":events},
                            "ephemeral":{"events":ephemeral}
                        });
                    }
                    if mark_remotely {
                        response["rooms"]["join"]["!room1:local"]["account_data"] = json!({
                            "events": [{"type": "m.marked_unread", "content": {"unread": true}}]
                        });
                    }
                    if show_created_room && hide_remotely {
                        response["rooms"]["join"]["!server-generated:local"]["account_data"] = json!({
                            "events": [{"type": "net.jait.hidden", "content": {"hidden": true}}]
                        });
                    }
                    if !joined {
                        response["rooms"]["join"].as_object_mut().unwrap().remove("!room1:local");
                        response["rooms"]["leave"] = json!({"!room1:local": {}});
                    }
                    if phase == 8 {
                        response["rooms"]["join"]["!invited:local"] = json!({
                            "state": { "events": [
                                { "type": "m.room.name", "state_key": "", "content": { "name": "Accepted invitation" } }
                            ] }
                        });
                    }
                    if phase == 9 {
                        for (room_id, sender, target) in [
                            ("!teams-first:local", "@teamsbot:local", "@alice:local"),
                            ("!teams-second:local", "@teamsbot:local", "@alice:local"),
                            ("!teams-foreign:local", "@teamsbot:elsewhere", "@alice:local"),
                            ("!teams-other-user:local", "@teamsbot:local", "@other:local"),
                        ] {
                            response["rooms"]["invite"][room_id] = json!({
                                "invite_state": { "events": [{
                                    "type": "m.room.member", "state_key": target,
                                    "sender": sender, "content": { "membership": "invite" }
                                }] }
                            });
                        }
                    }
                    if typing_fixture.swap(false, Ordering::SeqCst) {
                        response["rooms"]["join"]["!presence-probe:local"] = json!({
                            "state": {"events": [
                                {"type": "m.room.member", "state_key": "@presence-peer:local", "content": {
                                    "membership": "join", "displayname": "Presence Peer"
                                }}
                            ]},
                            "timeline": {"events": [{
                                "event_id": "$presence-message", "type": "m.room.message",
                                "sender": "@presence-peer:local", "origin_server_ts": 9000,
                                "content": {"msgtype": "m.text", "body": "Direct Matrix message"}
                            }]}
                        });
                        response["presence"] = json!({"events": [
                            {"type": "m.presence", "sender": "@bob:local", "content": {
                                "presence": "offline", "last_active_ago": 42
                            }}
                        ]});
                        response["rooms"]["join"]["!matrix-presence:local"] = json!({
                            "timeline": {"events": [{
                                "event_id": "$matrix-presence-message", "type": "m.room.message",
                                "sender": "@bob:local", "origin_server_ts": 9000,
                                "content": {"msgtype": "m.text", "body": "Matrix presence message"}
                            }]}
                        });
                        response["rooms"]["join"]["!typing:local"] = json!({
                            "state": {"events": [
                                {"type": "m.room.name", "state_key": "", "content": {"name": " 550e8400-e29b-41d4-a716-446655440000 "}},
                                {"type": "m.room.topic", "state_key": "", "content": {"topic": "Original topic"}},
                                {"type": "m.room.member", "state_key": "@bob:local", "content": {"membership": "join", "displayname": "Bob Typing"}},
                                {"type": "m.bridge", "state_key": "whatsapp", "content": {
                                    "protocol": {"id": "WhAtSaPp", "displayname": "Ignored alias"},
                                    "network": {"displayname": "Primary account"}
                                }}
                            ]},
                            "timeline": {"events": [{
                                "type": "m.room.topic", "state_key": "", "content": {"topic": "Status updates from your contacts"}
                            }, {
                                "event_id": "$typing-message", "type": "m.room.message",
                                "sender": "@bob:local", "origin_server_ts": 9000,
                                "content": {"msgtype": "m.text", "body": "Bridged message"}
                            }]},
                            "ephemeral": {"events": [
                                {"type": "m.typing", "content": {"user_ids":["@alice:local", "@bob:local", 9, "@eve:local", "@may:local", "@lee:local", "@uma:local", "@max:local"]}},
                                {"type": "m.typing", "content": {"user_ids": []}}
                            ]}
                        });
                    }
                    axum::Json(response).into_response()
                }
            }),
        )
        .route(
            "/_matrix/client/v3/join/{room}",
            post(move |AxumPath(room): AxumPath<String>, headers: axum::http::HeaderMap, axum::Json(body): axum::Json<Value>| {
                let requests = join_requests.clone();
                let teams_join_fixture = teams_join_fixture.clone();
                async move {
                    assert_eq!(headers["authorization"], "Bearer syt_mock_matrix_token");
                    assert_eq!(body, json!({}));
                    requests.lock().unwrap().push(("join".to_owned(), room.clone()));
                    match room.as_str() {
                        "!teams-first:local" | "!teams-second:local" => {
                            let mut joins = teams_join_fixture.lock().unwrap();
                            joins.push((room.clone(), std::time::Instant::now()));
                            if joins.len() == 1 {
                                return (axum::http::StatusCode::TOO_MANY_REQUESTS, axum::Json(json!({
                                    "errcode":"M_LIMIT_EXCEEDED", "retry_after_ms":1500,
                                })));
                            }
                            (axum::http::StatusCode::OK, axum::Json(json!({"room_id":room})))
                        }
                        "!room1:local" | "!invited:local" => (axum::http::StatusCode::OK, axum::Json(json!({"room_id":room}))),
                        "!reject:local" => (axum::http::StatusCode::FORBIDDEN, axum::Json(json!({"errcode":"M_FORBIDDEN"}))),
                        _ => panic!("unexpected join for {room}"),
                    }
                }
            }),
        )
        .route(
            "/_matrix/client/v3/rooms/{room}/{action}",
            post(move |AxumPath((room, action)): AxumPath<(String, String)>, headers: axum::http::HeaderMap, axum::Json(body): axum::Json<Value>| {
                let requests = room_membership_requests.clone();
                let joined = leave_engineering.clone();
                async move {
                    assert_eq!(headers["authorization"], "Bearer syt_mock_matrix_token");
                    assert_eq!(body, json!({}));
                    let mut requests = requests.lock().unwrap();
                    if room == "!declined:local" {
                        assert_eq!(action, "leave");
                        requests.push((action, room));
                        return (axum::http::StatusCode::OK, axum::Json(json!({})));
                    }
                    assert_eq!(room, "!room1:local");
                    let prior = requests.iter().filter(|(kind, _)| kind == &action).count();
                    let status = match action.as_str() {
                        "leave" if prior == 1 => axum::http::StatusCode::FORBIDDEN,
                        "leave" => {
                            joined.store(false, Ordering::SeqCst);
                            axum::http::StatusCode::OK
                        }
                        "forget" if prior == 0 => axum::http::StatusCode::FORBIDDEN,
                        "forget" => axum::http::StatusCode::OK,
                        _ => panic!("unexpected Matrix membership action {action}"),
                    };
                    requests.push((action, room));
                    (status, axum::Json(json!({})))
                }
            }),
        )
        .route(
            "/_matrix/client/v3/rooms/{room}/read_markers",
            post(move |AxumPath(room): AxumPath<String>, headers: axum::http::HeaderMap, axum::Json(body): axum::Json<Value>| {
                let calls = read_marker_fixture.clone();
                let projection_calls = projection_read_fixture.clone();
                async move {
                    assert_eq!(headers["authorization"], "Bearer syt_mock_matrix_token");
                    if room == "!unread:local" {
                        projection_calls.fetch_add(1, Ordering::SeqCst);
                        assert_eq!(body, json!({"m.fully_read":"$own-reply","m.read":"$own-reply"}));
                        return axum::http::StatusCode::OK;
                    }
                    assert_eq!(room, "!room1:local");
                    assert_eq!(body, json!({"m.fully_read":"$search-1","m.read":"$search-1"}));
                    if calls.fetch_add(1, Ordering::SeqCst) == 0 {
                        axum::http::StatusCode::FORBIDDEN
                    } else {
                        axum::http::StatusCode::OK
                    }
                }
            }),
        )
        .route(
            "/_matrix/client/v3/user/{user}/rooms/{room}/account_data/m.marked_unread",
            put(move |AxumPath((user, room)): AxumPath<(String, String)>, headers: axum::http::HeaderMap, axum::Json(body): axum::Json<Value>| {
                let calls = marked_unread_fixture.clone();
                async move {
                    assert_eq!(user, "@alice:local");
                    assert_eq!(headers["authorization"], "Bearer syt_mock_matrix_token");
                    if room == "!unread:local" {
                        assert_eq!(body, json!({"unread":false}));
                        return axum::http::StatusCode::OK;
                    }
                    let write = calls.fetch_add(1, Ordering::SeqCst);
                    assert_eq!(room, if write == 4 { "!server-generated:local" } else { "!room1:local" });
                    assert_eq!(body, json!({"unread":write == 0}));
                    if write == 1 {
                        axum::http::StatusCode::FORBIDDEN
                    } else {
                        axum::http::StatusCode::OK
                    }
                }
            }),
        )
        .route(
            "/_matrix/client/v3/user/{user}/rooms/{room}/account_data/net.jait.hidden",
            put(move |AxumPath((user, room)): AxumPath<(String, String)>, headers: axum::http::HeaderMap, axum::Json(body): axum::Json<Value>| {
                let calls = hidden_writes_fixture.clone();
                async move {
                    assert_eq!(headers["authorization"], "Bearer syt_mock_matrix_token");
                    assert_eq!(user, "@alice:local");
                    if room == "!room1:local" {
                        assert!(body["hidden"].is_boolean());
                        return axum::http::StatusCode::OK;
                    }
                    assert_eq!(room, "!server-generated:local");
                    let write = calls.fetch_add(1, Ordering::SeqCst);
                    assert_eq!(body, json!({"hidden": write != 1}));
                    if write == 2 {
                        return axum::http::StatusCode::FORBIDDEN;
                    }
                    axum::http::StatusCode::OK
                }
            }),
        )
        .route(
            "/_matrix/client/v3/createRoom",
            post(move |headers: axum::http::HeaderMap, axum::Json(body): axum::Json<Value>| {
                let calls = create_room_fixture.clone();
                async move {
                    assert_eq!(headers["authorization"], "Bearer syt_mock_matrix_token");
                    assert_eq!(body, json!({
                        "is_direct": true,
                        "invite": ["@carol:local"],
                        "preset": "trusted_private_chat",
                        "initial_state": [{
                            "type": "m.room.encryption",
                            "state_key": "",
                            "content": {"algorithm": "m.megolm.v1.aes-sha2"}
                        }]
                    }));
                    calls.fetch_add(1, Ordering::SeqCst);
                    axum::Json(json!({"room_id":"!server-generated:local"}))
                }
            }),
        )
        .route(
            "/_matrix/client/v3/rooms/{room}/messages",
            get(move |AxumPath(room): AxumPath<String>, axum::extract::RawQuery(query): axum::extract::RawQuery, headers: axum::http::HeaderMap| {
                let history_calls = history_fixture.clone();
                async move {
                    assert_eq!(room, "!room1:local");
                    assert_eq!(headers["authorization"], "Bearer syt_mock_matrix_token");
                    let page = history_calls.fetch_add(1, Ordering::SeqCst);
                    match page {
                        0 => {
                            assert_eq!(query.as_deref(), Some("from=older%26first&dir=b&limit=100"));
                            axum::Json(json!({"end": "older-next", "chunk": [{
                                "event_id": "$state-history", "type": "m.room.name", "content": {"name": "Earlier name"}
                            }]}))
                        }
                        1 => {
                            assert_eq!(query.as_deref(), Some("from=older-next&dir=b&limit=100"));
                            axum::Json(json!({"end": "older-next", "chunk": [
                                { "event_id": "$search-0", "type": "m.room.message", "content": { "msgtype": "m.text", "body": "duplicate" } },
                                { "event_id": "$history-newer", "type": "m.room.message", "sender": "@bob:local", "content": { "msgtype": "m.text", "body": "Newer history" } },
                                { "event_id": "$history-older", "type": "m.room.message", "sender": "@bob:local", "content": { "msgtype": "m.text", "body": "Older history" } }
                            ]}))
                        }
                        _ => panic!("the terminal cursor must never be requested again"),
                    }
                }
            }),
        )
        .route(
            "/_matrix/client/v3/presence/{uid}/status",
            put(move |AxumPath(_uid): AxumPath<String>| {
                let c = pres_c.clone();
                async move {
                    c.fetch_add(1, Ordering::SeqCst);
                    axum::Json(json!({}))
                }
            }).get(move |AxumPath(uid): AxumPath<String>, headers: axum::http::HeaderMap| {
                let peer_presence_fixture = peer_presence_fixture.clone();
                let pause_peer_presence_fixture = pause_peer_presence_fixture.clone();
                async move {
                    if uid != "@presence-peer:local" {
                        return axum::http::StatusCode::NOT_FOUND.into_response();
                    }
                    assert_eq!(headers["authorization"], "Bearer syt_mock_matrix_token");
                    peer_presence_fixture.fetch_add(1, Ordering::SeqCst);
                    pause_peer_presence_fixture.notified().await;
                    axum::Json(json!({"presence": "online", "last_active_ago": 17})).into_response()
                }
            }),
        )
        .route(
            "/_matrix/media/v3/upload",
            post(move |uri: axum::http::Uri, headers: axum::http::HeaderMap, bytes: axum::body::Bytes| {
                let upload = upload_fixture.fetch_add(1, Ordering::SeqCst);
                async move {
                    assert_eq!(headers["authorization"], "Bearer syt_mock_matrix_token");
                    assert_eq!(bytes.as_ref(), b"Jait attachment");
                    match upload {
                        0 => {
                            assert_eq!(uri.query(), Some("filename=review+%26+image.png"));
                            assert_eq!(headers["content-type"], "image/png");
                            axum::Json(json!({"content_uri":"mxc://local/uploaded-image"})).into_response()
                        }
                        1 => {
                            assert_eq!(uri.query(), Some("filename=document.txt"));
                            assert_eq!(headers["content-type"], "application/octet-stream");
                            axum::Json(json!({"content_uri":"mxc://local/uploaded-file"})).into_response()
                        }
                        2 => axum::http::StatusCode::FORBIDDEN.into_response(),
                        _ => panic!("unexpected attachment upload"),
                    }
                }
            }),
        )
        .route(
            "/_matrix/client/v3/rooms/{room}/send/m.reaction/{txn}",
            put(move |AxumPath((room, txn)): AxumPath<(String, String)>, headers: axum::http::HeaderMap, axum::Json(body): axum::Json<Value>| {
                let calls = reaction_calls.clone();
                async move {
                    assert_eq!(headers["authorization"], "Bearer syt_mock_matrix_token");
                    assert_eq!(room, "!room1:local");
                    assert!(!txn.is_empty());
                    let relation = &body["m.relates_to"];
                    assert_eq!(relation["rel_type"], "m.annotation");
                    assert!(relation["event_id"].as_str().unwrap().starts_with("$sent-"));
                    match calls.fetch_add(1, Ordering::SeqCst) {
                        0 => {
                            assert_eq!(relation["key"], "👍");
                            axum::Json(json!({"event_id":"$reaction1"})).into_response()
                        }
                        2 => axum::http::StatusCode::FORBIDDEN.into_response(),
                        3 => axum::Json(json!({"event_id":"invalid"})).into_response(),
                        _ => panic!("unexpected reaction send"),
                    }
                }
            }),
        )
        .route(
            "/_matrix/client/v3/rooms/{room}/redact/{id}/{txn}",
            put(move |AxumPath((room,id,txn)): AxumPath<(String, String, String)>, headers: axum::http::HeaderMap| {
                let calls = redaction_calls.clone();
                async move {
                    assert_eq!(headers["authorization"], "Bearer syt_mock_matrix_token");
                    assert_eq!(room, "!room1:local");
                    assert_eq!(id, "$reaction1");
                    assert!(!txn.is_empty());
                    assert_eq!(calls.fetch_add(1, Ordering::SeqCst), 1);
                    axum::Json(json!({"event_id":"$removed"}))
                }
            }),
        )
        .route(
            "/_matrix/client/v3/rooms/{room}/send/m.room.message/{txn}",
            put(move |AxumPath((room, txn)): AxumPath<(String, String)>, axum::Json(body): axum::Json<Value>| {
                if room != "!room1:local" {
                    unrelated_sends_fixture.fetch_add(1, Ordering::SeqCst);
                }
                let send_started = send_started_fixture.clone();
                let release_send = release_send_fixture.clone();
                let uploads = upload_before_send.clone();
                async move {
                    if body["msgtype"] == "m.image" {
                        assert_eq!(uploads.load(Ordering::SeqCst), 1);
                        assert_eq!(room, "!room1:local");
                        assert_eq!(body, json!({
                            "msgtype":"m.image", "body":"Caption", "filename":"review & image.png",
                            "info":{"mimetype":"image/png", "size":15}, "url":"mxc://local/uploaded-image",
                            "com.beeper.view_once":true,
                        }));
                        return axum::Json(json!({"event_id":"$uploaded-image"}));
                    }
                    if body["msgtype"] == "m.file" {
                        assert_eq!(uploads.load(Ordering::SeqCst), 2);
                        assert_eq!(room, "!room1:local");
                        assert_eq!(body, json!({
                            "msgtype":"m.file", "body":"document.txt", "filename":"document.txt",
                            "info":{"mimetype":"application/octet-stream", "size":15}, "url":"mxc://local/uploaded-file",
                        }));
                        return axum::Json(json!({"event_id":"$uploaded-file"}));
                    }
                    if body["body"] == "Redacted before acknowledgement" {
                        send_started.notify_one();
                        release_send.notified().await;
                        return axum::Json(json!({ "event_id": "$redacted-send" }));
                    }
                    if body["m.relates_to"]["event_id"] == "$edit-target" {
                        assert_eq!(body["m.relates_to"]["rel_type"], "m.replace");
                        let id = match body["m.new_content"]["body"].as_str() {
                            Some("Removed edit") => "$pending-edit",
                            Some("Removed original") => "$replacement",
                            _ => panic!("unexpected held edit"),
                        };
                        send_started.notify_one();
                        release_send.notified().await;
                        return axum::Json(json!({"event_id":id}));
                    }
                    if body["body"] == "* corrected" {
                        assert_eq!(body["msgtype"], "m.text");
                        assert_eq!(body["m.new_content"], json!({"msgtype":"m.text","body":"corrected"}));
                        assert_eq!(body["m.relates_to"]["rel_type"], "m.replace");
                        assert!(body["m.relates_to"]["event_id"].as_str().unwrap().starts_with("$sent-"));
                        return axum::Json(json!({ "event_id": "$own-edit" }));
                    }
                    axum::Json(json!({ "event_id": format!("$sent-{txn}") }))
                }
            }),
        )
        .route(
            "/_matrix/client/v3/logout",
            post(move || {
                let c = log_c.clone();
                async move {
                    c.fetch_add(1, Ordering::SeqCst);
                    axum::Json(json!({}))
                }
            }),
        )
        .route(
            "/_matrix/client/v3/rooms/{room}/state/m.room.member/{sender}",
            get(move |AxumPath((room, sender)): AxumPath<(String, String)>| {
                let requests = member_requests.clone();
                async move {
                    assert_eq!(room, "!room1:local");
                    assert_eq!(sender, "@bob:local");
                    assert_eq!(requests.fetch_add(1, Ordering::SeqCst), 0);
                    axum::Json(json!({"avatar_url": "mxc://local/avatar1"}))
                }
            }),
        )
        .route(
            "/_matrix/client/v3/profile/{sender}/avatar_url",
            get(move |AxumPath(sender): AxumPath<String>, headers: axum::http::HeaderMap| {
                let requests = profile_requests.clone();
                let teams_requests = teams_profile_fixture.clone();
                async move {
                    assert_eq!(headers["authorization"], "Bearer syt_mock_matrix_token");
                    if sender == "@zeta:local" {
                        teams_requests.fetch_add(1, Ordering::SeqCst);
                        return axum::Json(json!({"avatar_url": "mxc://local/avatar1"}));
                    }
                    assert_eq!(sender, "@bob:local");
                    assert_eq!(requests.fetch_add(1, Ordering::SeqCst), 1);
                    axum::Json(json!({"avatar_url": "mxc://local/fresh-avatar"}))
                }
            }),
        )
        .route(
            "/_matrix/media/v3/download/{server}/{id}",
            get(move |AxumPath((_server, id)): AxumPath<(String, String)>| {
                let stale = stale_avatar_fixture.load(Ordering::SeqCst);
                let malformed = malformed_image_fixture.load(Ordering::SeqCst);
                let artwork = artwork_fixture.clone();
                let blue_avatar = blue_avatar.clone();
                let encrypted = encrypted_fixture.clone();
                async move {
                    let (content_type, payload) = match id.as_str() {
                        "uploaded-file" => ("application/octet-stream", b"Jait attachment".to_vec()),
                        "avatar1" if !stale => ("image/png", artwork[0].clone()),
                        "fresh-avatar" => ("image/webp", artwork[1].clone()),
                        "blue-avatar" => ("image/png", blue_avatar.as_ref().clone()),
                        "room-avatar" => ("image/tiff", artwork[2].clone()),
                        "img1" if !malformed => ("application/octet-stream", encrypted.as_ref().clone()),
                        _ => ("image/jpeg", b"\xff\xd8\xff\xe0malformed".to_vec()),
                    };
                    ([(axum::http::header::CONTENT_TYPE, content_type)], payload).into_response()
                }
            }),
        );
    let hs_task = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let gateway_env = [
        ("JAIT_MESSENGER_SYNC_INTERVAL_MS", "120".into()),
        ("JAIT_MESSENGER_PRESENCE_INTERVAL_MS", "120".into()),
    ];
    let mut gateway = Gateway::spawn("batch4-messenger-http", &gateway_env).await;
    let client = reqwest::Client::new();
    let (owner, other) = register_two_users(&client, &gateway.base).await;

    // Unauthenticated -> 401
    assert_eq!(
        client
            .get(format!("{}/api/messenger", gateway.base))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );

    // Initial snapshot -> disconnected
    let initial: Value = client
        .get(format!("{}/api/messenger", gateway.base))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(initial["snapshot"]["status"], "disconnected");
    assert_eq!(initial["snapshot"]["session"], Value::Null);
    assert_eq!(initial["snapshot"]["messages"], json!([]));

    let mut owner_socket = open_messenger_socket(gateway.port, &owner).await;
    let mut other_socket = open_messenger_socket(gateway.port, &other).await;
    let event = "messenger.changed";
    let messenger_url = format!("{}/api/messenger", gateway.base);
    let selected_room_url = format!("{messenger_url}?roomId=%21room1%3Alocal");
    let credentials = json!({"homeserver": homeserver, "username": "alice", "password": "secret"});

    // Connect Matrix -> 200 connected + synced room
    let connected: Value = client
        .post(&messenger_url)
        .bearer_auth(&owner)
        .json(&credentials)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let connected = &connected["snapshot"];
    assert_eq!(connected["status"], "ready");
    assert_eq!(connected["session"]["userId"], "@alice:local");
    assert_eq!(connected["session"]["homeserver"], homeserver);
    assert!(connected["session"]["deviceId"].is_string());
    assert!(connected["session"]["accessToken"].is_null());
    assert_eq!(connected["selectedRoomId"], Value::Null);
    assert_eq!(connected["messages"], json!([]));
    let rooms = connected["rooms"].as_array().unwrap();
    let invited = rooms
        .iter()
        .find(|room| room["id"] == "!invited:local")
        .unwrap();
    assert_eq!(invited["membership"], "invite");
    assert_eq!(invited["name"], "Pending invitation");
    assert_eq!(invited["preview"], "Invitation");
    let engineering = rooms
        .iter()
        .find(|room| room["id"] == "!room1:local")
        .expect("Engineering room is present in the initial snapshot");
    assert_eq!(engineering["name"], "Engineering");
    assert_eq!(engineering["membership"], "join");
    assert_eq!(engineering["latestEventId"], "$bob-text");
    assert!(engineering.get("latestAttachment").is_none());
    let attachment_room = rooms
        .iter()
        .find(|room| room["id"] == "!attachment-preview:local")
        .unwrap();
    assert_eq!(attachment_room["latestEventId"], "$preview-photo");
    assert_eq!(attachment_room["preview"], "Deployment photo");
    assert_eq!(attachment_room["latestSender"], "Bob Example");
    assert_eq!(attachment_room["latestSenderId"], "@bob:local");
    assert_eq!(
        attachment_room["latestSenderAvatarUrl"],
        "mxc://local/member-avatar"
    );
    assert_eq!(
        attachment_room["latestAttachment"],
        json!({"name": "Deployment photo", "image": true})
    );
    let encrypted = rooms
        .iter()
        .find(|room| room["id"] == "!encrypted:local")
        .expect("Encrypted room is present in the initial snapshot");
    assert_eq!(encrypted["unread"], 0);

    let selected: Value = client
        .get(&selected_room_url)
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let selected = &selected["snapshot"];
    assert_eq!(selected["selectedRoomId"], "!room1:local");
    assert_eq!(selected["hasEarlier"], true);
    assert_eq!(selected["historyLimited"], false);
    let encrypted: Value = client
        .get(format!("{messenger_url}?roomId=%21encrypted%3Alocal"))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let encrypted_messages = encrypted["snapshot"]["messages"].as_array().unwrap();
    backup.assert_pending(encrypted_messages);
    assert_eq!(encrypted_messages[0]["id"], "$search-encrypted");
    assert_eq!(encrypted_messages[0]["unableToDecrypt"], true);
    assert_eq!(
        encrypted_messages[2]["replyTo"],
        json!({"id": "$unreadable-parent", "sender": "@bob:local", "body": ""})
    );

    assert!(encrypted_messages.iter().all(|message| !matches!(
        message["id"].as_str(),
        Some("$hidden-parent" | "$plaintext-reference")
    )));
    let hidden_parent_reply = encrypted_messages
        .iter()
        .find(|message| message["id"] == "$hidden-parent-reply")
        .unwrap();
    assert_eq!(
        hidden_parent_reply["replyTo"],
        json!({"id": "$hidden-parent", "sender": "@bob:local", "body": ""})
    );

    let messages = selected["messages"].as_array().unwrap();
    let original = messages
        .iter()
        .find(|message| message["id"] == "$bob-text")
        .unwrap();
    assert_eq!(original["body"], "Latest replacement");
    assert_eq!(
        original["formattedBody"],
        r#"<a href="https://example.test/">Latest replacement</a>"#
    );
    assert_eq!(original["edited"], true);
    assert_eq!(original["timestamp"], 1000);
    let threaded = messages
        .iter()
        .find(|message| message["id"] == "$thread-reply")
        .unwrap();
    assert_eq!(threaded["threadRootId"], "$unloaded-root");
    assert!(threaded.get("replyTo").is_none());
    let reply = messages
        .iter()
        .find(|message| message["id"] == "$explicit-reply")
        .unwrap();
    assert_eq!(
        reply["replyTo"],
        json!({"id": "$bob-text", "sender": original["sender"], "body": original["body"]})
    );
    let replacement_reply = messages
        .iter()
        .find(|message| message["id"] == "$replacement-reply")
        .unwrap();
    assert_eq!(
        replacement_reply["replyTo"],
        json!({"id": "$latest-edit", "sender": original["sender"], "body": "* Latest replacement"})
    );
    assert!(messages.iter().all(|message| !matches!(
        message["id"].as_str(),
        Some("$latest-edit" | "$older-edit" | "$foreign-edit")
    )));

    assert_messenger_event(&mut owner_socket, event).await;

    // Other user remains disconnected (owner isolation)
    let other_snap: Value = client
        .get(format!("{}/api/messenger", gateway.base))
        .bearer_auth(&other)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(other_snap["snapshot"]["status"], "disconnected");
    assert_eq!(other_snap["snapshot"]["session"], Value::Null);
    assert_eq!(other_snap["snapshot"]["messages"], json!([]));

    // GET /api/messenger/search
    let member_search: Value = client
        .get(format!(
            "{}/api/messenger/search?query=Deployment%20photo",
            gateway.base
        ))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let profile = &member_search["results"][0]["message"];
    assert_eq!(profile["id"], "$preview-photo");
    assert_eq!(profile["sender"], "Bob Example");
    assert_eq!(profile["senderId"], "@bob:local");
    assert_eq!(profile["senderAvatarUrl"], "mxc://local/member-avatar");

    let attachment_snapshot: Value = client
        .get(format!(
            "{messenger_url}?roomId=%21attachment-preview%3Alocal"
        ))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(&attachment_snapshot["snapshot"]["messages"][1], profile);
    // This selected Matrix room primes Bob's presence. The mock returns 404,
    // so the initial unknown result still emits the reference refresh event.
    assert_messenger_event(&mut owner_socket, event).await;
    assert!(
        attachment_snapshot["snapshot"]["messages"][0]
            .get("formattedBody")
            .is_none()
    );
    let search: Value = client
        .get(format!(
            "{}/api/messenger/search?query=deploy%20photo",
            gateway.base
        ))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(search["results"].as_array().unwrap().len(), 1);
    assert_eq!(
        search["results"][0],
        json!({
            "roomId": "!room1:local", "roomName": "Engineering",
            "message": {
                "id": "$ev1", "sender": "@bob:local", "senderId": "@bob:local",
                "body": "Hello matrix deploy photo", "timestamp": 1700000001000i64,
                "own": false, "encrypted": false, "unableToDecrypt": false,
                "pending": false, "failed": false, "edited": false, "reactions": [], "readBy": [],
                "attachment": {
                    "url": "mxc://local/img1", "name": "Hello matrix deploy photo",
                    "mime": "image/jpeg", "image": true, "file": encryption_file,
                },
            }
        })
    );

    let search_url = format!("{}/api/messenger/search", gateway.base);
    let formatted_search: Value = client
        .get(format!("{search_url}?query=Latest%20replacement"))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let formatted_hits = formatted_search["results"].as_array().unwrap();
    assert_eq!(formatted_hits.len(), 1);
    assert_eq!(&formatted_hits[0]["message"], original);

    let thread_search: Value = client
        .get(format!("{search_url}?query=Thread-only%20reply"))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let thread_hits = thread_search["results"].as_array().unwrap();
    assert_eq!(thread_hits.len(), 1);
    assert_eq!(&thread_hits[0]["message"], threaded);

    let reply_search: Value = client
        .get(format!("{search_url}?query=Explicit%20quoted%20reply"))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let reply_hits = reply_search["results"].as_array().unwrap();
    assert_eq!(reply_hits.len(), 1);
    assert_eq!(&reply_hits[0]["message"], reply);

    let excluded: Value = client
        .get(format!("{search_url}?query=Excluded%20Matrix%20reference"))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(excluded["results"], json!([]));

    // serde_json::Value requires valid Unicode scalar values. Check the actual
    // JSON bytes for the same lone UTF-16 unit JavaScript's slice emits.
    let expected_quote = format!(r#""body":"{}\ud83d""#, "a".repeat(299));
    for url in [
        format!("{messenger_url}?roomId=%21unicode-reply%3Alocal"),
        format!("{search_url}?query=Unicode%20boundary%20reply"),
    ] {
        let body = client
            .get(url)
            .bearer_auth(&owner)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .text()
            .await
            .unwrap();
        assert!(body.contains(&expected_quote));
    }

    let bounded: Value = client
        .get(format!(
            "{search_url}?query=%EF%BB%BF%20caf%C3%A9%20%EF%BB%BF"
        ))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let chronological_ids: Vec<_> = (2..52)
        .rev()
        .map(|index| format!("$search-{index}"))
        .collect();
    let hits = bounded["results"].as_array().unwrap();
    assert_eq!(
        hits.iter()
            .map(|hit| hit["message"]["id"].as_str().unwrap())
            .collect::<Vec<_>>(),
        chronological_ids
    );
    let invalid = client
        .get(format!("{search_url}?query=caf%C3%A9&query=other"))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap();
    assert_eq!(invalid.status(), 400);
    assert_eq!(
        invalid.json::<Value>().await.unwrap(),
        json!({"error": "Search text is required."})
    );

    // PUT & GET /api/messenger/presence with keep=true -> background messengerPresence refreshes
    let pres_put: Value = client
        .put(format!("{}/api/messenger/presence", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({ "state": "online", "keep": true }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(pres_put["state"], "online");
    assert_eq!(pres_put["keep"], true);
    assert_messenger_event(&mut owner_socket, event).await;

    // Wait briefly so messengerConnection sync loop and messengerPresence keepalive tick
    let bg_ok = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let pres: Value = client
                .get(format!("{}/api/messenger/presence", gateway.base))
                .bearer_auth(&owner)
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            if sync_calls.load(Ordering::SeqCst) >= 2 && pres["pings"].as_u64().unwrap_or(0) >= 2 {
                break true;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap_or(false);
    assert!(
        bg_ok,
        "messengerConnection and messengerPresence background loops must run"
    );
    assert!(
        tokio::time::timeout(
            Duration::from_millis(220),
            next_messenger_event(&mut owner_socket, event),
        )
        .await
        .is_err(),
        "unchanged Matrix sync must not trigger a refresh"
    );
    new_message.store(true, Ordering::SeqCst);
    assert_messenger_event(&mut owner_socket, event).await;

    // POST /api/messenger/keys
    backup
        .check_rejections(&client, &messenger_url, &owner, &other)
        .await;
    let keys: Value = client
        .post(format!("{}/api/messenger/keys", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({ "recoveryKey": messenger_backup::KEY }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(keys["ok"], true);
    assert_messenger_event(&mut owner_socket, event).await;
    backup
        .assert_restored(&client, &messenger_url, &owner)
        .await;

    // POST /api/messenger/media
    let media: Value = client
        .post(format!("{}/api/messenger/media", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({ "url": "mxc://local/img1", "file": encryption_file }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(media["data"].as_str().unwrap())
        .unwrap();
    assert_eq!(decoded, artwork[3]);
    let plain: Value = client
        .post(format!("{}/api/messenger/media", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({"url": "mxc://local/room-avatar"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        base64::engine::general_purpose::STANDARD
            .decode(plain["data"].as_str().unwrap())
            .unwrap(),
        artwork[2]
    );
    let mut bad_digest = encryption_file.clone();
    bad_digest["hashes"]["sha256"] = json!("A".repeat(43));
    let invalid = client
        .post(format!("{}/api/messenger/media", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({"url": "mxc://local/img1", "file": bad_digest}))
        .send()
        .await
        .unwrap();
    assert_eq!(invalid.status(), 400);
    assert_eq!(invalid.headers()["cache-control"], "no-store");

    // POST /api/messenger/notification-avatar & notification-image
    let av = client
        .post(format!(
            "{}/api/messenger/notification-avatar",
            gateway.base
        ))
        .bearer_auth(&owner)
        .json(&json!({ "roomId": "!room1:local", "eventId": "$ev1" }))
        .send()
        .await
        .unwrap();
    assert_notification_jpeg(av, (192, 96)).await;

    let avatar_url = format!("{}/api/messenger/notification-avatar", gateway.base);
    let sender_avatar = |token: &str, event_id: &str| {
        client
            .post(&avatar_url)
            .bearer_auth(token)
            .json(&json!({"roomId": "!room1:local", "eventId": event_id}))
            .send()
    };
    stale_avatar.store(true, Ordering::SeqCst);
    for (token, event_id) in [(&other, "$ev1"), (&owner, "$missing")] {
        assert_eq!(sender_avatar(token, event_id).await.unwrap().status(), 404);
    }
    assert_eq!(avatar_requests.load(Ordering::SeqCst), 0);
    let refreshed = sender_avatar(&owner, "$ev1").await.unwrap();
    assert_notification_jpeg(refreshed, (96, 48)).await;
    assert_eq!(avatar_requests.load(Ordering::SeqCst), 2);
    stale_avatar.store(false, Ordering::SeqCst);

    let room_avatar = |event_id| {
        client
            .post(&avatar_url)
            .bearer_auth(&owner)
            .json(&json!({"roomId": "!room1:local", "eventId": event_id, "kind": "room"}))
            .send()
    };
    let avatar = room_avatar("$ev1").await.unwrap();
    assert_notification_jpeg(avatar, (64, 32)).await;
    let missing = room_avatar("$missing").await.unwrap();
    assert_eq!(missing.status(), 404);
    assert_eq!(missing.headers()["cache-control"], "no-store");

    let notification_image_url = format!("{}/api/messenger/notification-image", gateway.base);
    let notification_image = |token: &str| {
        client
            .post(&notification_image_url)
            .bearer_auth(token)
            .json(&json!({ "roomId": "!room1:local", "eventId": "$ev1" }))
            .send()
    };
    let img = notification_image(&owner).await.unwrap();
    assert_notification_jpeg(img, (384, 256)).await;
    malformed_image.store(true, Ordering::SeqCst);
    let malformed = notification_image(&owner).await.unwrap();
    assert_eq!(malformed.status(), 404);
    assert_eq!(malformed.headers()["cache-control"], "no-store");
    malformed_image.store(false, Ordering::SeqCst);
    let unsupported = client
        .post(&notification_image_url)
        .bearer_auth(&owner)
        .json(&json!({"roomId": "!room1:local", "eventId": "$unsupported-image"}))
        .send()
        .await
        .unwrap();
    assert_eq!(unsupported.status(), 404);

    let inaccessible = notification_image(&other).await.unwrap();
    assert_eq!(inaccessible.status(), 404);
    assert_eq!(inaccessible.headers()["cache-control"], "no-store");

    for (action, expected) in [("hide", 404), ("unhide", 200)] {
        client
            .post(format!("{}/api/messenger/command", gateway.base))
            .bearer_auth(&owner)
            .json(&json!({ "action": action, "roomId": "!room1:local" }))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
        assert_messenger_event(&mut owner_socket, event).await;
        let preview = notification_image(&owner).await.unwrap();
        assert_eq!(preview.status(), expected, "after {action}");
        assert_eq!(preview.headers()["cache-control"], "no-store");
    }

    let membership = |token: &str, action: &str, room_id: &str| {
        client
            .post(format!("{}/api/messenger/command", gateway.base))
            .bearer_auth(token)
            .json(&json!({"action":action,"roomId":room_id}))
            .send()
    };
    let engineering_membership = || async {
        let response: Value = client
            .get(&messenger_url)
            .bearer_auth(&owner)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        response["snapshot"]["rooms"]
            .as_array()
            .unwrap()
            .iter()
            .find(|room| room["id"] == "!room1:local")
            .map(|room| room["membership"].clone())
    };
    assert_eq!(
        membership(&other, "leave", "!room1:local")
            .await
            .unwrap()
            .status(),
        400
    );
    assert!(membership_requests.lock().unwrap().is_empty());
    delay_sync.store(true, Ordering::SeqCst);
    tokio::time::timeout(Duration::from_secs(5), sync_delayed.notified())
        .await
        .expect("a joined sync response must be in flight before leave");
    assert_eq!(
        tokio::time::timeout(
            Duration::from_secs(5),
            membership(&owner, "leave", "!room1:local")
        )
        .await
        .expect("leave must finish before the delayed sync is released")
        .unwrap()
        .status(),
        200
    );
    assert_messenger_event(&mut owner_socket, event).await;
    let before_release = sync_calls.load(Ordering::SeqCst);
    release_sync.notify_one();
    tokio::time::timeout(Duration::from_secs(5), async {
        while sync_calls.load(Ordering::SeqCst) == before_release {
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    })
    .await
    .expect("the next sync must run after the stale response arrives");
    assert_eq!(engineering_membership().await, None);
    assert_eq!(notification_image(&owner).await.unwrap().status(), 404);
    assert_eq!(
        membership(&owner, "join", "!reject:local")
            .await
            .unwrap()
            .status(),
        400
    );
    assert_eq!(
        membership(&owner, "join", "!room1:local")
            .await
            .unwrap()
            .status(),
        200
    );
    assert_eq!(engineering_membership().await, None);
    assert_eq!(notification_image(&owner).await.unwrap().status(), 404);
    engineering_joined.store(true, Ordering::SeqCst);
    assert_messenger_event(&mut owner_socket, event).await;
    assert_eq!(engineering_membership().await, Some(json!("join")));
    assert_eq!(notification_image(&owner).await.unwrap().status(), 200);

    // POST /api/messenger/command (assistantAccess + send + edit + react + read + open)
    let access_cmd: Value = client
        .post(format!("{}/api/messenger/command", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({ "action": "assistantAccess", "enabled": true }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(access_cmd["ok"], true);
    assert_messenger_event(&mut owner_socket, event).await;

    let listed: Value = client
        .get(format!("{}/api/tools", gateway.base))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        listed["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|tool| tool["name"] == "messenger.status")
    );
    let settings_url = format!("{}/api/auth/settings/tools", gateway.base);
    let disabled: Value = client
        .patch(&settings_url)
        .bearer_auth(&owner)
        .json(&json!({"disabled_tools":["messenger.rooms"]}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(disabled["disabled_tools"], json!(["messenger.rooms"]));
    let mcp_url = format!("{}/mcp", gateway.base);
    let mcp_list: Value = client
        .post(&mcp_url)
        .bearer_auth(&owner)
        .json(&json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let mcp_tools = mcp_list["result"]["tools"].as_array().unwrap();
    assert!(mcp_tools.iter().any(|tool| {
        tool["name"] == "messenger_status" && tool["annotations"]["readOnlyHint"] == true
    }));
    assert!(
        !mcp_tools
            .iter()
            .any(|tool| tool["name"] == "messenger_rooms")
    );

    for (caller, enabled, mcp, corrupt_media, tool, input) in [
        (&owner, true, false, false, "messenger.status", json!({})),
        (&other, false, false, false, "messenger.status", json!({})),
        (&owner, true, true, false, "messenger.status", json!({})),
        (&other, false, true, false, "messenger.status", json!({})),
        (
            &other,
            false,
            false,
            false,
            "messenger.attachment",
            json!({"roomId":"!room1:local", "eventId":"$ev1"}),
        ),
        (
            &owner,
            true,
            false,
            true,
            "messenger.attachment",
            json!({"roomId":"!room1:local", "eventId":"$ev1"}),
        ),
        (
            &owner,
            true,
            false,
            false,
            "messenger.attachment",
            json!({"roomId":"!room1:local", "eventId":"$ev1"}),
        ),
        (
            &other,
            false,
            false,
            false,
            "messenger.open",
            json!({"userId":"@carol:local"}),
        ),
        (
            &owner,
            true,
            false,
            false,
            "messenger.open",
            json!({"userId":"@carol:local"}),
        ),
    ] {
        malformed_image.store(corrupt_media, Ordering::SeqCst);
        let creates_before = create_room_calls.load(Ordering::SeqCst);
        let session: Value = client
            .post(format!("{}/api/sessions", gateway.base))
            .bearer_auth(caller)
            .json(&json!({"name":"Messenger status test"}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(session["id"].is_string(), "{session}");
        let request =
            if mcp {
                client
                    .post(&mcp_url)
                    .bearer_auth(caller)
                    .header("x-jait-session-id", session["id"].as_str().unwrap())
                    .json(&json!({"jsonrpc":"2.0","id":2,"method":"tools/call",
                    "params":{"name":"messenger_status","arguments":{}}}))
            } else {
                client.post(format!("{}/api/tools/execute", gateway.base))
                .bearer_auth(caller).json(&json!({
                    "tool":tool, "sessionId":session["id"], "input":input, "consentTimeoutMs":8000,
                }))
            };
        let running = tokio::spawn(async move { request.send().await.unwrap() });
        let consent_id = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let pending: Value = client
                    .get(format!("{}/api/consent/pending", gateway.base))
                    .bearer_auth(caller)
                    .send()
                    .await
                    .unwrap()
                    .error_for_status()
                    .unwrap()
                    .json()
                    .await
                    .unwrap();
                if let Some(id) = pending["requests"]
                    .as_array()
                    .and_then(|requests| requests.first())
                    .and_then(|request| request["id"].as_str())
                {
                    break id.to_owned();
                }
                assert!(
                    !running.is_finished(),
                    "{tool} returned before requesting consent"
                );
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("{tool} must request consent"));
        assert_eq!(create_room_calls.load(Ordering::SeqCst), creates_before);
        client
            .post(format!("{}/api/consent/{consent_id}/approve", gateway.base))
            .bearer_auth(caller)
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
        let result: Value = running
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        let result = if mcp {
            assert_eq!(result["result"]["isError"], !enabled, "{result}");
            serde_json::from_str(result["result"]["content"][0]["text"].as_str().unwrap()).unwrap()
        } else {
            result
        };
        assert_eq!(result["ok"], enabled && !corrupt_media, "{result}");
        let page_links = json!([{"pageId":"messenger","title":"Messenger","href":"/messenger"}]);
        assert_eq!(result["data"]["pageLinks"], page_links, "{result}");
        if corrupt_media {
            assert_eq!(result["data"], json!({"pageLinks":page_links}), "{result}");
            assert!(!gateway.directory.join(".jait/artifacts/messenger").exists());
        } else if enabled && tool == "messenger.open" {
            assert_eq!(result["data"]["roomId"], "!server-generated:local");
            assert_eq!(create_room_calls.load(Ordering::SeqCst), creates_before + 1);
            assert_messenger_event(&mut owner_socket, event).await;
        } else if enabled && tool == "messenger.attachment" {
            let path = Path::new(result["data"]["path"].as_str().unwrap());
            assert_eq!(
                path.parent(),
                Some(
                    gateway
                        .directory
                        .join(".jait/artifacts/messenger")
                        .as_path()
                )
            );
            assert_eq!(path.extension().unwrap(), "jpg");
            assert_eq!(std::fs::read(path).unwrap(), artwork[3]);
            assert_eq!(result["data"]["name"], "Hello matrix deploy photo");
            assert_eq!(result["data"]["mime"], "image/jpeg");
            assert_eq!(result["data"]["image"], true);
            assert_eq!(result["data"]["size"], artwork[3].len());
            for private_field in ["base64", "url", "file"] {
                assert!(result["data"].get(private_field).is_none());
            }
        } else if enabled {
            assert_eq!(result["data"]["status"], "ready");
            assert_eq!(result["data"]["userId"], "@alice:local");
            assert!(result["data"].get("accessToken").is_none());
            assert!(!result.to_string().contains("syt_mock_matrix_token"));
        } else {
            assert_eq!(create_room_calls.load(Ordering::SeqCst), creates_before);
            assert_eq!(result["data"], json!({"pageLinks":page_links}), "{result}");
            if tool == "messenger.attachment" {
                assert!(!gateway.directory.join(".jait/artifacts/messenger").exists());
            }
        }
    }

    for (caller, command, status, error) in [
        (&owner, "messenger.status", "completed", None),
        (
            &other,
            "messenger.status",
            "failed",
            Some("Enable Allow assistant access in Messenger Connections."),
        ),
        (
            &owner,
            "messenger.rooms",
            "failed",
            Some("Tool is disabled in user settings"),
        ),
    ] {
        let job: Value = client
            .post(format!("{}/api/jobs", gateway.base))
            .bearer_auth(caller)
            .json(
                &json!({"name":"Scheduled Messenger test","cron_expression":"0 3 * * *",
                "enabled":false,"payload":{"command":command,"args":{}}}),
            )
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(job.get("execution_review").is_none(), "{job}");
        let run: Value = client
            .post(format!(
                "{}/api/jobs/{}/trigger",
                gateway.base,
                job["id"].as_str().unwrap(),
            ))
            .bearer_auth(caller)
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(run["status"], status, "{run}");
        assert_eq!(run["error"], json!(error), "{run}");
        if error.is_none() {
            let result: Value = serde_json::from_str(run["result"].as_str().unwrap()).unwrap();
            assert_eq!(result["status"], "ready", "{run}");
            assert_eq!(result["userId"], "@alice:local", "{run}");
        } else {
            assert!(run["result"].is_null(), "{run}");
        }
        assert!(!run.to_string().contains("syt_mock_matrix_token"));
    }

    let send_cmd: Value = client
        .post(format!("{}/api/messenger/command", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({ "action": "send", "roomId": "!room1:local", "text": "shipped!" }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(send_cmd["ok"], true);
    assert_messenger_event(&mut owner_socket, event).await;
    let sent_event_id = send_cmd["eventId"].as_str().unwrap().to_owned();

    let command_url = format!("{}/api/messenger/command", gateway.base);
    for (caller, target) in [(&owner, "$bob-text"), (&other, sent_event_id.as_str())] {
        let denied = client
            .post(&command_url)
            .bearer_auth(caller)
            .json(
                &json!({"action":"edit","roomId":"!room1:local","eventId":target,"text":"denied"}),
            )
            .send()
            .await
            .unwrap();
        assert_eq!(denied.status(), 400);
    }
    let edited: Value = client.post(&command_url).bearer_auth(&owner)
        .json(&json!({"action":"edit","roomId":"!room1:local","eventId":sent_event_id,"text":"corrected"}))
        .send().await.unwrap().error_for_status().unwrap().json().await.unwrap();
    assert_eq!(edited, json!({"ok":true,"eventId":"$own-edit"}));
    assert_messenger_event(&mut owner_socket, event).await;
    let results: Value = client
        .get(format!(
            "{}/api/messenger/search?query=corrected",
            gateway.base
        ))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let results = results["results"].as_array().unwrap();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0]["message"]["id"], sent_event_id);
    assert_eq!(results[0]["message"]["body"], "corrected");
    assert_eq!(results[0]["message"]["edited"], true);
    assert_eq!(results[0]["message"]["own"], true);

    let react =
        json!({"action":"react", "roomId":"!room1:local", "eventId":sent_event_id, "key":"👍"});
    let reaction_snapshot = async || {
        let snapshot: Value = client
            .get(&selected_room_url)
            .bearer_auth(&owner)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        let messages = snapshot["snapshot"]["messages"].as_array().unwrap();
        assert!(!messages.iter().any(|message| message["id"] == "$reaction1"));
        messages.iter().find(|m| m["id"] == sent_event_id).unwrap()["reactions"].clone()
    };
    for (caller, args) in [
        (&other, react.clone()),
        (
            &owner,
            json!({"action":"react","roomId":"!room1:local","eventId":"$missing","key":"👍"}),
        ),
        (
            &owner,
            json!({"action":"react","roomId":"!room1:local","eventId":"$own-edit","key":"👍"}),
        ),
        (
            &owner,
            json!({"action":"react","roomId":"!encrypted:local","eventId":"$search-encrypted","key":"👍"}),
        ),
    ] {
        let denied = client
            .post(&command_url)
            .bearer_auth(caller)
            .json(&args)
            .send()
            .await
            .unwrap();
        assert_eq!(denied.status(), 400);
    }
    assert_eq!(reactions.load(Ordering::SeqCst), 0);
    for (expected, projected) in [
        (
            json!({"ok":true,"eventId":"$reaction1"}),
            json!([{"key":"👍","count":1,"own":true,"senders":["@alice:local"]}]),
        ),
        (json!({"ok":true}), json!([])),
    ] {
        let result: Value = client
            .post(&command_url)
            .bearer_auth(&owner)
            .json(&react)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(result, expected);
        assert_messenger_event(&mut owner_socket, event).await;
        assert_eq!(reaction_snapshot().await, projected);
        let hits: Value = client
            .get(format!("{messenger_url}/search?query=corrected"))
            .bearer_auth(&owner)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(hits["results"][0]["message"]["reactions"], projected);
    }
    for _ in 0..2 {
        let rejected = client
            .post(&command_url)
            .bearer_auth(&owner)
            .json(&react)
            .send()
            .await
            .unwrap();
        assert_eq!(rejected.status(), 400);
        assert_eq!(reaction_snapshot().await, json!([]));
    }
    assert_eq!(reactions.load(Ordering::SeqCst), 4);

    let earlier = json!({"action": "earlier", "roomId": "!room1:local"});
    let foreign_earlier = client
        .post(&command_url)
        .bearer_auth(&other)
        .json(&earlier)
        .send()
        .await
        .unwrap();
    assert_eq!(foreign_earlier.status(), reqwest::StatusCode::BAD_REQUEST);
    assert_eq!(history_calls.load(Ordering::SeqCst), 0);
    for _ in 0..2 {
        let result: Value = client
            .post(&command_url)
            .bearer_auth(&owner)
            .json(&earlier)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(result, json!({"ok": true}));
    }
    assert_eq!(history_calls.load(Ordering::SeqCst), 2);
    for _ in 0..2 {
        assert_messenger_event(&mut owner_socket, event).await;
    }
    let snapshot: Value = client
        .get(&selected_room_url)
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(snapshot["snapshot"]["hasEarlier"], false);
    let messages = snapshot["snapshot"]["messages"].as_array().unwrap();
    assert_eq!(messages[0]["id"], "$history-older");
    assert_eq!(messages[1]["id"], "$history-newer");
    assert_eq!(
        messages
            .iter()
            .filter(|message| message["id"] == "$search-0")
            .count(),
        1
    );

    delay_sync.store(true, Ordering::SeqCst);
    tokio::time::timeout(Duration::from_secs(5), sync_delayed.notified())
        .await
        .expect("the old session must have a sync in flight");

    // DELETE /api/messenger -> disconnects and calls Matrix logout
    let disc: Value = client
        .delete(format!("{}/api/messenger", gateway.base))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(disc["snapshot"]["status"], "disconnected");
    assert_eq!(disc["snapshot"]["session"], Value::Null);
    assert_eq!(disc["snapshot"]["messages"], json!([]));
    assert_messenger_event(&mut owner_socket, event).await;
    client
        .post(&messenger_url)
        .bearer_auth(&owner)
        .json(&credentials)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    assert_messenger_event(&mut owner_socket, event).await;
    let sync_before_release = sync_calls.load(Ordering::SeqCst);
    release_sync.notify_one();
    tokio::time::timeout(Duration::from_secs(5), async {
        while sync_calls.load(Ordering::SeqCst) == sync_before_release {
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    })
    .await
    .expect("the next sync must run after the old response arrives");
    // Disconnect ended the first grant. A different owner cannot re-enable it.
    assert_eq!(disc["snapshot"]["assistantAccess"], false);
    let opt_in = |token: &str| {
        client
            .post(format!("{messenger_url}/command"))
            .bearer_auth(token)
            .json(&json!({ "action": "assistantAccess", "enabled": true }))
            .send()
    };
    assert_eq!(opt_in(&other).await.unwrap().status(), 400);
    let snapshot: Value = client
        .get(&selected_room_url)
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        snapshot["snapshot"]["messages"]
            .as_array()
            .unwrap()
            .iter()
            .all(|message| message["id"] != "$stale-sync")
    );
    assert!(
        tokio::time::timeout(
            Duration::from_millis(220),
            next_messenger_event(&mut owner_socket, event),
        )
        .await
        .is_err(),
        "the old sync must not trigger a refresh for the replacement session"
    );
    assert!(
        tokio::time::timeout(
            Duration::from_millis(220),
            next_messenger_event(&mut other_socket, event),
        )
        .await
        .is_err(),
        "another signed-in user must not receive the owner's Messenger events"
    );
    assert!(logout_calls.load(Ordering::SeqCst) >= 1);
    assert!(sync_calls.load(Ordering::SeqCst) >= 2);
    assert!(presence_calls.load(Ordering::SeqCst) >= 2);

    assert_eq!(snapshot["snapshot"]["assistantAccess"], false);
    // The later restart must restore only this session's explicit grant.
    let enabled: Value = opt_in(&owner)
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(enabled["ok"], true);
    assert_eq!(enabled["assistantAccess"], true);
    assert_messenger_event(&mut owner_socket, event).await;

    let teams_avatar = |token: &str| {
        client
            .post(&avatar_url)
            .bearer_auth(token)
            .json(&json!({"roomId": "!teams:local", "eventId": "$teams-event", "kind": "room"}))
            .send()
    };
    assert_eq!(teams_avatar(&other).await.unwrap().status(), 404);
    assert_eq!(teams_profiles.load(Ordering::SeqCst), 0);
    let collage = assert_notification_jpeg(teams_avatar(&owner).await.unwrap(), (192, 192))
        .await
        .to_rgb8();
    let red = collage.get_pixel(48, 96);
    let blue = collage.get_pixel(144, 96);
    assert!(red[0] > red[2] + 30, "alpha sorts into the left tile");
    assert!(blue[2] > blue[0] + 100, "Beta sorts into the right tile");
    assert_eq!(teams_profiles.load(Ordering::SeqCst), 1);

    sync_phase.store(1, Ordering::SeqCst);
    assert_messenger_event(&mut owner_socket, event).await;
    assert_notification_jpeg(teams_avatar(&owner).await.unwrap(), (192, 96)).await;
    assert_eq!(teams_profiles.load(Ordering::SeqCst), 1);

    sync_phase.store(2, Ordering::SeqCst);
    assert_messenger_event(&mut owner_socket, event).await;
    assert_notification_jpeg(teams_avatar(&owner).await.unwrap(), (192, 192)).await;
    assert_eq!(teams_profiles.load(Ordering::SeqCst), 2);

    sync_phase.store(3, Ordering::SeqCst);
    assert_messenger_event(&mut owner_socket, event).await;
    assert_eq!(teams_avatar(&owner).await.unwrap().status(), 404);
    assert_eq!(teams_profiles.load(Ordering::SeqCst), 2);

    assert_notification_jpeg(notification_image(&owner).await.unwrap(), (384, 256)).await;
    sync_phase.store(4, Ordering::SeqCst);
    assert_messenger_event(&mut owner_socket, event).await;
    for event_id in ["$ev1", "$redacted-original", "$late-redaction"] {
        let preview = client
            .post(&notification_image_url)
            .bearer_auth(&owner)
            .json(&json!({"roomId": "!room1:local", "eventId": event_id}))
            .send()
            .await
            .unwrap();
        assert_eq!(preview.status(), 404, "redacted preview {event_id}");
        assert_eq!(preview.headers()["cache-control"], "no-store");
        assert_eq!(sender_avatar(&owner, event_id).await.unwrap().status(), 404);
        assert_eq!(room_avatar(event_id).await.unwrap().status(), 404);
    }
    let other_room_preview = client
        .post(&notification_image_url)
        .bearer_auth(&owner)
        .json(&json!({"roomId": "!other:local", "eventId": "$ev1"}))
        .send()
        .await
        .unwrap();
    assert_notification_jpeg(other_room_preview, (384, 256)).await;

    sync_phase.store(5, Ordering::SeqCst);
    assert_messenger_event(&mut owner_socket, event).await;
    assert_eq!(notification_image(&owner).await.unwrap().status(), 404);
    let snapshot: Value = client
        .get(&selected_room_url)
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let messages = snapshot["snapshot"]["messages"].as_array().unwrap();
    assert!(
        messages
            .iter()
            .any(|message| message["id"] == "$after-redaction")
    );
    assert!(messages.iter().all(|message| message["id"] != "$ev1"));

    let pending_send = client
        .post(format!("{}/api/messenger/command", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({"action": "send", "roomId": "!room1:local", "text": "Redacted before acknowledgement"}));
    let pending_send = tokio::spawn(pending_send.send());
    tokio::time::timeout(Duration::from_secs(5), send_started.notified())
        .await
        .expect("Matrix received the outbound send");
    sync_phase.store(6, Ordering::SeqCst);
    assert_messenger_event(&mut owner_socket, event).await;
    release_send.notify_one();
    pending_send
        .await
        .unwrap()
        .unwrap()
        .error_for_status()
        .unwrap();

    let snapshot: Value = client
        .get(&selected_room_url)
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let messages = snapshot["snapshot"]["messages"].as_array().unwrap();
    assert!(
        messages
            .iter()
            .all(|message| message["id"] != "$redacted-send")
    );
    let original = messages
        .iter()
        .find(|message| message["id"] == "$bob-text")
        .unwrap();
    assert_eq!(original["body"], "Older replacement");

    // The edit itself or its target can disappear before the acknowledgement.
    for (phase, text, id) in [
        (1, "Removed edit", "$pending-edit"),
        (2, "Removed original", "$replacement"),
    ] {
        let edit = client.post(&command_url).bearer_auth(&owner).json(&json!({
            "action":"edit", "roomId":"!room1:local", "eventId":"$edit-target", "text":text
        }));
        let pending = tokio::spawn(edit.send());
        tokio::time::timeout(Duration::from_secs(5), send_started.notified())
            .await
            .expect("Matrix received the edit");
        edit_redaction.store(phase, Ordering::SeqCst);
        assert_messenger_event(&mut owner_socket, event).await;
        release_send.notify_one();
        let reply = pending.await.unwrap().unwrap().error_for_status().unwrap();
        assert_eq!(
            reply.json::<Value>().await.unwrap(),
            json!({"ok":true, "eventId":id})
        );
        let snapshot: Value = client
            .get(&selected_room_url)
            .bearer_auth(&owner)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        let messages = snapshot["snapshot"]["messages"].as_array().unwrap();
        assert!(messages.iter().all(|message| message["id"] != id));
        let target = messages
            .iter()
            .find(|message| message["id"] == "$edit-target");
        if phase == 1 {
            assert_eq!(target.unwrap()["body"], "Before edit");
        } else {
            assert!(target.is_none());
        }
    }

    let wait_for_room = |room_id: &'static str, name: &'static str| {
        let client = &client;
        let messenger_url = &messenger_url;
        let owner = &owner;
        async move {
            tokio::time::timeout(Duration::from_secs(5), async {
                loop {
                    let response: Value = client
                        .get(messenger_url)
                        .bearer_auth(owner)
                        .send()
                        .await
                        .unwrap()
                        .error_for_status()
                        .unwrap()
                        .json()
                        .await
                        .unwrap();
                    if let Some(room) = response["snapshot"]["rooms"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .find(|room| room["id"] == room_id && room["name"] == name)
                    {
                        break room.clone();
                    }
                    tokio::time::sleep(Duration::from_millis(30)).await;
                }
            })
            .await
            .unwrap_or_else(|_| panic!("Matrix sync did not apply room {room_id} ({name})"))
        }
    };
    sync_phase.store(7, Ordering::SeqCst);
    wait_for_room("!room1:local", "Engineering Direct").await;
    let open = |token, matrix_user| {
        client
            .post(&command_url)
            .bearer_auth(token)
            .json(&json!({"action": "open", "userId": matrix_user}))
            .send()
    };
    assert_eq!(
        open(&other, "@carol:local").await.unwrap().status(),
        reqwest::StatusCode::BAD_REQUEST
    );
    let reused: Value = open(&owner, "@bob:local")
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(reused, json!({"ok": true, "roomId": "!room1:local"}));
    assert_eq!(create_room_calls.load(Ordering::SeqCst), 1);
    assert_messenger_event(&mut owner_socket, event).await;
    let created: Value = open(&owner, "@carol:local")
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        created,
        json!({"ok": true, "roomId": "!server-generated:local"})
    );
    assert_eq!(create_room_calls.load(Ordering::SeqCst), 2);
    assert_messenger_event(&mut owner_socket, event).await;

    let send_to_created = || {
        client.post(&command_url)
        .bearer_auth(&owner)
        .json(&json!({"action":"send","roomId":"!server-generated:local","text":"Private message"}))
        .send()
    };
    assert_eq!(send_to_created().await.unwrap().status(), 400);
    show_created_room.store(true, Ordering::SeqCst);
    let created = wait_for_room("!server-generated:local", "Carol").await;
    assert_eq!(created["encrypted"], true);
    assert_eq!(created["membership"], "join");
    let selected: Value = client
        .get(format!(
            "{messenger_url}?roomId=%21server-generated%3Alocal"
        ))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let snapshot = &selected["snapshot"];
    assert_eq!(snapshot["selectedRoomId"], "!server-generated:local");
    assert_eq!(send_to_created().await.unwrap().status(), 400);
    assert_eq!(unrelated_sends.load(Ordering::SeqCst), 0);

    let hide_command = |token, action| {
        client
            .post(&command_url)
            .bearer_auth(token)
            .json(&json!({"action":action,"roomId":"!server-generated:local"}))
            .send()
    };
    let read_hidden = || async {
        let result: Value = client
            .get(&messenger_url)
            .bearer_auth(&owner)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        result["snapshot"]["rooms"]
            .as_array()
            .unwrap()
            .iter()
            .find(|room| room["id"] == "!server-generated:local")
            .unwrap()["hidden"]
            .clone()
    };
    assert_eq!(hide_command(&other, "hide").await.unwrap().status(), 400);
    assert_eq!(hidden_writes.load(Ordering::SeqCst), 0);
    for (action, hidden) in [("hide", true), ("unhide", false)] {
        assert_eq!(hide_command(&owner, action).await.unwrap().status(), 200);
        assert_messenger_event(&mut owner_socket, event).await;
        assert_eq!(read_hidden().await, hidden);
    }
    assert_eq!(hide_command(&owner, "hide").await.unwrap().status(), 400);
    assert_eq!(read_hidden().await, false);
    assert_eq!(hidden_writes.load(Ordering::SeqCst), 3);
    hide_remotely.store(true, Ordering::SeqCst);
    tokio::time::timeout(Duration::from_secs(5), async {
        while read_hidden().await != true {
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    })
    .await
    .expect("Matrix sync applied the remote hidden flag");

    let read_command = |token, body: Value| {
        client
            .post(&command_url)
            .bearer_auth(token)
            .json(&body)
            .send()
    };
    let room_marked_unread = || async {
        let result: Value = client
            .get(&messenger_url)
            .bearer_auth(&owner)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        let room = result["snapshot"]["rooms"]
            .as_array()
            .unwrap()
            .iter()
            .find(|room| room["id"] == "!room1:local")
            .unwrap();
        room["markedUnread"].as_bool().unwrap()
    };
    let unread_command = json!({"action":"unread","roomId":"!room1:local"});
    let read_specific =
        |event_id| json!({"action":"read","roomId":"!room1:local","eventId":event_id});
    assert_eq!(
        read_command(&other, unread_command.clone())
            .await
            .unwrap()
            .status(),
        400
    );
    assert_eq!(
        read_command(&owner, read_specific("$missing"))
            .await
            .unwrap()
            .status(),
        400
    );
    assert_eq!(read_marker_posts.load(Ordering::SeqCst), 0);
    assert_eq!(marked_unread_writes.load(Ordering::SeqCst), 0);

    assert_eq!(
        read_command(&owner, unread_command).await.unwrap().status(),
        200
    );
    assert_messenger_event(&mut owner_socket, event).await;
    assert!(room_marked_unread().await);
    assert_eq!(
        read_command(&owner, read_specific("$search-1"))
            .await
            .unwrap()
            .status(),
        400
    );
    assert_eq!(read_marker_posts.load(Ordering::SeqCst), 1);
    assert_eq!(marked_unread_writes.load(Ordering::SeqCst), 1);
    assert_eq!(
        read_command(&owner, read_specific("$search-1"))
            .await
            .unwrap()
            .status(),
        400
    );
    assert_eq!(read_marker_posts.load(Ordering::SeqCst), 2);
    assert_eq!(marked_unread_writes.load(Ordering::SeqCst), 2);
    assert!(room_marked_unread().await);

    for id in ["$search-1", "$search-0"] {
        assert_eq!(
            read_command(&owner, read_specific(id))
                .await
                .unwrap()
                .status(),
            200
        );
        assert_messenger_event(&mut owner_socket, event).await;
    }
    let empty_room = json!({"action":"read","roomId":"!server-generated:local"});
    assert_eq!(
        read_command(&owner, empty_room).await.unwrap().status(),
        200
    );
    assert_messenger_event(&mut owner_socket, event).await;
    assert_eq!(read_marker_posts.load(Ordering::SeqCst), 2);
    assert_eq!(marked_unread_writes.load(Ordering::SeqCst), 5);
    assert!(!room_marked_unread().await);
    mark_remotely.store(true, Ordering::SeqCst);
    tokio::time::timeout(Duration::from_secs(5), async {
        while !room_marked_unread().await {
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    })
    .await
    .expect("Matrix sync applied the remote unread flag");

    for (phase, name, expected) in [
        (1, "Unread phase 1", 2),
        (2, "Unread phase 2", 2),
        (3, "Unread phase 3", 1),
        (4, "Unread phase 4", 0),
    ] {
        unread_projection_phase.store(phase, Ordering::SeqCst);
        let room = wait_for_room("!unread:local", name).await;
        assert_eq!(
            room["unread"], expected,
            "unread counts in sync phase {phase}"
        );
        assert_eq!(room["markedUnread"], false);
        if phase == 3 {
            let read = json!({"action":"read","roomId":"!unread:local","eventId":"$first-unread"});
            assert_eq!(read_command(&owner, read).await.unwrap().status(), 200);
            assert_eq!(projection_read_posts.load(Ordering::SeqCst), 0);
        }
    }
    let read_whole_room = json!({"action":"read","roomId":"!unread:local"});
    assert_eq!(
        read_command(&owner, read_whole_room)
            .await
            .unwrap()
            .status(),
        200
    );
    assert_eq!(projection_read_posts.load(Ordering::SeqCst), 1);

    let image = json!({
        "action":"attachment", "roomId":"!room1:local", "name":"review & image.png",
        "mime":"image/png", "caption":"  Caption  ", "viewOnce":true, "data":"SmFpdCBhdHRhY2htZW50",
    });
    let mut invited_room = image.clone();
    invited_room["roomId"] = json!("!invited:local");
    assert_eq!(
        read_command(&owner, invited_room).await.unwrap().status(),
        400
    );
    let mut encrypted_room = image.clone();
    encrypted_room["roomId"] = json!("!encrypted:local");
    for (token, command) in [(&other, image.clone()), (&owner, encrypted_room)] {
        assert_eq!(read_command(token, command).await.unwrap().status(), 400);
    }
    assert_eq!(attachment_uploads.load(Ordering::SeqCst), 0);
    let file = json!({
        "action":"attachment", "roomId":"!room1:local", "name":"document.txt", "mime":"",
        "data":"SmFpdCBhdHRhY2htZW50",
    });
    for (command, event_id) in [(image.clone(), "$uploaded-image"), (file, "$uploaded-file")] {
        let result: Value = read_command(&owner, command)
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(result["eventId"], event_id);
    }
    assert_eq!(read_command(&owner, image).await.unwrap().status(), 400);
    assert_eq!(attachment_uploads.load(Ordering::SeqCst), 3);
    let selected: Value = client
        .get(&selected_room_url)
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let messages = selected["snapshot"]["messages"].as_array().unwrap();
    let sent_file = messages
        .iter()
        .find(|msg| msg["id"] == "$uploaded-file")
        .unwrap();
    assert_eq!(
        sent_file["attachment"],
        json!({
            "url":"mxc://local/uploaded-file", "name":"document.txt", "mime":"application/octet-stream", "image":false, "size":15.0,
        })
    );
    let sent_image = messages
        .iter()
        .find(|msg| msg["id"] == "$uploaded-image")
        .unwrap();
    assert_eq!(sent_image["body"], "Caption");
    assert_eq!(sent_image["attachment"]["name"], "review & image.png");
    assert_eq!(sent_image["attachment"]["image"], true);
    let media: Value = client
        .post(format!("{messenger_url}/media"))
        .bearer_auth(&owner)
        .json(&json!({"url": "mxc://local/uploaded-file"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(media["data"], "SmFpdCBhdHRhY2htZW50");

    assert_eq!(
        membership(&owner, "remove", "!unknown:local")
            .await
            .unwrap()
            .status(),
        400
    );
    assert_eq!(
        membership(&owner, "remove", "!room1:local")
            .await
            .unwrap()
            .status(),
        400
    );
    assert_eq!(engineering_membership().await, Some(json!("join")));
    assert_eq!(
        membership(&owner, "remove", "!room1:local")
            .await
            .unwrap()
            .status(),
        400
    );
    assert_eq!(engineering_membership().await, Some(json!("leave")));
    assert_eq!(notification_image(&owner).await.unwrap().status(), 404);
    assert_eq!(
        membership(&owner, "remove", "!room1:local")
            .await
            .unwrap()
            .status(),
        200
    );
    assert_eq!(engineering_membership().await, None);
    assert_eq!(
        membership(&owner, "join", "!invited:local")
            .await
            .unwrap()
            .status(),
        200
    );
    let invited = wait_for_room("!invited:local", "Pending invitation").await;
    assert_eq!(invited["membership"], "invite");
    sync_phase.store(8, Ordering::SeqCst);
    let accepted = wait_for_room("!invited:local", "Accepted invitation").await;
    assert_eq!(accepted["membership"], "join");
    assert_eq!(accepted["preview"], "No messages yet");

    let declined = wait_for_room("!declined:local", "Decline invitation").await;
    assert_eq!(declined["membership"], "invite");
    assert_eq!(
        membership(&owner, "leave", "!declined:local")
            .await
            .unwrap()
            .status(),
        200
    );
    let snapshot: Value = client
        .get(&messenger_url)
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        snapshot["snapshot"]["rooms"]
            .as_array()
            .unwrap()
            .iter()
            .all(|room| room["id"] != "!declined:local")
    );

    let requests = membership_requests.lock().unwrap().clone();
    assert_eq!(
        requests
            .iter()
            .map(|(action, room)| (action.as_str(), room.as_str()))
            .collect::<Vec<_>>(),
        [
            ("leave", "!room1:local"),
            ("join", "!reject:local"),
            ("join", "!room1:local"),
            ("leave", "!room1:local"),
            ("leave", "!room1:local"),
            ("forget", "!room1:local"),
            ("forget", "!room1:local"),
            ("join", "!invited:local"),
            ("leave", "!declined:local"),
        ]
    );

    sync_phase.store(9, Ordering::SeqCst);
    tokio::time::timeout(Duration::from_secs(12), async {
        while teams_joins.lock().unwrap().len() < 3 {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("Teams join queue should finish after the Matrix rate limit");
    // Repeated invite state must neither duplicate a completed join nor widen eligibility.
    tokio::time::sleep(Duration::from_millis(1200)).await;
    let joins = teams_joins.lock().unwrap().clone();
    assert_eq!(
        joins
            .iter()
            .map(|(room, _)| room.as_str())
            .collect::<Vec<_>>(),
        [
            "!teams-first:local",
            "!teams-first:local",
            "!teams-second:local"
        ]
    );
    assert!(joins[1].1.duration_since(joins[0].1) >= Duration::from_millis(1500));
    assert!(joins[2].1.duration_since(joins[1].1) >= Duration::from_secs(1));
    assert!(
        membership_requests.lock().unwrap()[requests.len()..]
            .iter()
            .all(|(action, room)| action == "join"
                && matches!(room.as_str(), "!teams-first:local" | "!teams-second:local"))
    );

    let wait_for_sync_status = async |url: &str, expected: &str| {
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let response: Value = client
                    .get(url)
                    .bearer_auth(&owner)
                    .send()
                    .await
                    .unwrap()
                    .error_for_status()
                    .unwrap()
                    .json()
                    .await
                    .unwrap();
                if response["snapshot"]["status"] == expected {
                    return response;
                }
                tokio::time::sleep(Duration::from_millis(30)).await;
            }
        })
        .await
        .expect("Matrix snapshot should reflect sync readiness")
    };
    let typing_url = format!("{messenger_url}?roomId=%21typing%3Alocal");
    let read_typing = async |token: &str| -> Value {
        client
            .get(&typing_url)
            .bearer_auth(token)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<Value>()
            .await
            .unwrap()["snapshot"]
            .clone()
    };
    let typing_names = json!([
        "Bob Typing",
        "@eve:local",
        "@may:local",
        "@lee:local",
        "@uma:local"
    ]);
    let wait_for_typing = async || {
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let snapshot = read_typing(&owner).await;
                if snapshot["typing"] == typing_names {
                    return snapshot;
                }
                tokio::time::sleep(Duration::from_millis(30)).await;
            }
        })
        .await
        .expect("the short WhatsApp pulse should be visible")
    };
    let mut typing_owner_socket = open_messenger_socket(gateway.port, &owner).await;
    let mut typing_other_socket = open_messenger_socket(gateway.port, &other).await;
    publish_typing.store(true, Ordering::SeqCst);
    let typing_snapshot = wait_for_typing().await;
    let typing_room = typing_snapshot["rooms"]
        .as_array()
        .unwrap()
        .iter()
        .find(|room| room["id"] == "!typing:local")
        .unwrap();
    assert_eq!(typing_room["service"], "WhatsApp");
    assert_eq!(typing_room["network"], "Primary account");
    assert_eq!(typing_room["name"], "Bob Typing");
    assert_eq!(typing_room["topic"], "Status updates from your contacts");
    assert_eq!(typing_room["status"], true);
    assert_eq!(typing_room["kind"], "status");
    let mut typing_peer = typing_room["peer"]
        .as_object()
        .unwrap_or_else(|| panic!("the bridged room should expose its peer: {typing_room}"))
        .clone();
    let last_active_ago = typing_peer
        .remove("lastActiveAgo")
        .and_then(|value| value.as_f64());
    assert_eq!(last_active_ago, Some(42.0));
    assert_eq!(
        Value::Object(typing_peer),
        json!({"userId": "@bob:local", "name": "Bob Typing", "presence": "unknown"})
    );
    assert_eq!(typing_room["typing"], typing_names);
    assert_eq!(typing_snapshot["messages"][0]["id"], "$typing-message");
    assert!(
        typing_snapshot["messages"][0]
            .get("senderPresence")
            .is_none()
    );
    assert_eq!(read_typing(&other).await["typing"], json!([]));
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            next_messenger_event(&mut typing_owner_socket, event).await;
            let snapshot = read_typing(&owner).await;
            if snapshot["typing"] == json!([]) {
                let room = snapshot["rooms"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|room| room["id"] == "!typing:local")
                    .unwrap();
                assert!(room.get("typing").is_none());
                break;
            }
        }
    })
    .await
    .expect("typing expiry should notify the room owner");
    let matrix_snapshot: Value = client
        .get(format!("{messenger_url}?roomId=%21matrix-presence%3Alocal"))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let matrix_message = &matrix_snapshot["snapshot"]["messages"][0];
    assert_eq!(matrix_message["id"], "$matrix-presence-message");
    assert_eq!(matrix_message["senderPresence"], "offline");
    let peer_url = format!("{messenger_url}?roomId=%21presence-probe%3Alocal");
    let read_peer = async |token: &str| -> Value {
        client
            .get(&peer_url)
            .bearer_auth(token)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<Value>()
            .await
            .unwrap()["snapshot"]
            .clone()
    };
    let other_peer_snapshot = read_peer(&other).await;
    assert_eq!(other_peer_snapshot["status"], "disconnected");
    assert_eq!(other_peer_snapshot["assistantAccess"], false);
    assert_eq!(other_peer_snapshot["messages"], json!([]));
    let owner_peer_snapshot = read_peer(&owner).await;
    assert_eq!(
        owner_peer_snapshot["messages"][0]["id"],
        "$presence-message"
    );
    assert!(
        owner_peer_snapshot["messages"][0]
            .get("senderPresence")
            .is_none()
    );
    tokio::time::timeout(Duration::from_secs(5), async {
        while peer_presence_calls.load(Ordering::SeqCst) == 0 {
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    })
    .await
    .expect("the owner's selected room should start a presence probe");
    assert!(
        read_peer(&owner).await["messages"][0]
            .get("senderPresence")
            .is_none()
    );
    pause_peer_presence.notify_one();
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let snapshot = read_peer(&owner).await;
            if snapshot["messages"][0]["senderPresence"] == "online" {
                let room = snapshot["rooms"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|room| room["id"] == "!presence-probe:local")
                    .unwrap();
                assert_eq!(room["peer"]["lastActiveAgo"].as_f64(), Some(17.0));
                break;
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    })
    .await
    .expect("the direct Matrix presence probe should update the selected timeline");
    assert_eq!(peer_presence_calls.load(Ordering::SeqCst), 1);
    assert!(
        tokio::time::timeout(
            Duration::from_millis(150),
            next_messenger_event(&mut typing_other_socket, event)
        )
        .await
        .is_err()
    );

    publish_typing.store(true, Ordering::SeqCst);
    wait_for_typing().await;
    sync_phase.store(10, Ordering::SeqCst);
    let interrupted = wait_for_sync_status(&typing_url, "reconnecting").await;
    assert_eq!(interrupted["snapshot"]["typing"], json!([]));
    assert_eq!(
        interrupted["snapshot"]["error"],
        "Matrix connection interrupted. The gateway is retrying."
    );
    sync_phase.store(9, Ordering::SeqCst);
    let recovered = wait_for_sync_status(&messenger_url, "ready").await;
    assert_eq!(recovered["snapshot"]["assistantAccess"], true);
    assert!(recovered["snapshot"]["error"].is_null());

    gateway.child.kill().unwrap();
    gateway.child.wait().unwrap();
    sync_phase.store(11, Ordering::SeqCst);
    let restarted = Gateway::spawn_in(gateway.directory.clone(), &gateway_env).await;
    let restarted_url = format!("{}/api/messenger", restarted.base);
    let awaiting = wait_for_sync_status(&restarted_url, "reconnecting").await;
    assert_eq!(awaiting["snapshot"]["session"]["userId"], "@alice:local");
    assert_eq!(awaiting["snapshot"]["assistantAccess"], true);
    assert!(awaiting["snapshot"]["error"].is_null());
    let cached = client
        .get(format!("{restarted_url}?roomId=%21encrypted%3Alocal"))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(cached.contains("$hidden-parent-reply"));
    assert!(!cached.contains("Excluded Matrix reference"));
    assert!(!cached.contains("\"id\":\"$plaintext-reference\""));
    sync_phase.store(9, Ordering::SeqCst);
    release_restart_sync.notify_one();
    wait_for_sync_status(&restarted_url, "ready").await;

    hs_task.abort();
}

type MessengerSocket = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;

async fn open_messenger_socket(port: u16, token: &str) -> MessengerSocket {
    let mut request = format!("ws://127.0.0.1:{port}/ws?token={token}")
        .into_client_request()
        .unwrap();
    request.headers_mut().insert(
        "origin",
        HeaderValue::from_str(&format!("http://127.0.0.1:{port}")).unwrap(),
    );
    let (mut socket, _) = connect_async(request).await.expect("connect ws");
    socket
        .send(Message::Ping(b"ready".as_slice().into()))
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Message::Pong(data) = socket.next().await.unwrap().unwrap() {
                assert_eq!(data.as_ref(), b"ready");
                break;
            }
        }
    })
    .await
    .expect("WebSocket must be ready before starting Teams reauthentication");
    socket
}

async fn next_messenger_event(socket: &mut MessengerSocket, kind: &str) -> Value {
    loop {
        if let Message::Text(text) = socket.next().await.unwrap().unwrap() {
            let event: Value = serde_json::from_str(text.as_ref()).unwrap();
            if event["type"] == kind {
                return event;
            }
        }
    }
}

#[track_caller]
fn assert_messenger_event(socket: &mut MessengerSocket, kind: &str) -> impl Future<Output = ()> {
    let caller = std::panic::Location::caller();
    async move {
        let event =
            tokio::time::timeout(Duration::from_secs(5), next_messenger_event(socket, kind))
                .await
                .unwrap_or_else(|error| {
                    panic!("WebSocket did not receive {kind} expected at {caller}: {error}")
                });
        assert_eq!(event["sessionId"], "");
        assert_eq!(event["payload"], json!({}));
        chrono::DateTime::parse_from_rfc3339(event["timestamp"].as_str().unwrap()).unwrap();
    }
}

#[tokio::test]
async fn teams_status_projects_only_public_fields_and_refreshes_the_cache() {
    let fixture = scratch_dir("teams-status-contract");
    let status_file = fixture.join("status.json");
    let log_file = fixture.join("calls");
    let probe = json!({
        "platform":"other", "label":"  Example Teams  ", "state":"expired",
        "checkedAt":"untrusted", "reauth":{"command":"untrusted"},
        "token":"private-fixture",
        "accounts":[{"id":"a","name":"sam@example.com","state":"connected","raw":"private-fixture",
            "tenants":[{"id":"AAAAAAAA-AAAA-AAAA-AAAA-AAAAAAAAAAAA","name":"  Example  ","connected":true,"state":"expired"}]}]
    });
    std::fs::write(&status_file, probe.to_string()).unwrap();
    let gateway = Gateway::spawn(
        "teams-status-cache",
        &[(
            "JAIT_TEAMS_STATUS_CMD",
            format!(
                "printf x >> '{}' && cat '{}'",
                log_file.display(),
                status_file.display()
            ),
        )],
    )
    .await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let url = format!("{}/api/messenger/bridge-status", gateway.base);
    assert_eq!(client.get(&url).send().await.unwrap().status(), 401);
    assert!(!log_file.exists());
    let (owner, _) = register_two_users(&client, &gateway.base).await;
    let read = async |request: reqwest::RequestBuilder| {
        let reply = request
            .bearer_auth(&owner)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
        assert_eq!(reply.headers()["cache-control"], "no-store");
        let body: Value = reply.json().await.unwrap();
        body["bridges"][0].clone()
    };
    let first = read(client.get(&url)).await;
    assert_eq!(first["platform"], "teams");
    assert_eq!(first["label"], "Example Teams");
    assert_eq!(first["state"], "expired");
    assert_eq!(first["accounts"][0]["signInEmail"], "sam@example.com");
    assert_eq!(first["accounts"][0]["tenants"][0]["connected"], false);
    assert!(first["reauth"]["hint"].is_string());
    assert!(first["reauth"].get("command").is_none());
    chrono::DateTime::parse_from_rfc3339(first["checkedAt"].as_str().unwrap()).unwrap();
    assert!(!first.to_string().contains("private-fixture"));

    std::fs::write(&status_file, r#"{"state":"connected"}"#).unwrap();
    assert_eq!(read(client.get(&url)).await, first);
    assert_eq!(std::fs::read_to_string(&log_file).unwrap(), "x");
    let refreshed = read(client.post(&url)).await;
    assert_eq!(refreshed["state"], "connected");
    assert!(refreshed.get("reauth").is_none());
    assert_eq!(std::fs::read_to_string(&log_file).unwrap(), "xx");
    std::fs::write(&status_file, "private-fixture").unwrap();
    let invalid = read(client.get(format!("{url}?refresh=1"))).await;
    assert_eq!(invalid["state"], "error");
    assert!(!invalid.to_string().contains("private-fixture"));
    std::fs::remove_dir_all(fixture).unwrap();
}

#[tokio::test]
async fn messenger_bridge_status_teams_reauth_and_direct_inbox_search_through_the_binary() {
    let fixture = scratch_dir("batch4-teams-fixture");
    let signal_file = fixture.join("teams-reauth-done");
    std::fs::write(&signal_file, "stale").unwrap();
    let removed_file = fixture.join("removed-account.txt");
    let status_file = fixture.join("bridge-status.json");
    let probe_log = fixture.join("bridge-probes");
    std::fs::write(&status_file, r#"{"state":"connected","accounts":[{"id":"acct-1","name":"alice@example.com","state":"connected"}]}"#).unwrap();

    let gateway = Gateway::spawn(
        "batch4-messenger-bridge",
        &[
            (
                "JAIT_TEAMS_STATUS_CMD",
                format!(
                    "printf x >> '{}' && cat '{}'",
                    probe_log.display(),
                    status_file.display()
                ),
            ),
            (
                "JAIT_TEAMS_REMOVE_ACCOUNT_CMD",
                format!(
                    r#"printf '%s' "$JAIT_TEAMS_ACCOUNT_ID" > '{}'"#,
                    removed_file.display()
                ),
            ),
            ("JAIT_MESSENGER_BRIDGE_STATUS_INTERVAL_MS", "80".into()),
            ("JAIT_TEAMS_REAUTH_POLL_INTERVAL_MS", "40".into()),
            (
                "JAIT_TEAMS_REAUTH_SIGNAL_FILE",
                signal_file.to_string_lossy().into_owned(),
            ),
        ],
    )
    .await;
    let client = reqwest::Client::new();
    let (owner, other) = register_two_users(&client, &gateway.base).await;
    tokio::time::sleep(Duration::from_millis(220)).await;
    assert!(
        !probe_log.exists(),
        "idle gateways must not probe without any client"
    );
    let mut ws = open_messenger_socket(gateway.port, &owner).await;
    let mut other_ws = open_messenger_socket(gateway.port, &other).await;
    let reauth_url = format!("{}/api/messenger/bridge-reauth/teams", gateway.base);
    let reauth_event = "messenger.teams-reauth.changed";
    let bridge_event = "messenger.bridge-status.changed";
    assert_messenger_event(&mut ws, bridge_event).await;

    // GET & POST /api/messenger/bridge-status
    let bs_get: Value = client
        .get(format!("{}/api/messenger/bridge-status", gateway.base))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(bs_get["bridges"][0]["platform"], "teams");
    let teams = &bs_get["bridges"][0];
    assert_eq!(teams["state"], "connected");
    assert_eq!(teams["accounts"][0]["signInEmail"], "alice@example.com");
    chrono::DateTime::parse_from_rfc3339(teams["checkedAt"].as_str().unwrap()).unwrap();

    let bs_post: Value = client
        .post(format!("{}/api/messenger/bridge-status", gateway.base))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(bs_post["bridges"][0]["state"], "connected");

    // DELETE /api/messenger/bridge-accounts/teams?id=acct-1
    let del_acc: Value = client
        .delete(format!(
            "{}/api/messenger/bridge-accounts/teams?id=acct-1",
            gateway.base
        ))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(del_acc["bridges"][0]["platform"], "teams");
    assert_eq!(std::fs::read_to_string(&removed_file).unwrap(), "acct-1");

    // GET / POST / DELETE /api/messenger/bridge-reauth/teams + teamsReauthFlowPoll background task
    let idle: Value = client
        .get(format!(
            "{}/api/messenger/bridge-reauth/teams",
            gateway.base
        ))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(idle["phase"], "idle");

    // An unscoped marker cannot confirm the guest account or tenant.
    let guest: Value = client
        .post(format!(
            "{}/api/messenger/bridge-reauth/teams",
            gateway.base
        ))
        .bearer_auth(&owner)
        .json(&json!({
            "accountId": "8:orgid:00000000-0000-4000-8000-000000000001",
            "tenantId": "00000000-0000-4000-8000-000000000002",
        }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(guest["phase"], "error");
    assert!(guest["startedAt"].is_null());

    let started: Value = client
        .post(format!(
            "{}/api/messenger/bridge-reauth/teams",
            gateway.base
        ))
        .bearer_auth(&owner)
        .json(&json!({ "signInEmail": "alice@example.com" }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(started["phase"], "waiting_login");
    assert_messenger_event(&mut ws, reauth_event).await;

    // POST /api/messenger/bridge-reauth/teams/passkey: auth, validation, owner secret scoping, and active-flow checks.
    let passkey_url = format!("{}/api/messenger/bridge-reauth/teams/passkey", gateway.base);
    let started_at = started["startedAt"].as_str().unwrap().to_owned();
    assert_eq!(
        client
            .post(&passkey_url)
            .json(&json!({ "startedAt": started_at }))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    for invalid_body in [
        json!({}),
        json!({ "startedAt": "not-a-timestamp" }),
        json!({ "startedAt": "2026-03-01T10:20:30+01:00" }),
        json!({ "startedAt": "2026-02-29T10:20:30Z" }),
        json!({ "startedAt": "2026-03-01T10:20:60Z" }),
        json!({ "startedAt": started_at, "unexpected": true }),
        json!({ "startedAt": started_at, "referenceId": null }),
        json!({ "startedAt": started_at, "referenceId": "not-a-uuid" }),
        json!({ "startedAt": started_at, "referenceId": "00000000000040008000000000000099" }),
        json!({ "startedAt": started_at, "referenceId": "00000000-0000-4000-0000-000000000099" }),
    ] {
        let resp = client
            .post(&passkey_url)
            .bearer_auth(&owner)
            .json(&invalid_body)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 400, "invalid payload: {invalid_body}");
        assert_eq!(resp.headers()[reqwest::header::CACHE_CONTROL], "no-store");
        let error: Value = resp.json().await.unwrap();
        assert_eq!(error, json!({"error": "Invalid Teams sign-in."}));
    }
    // Inactive / mismatched timestamp or other user without an active flow returns closed.
    let closed_other = client
        .post(&passkey_url)
        .bearer_auth(&other)
        .json(&json!({ "startedAt": started_at }))
        .send()
        .await
        .unwrap();
    assert_eq!(closed_other.status(), 200);
    assert_eq!(
        closed_other.headers()[reqwest::header::CACHE_CONTROL],
        "no-store"
    );
    let closed_other: Value = closed_other.json().await.unwrap();
    assert_eq!(closed_other["status"], "closed");
    let closed_stale: Value = client
        .post(&passkey_url)
        .bearer_auth(&owner)
        .json(&json!({ "startedAt": "2020-01-01T00:00:00Z" }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(closed_stale["status"], "closed");
    // Unknown referenceId returns missing; owner's valid passkey reference or omitted referenceId reaches unavailable.
    for reference_id in [
        "00000000-0000-4000-8000-000000000099",
        "00000000-0000-0000-0000-000000000000",
        "ffffffff-ffff-ffff-ffff-ffffffffffff",
    ] {
        let missing: Value = client
            .post(&passkey_url)
            .bearer_auth(&owner)
            .json(&json!({ "startedAt": started_at, "referenceId": reference_id }))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(missing["status"], "missing");
    }
    let saved_secret: Value = client
        .post(format!("{}/api/secrets", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({
            "type": "microsoft-passkey-reference",
            "key": "teams-passkey",
            "label": "Teams Passkey",
            "value": "alice@example.com",
        }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let ref_id = saved_secret["secret"]["id"].as_str().unwrap();
    let with_ref: Value = client
        .post(&passkey_url)
        .bearer_auth(&owner)
        .json(&json!({
            "startedAt": started_at,
            "referenceId": ref_id,
        }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(with_ref["status"], "unavailable");
    let without_ref: Value = client
        .post(&passkey_url)
        .bearer_auth(&owner)
        .json(&json!({ "startedAt": started_at }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(without_ref["status"], "unavailable");

    let repeated: Value = client
        .post(&reauth_url)
        .bearer_auth(&owner)
        .json(&json!({"signInEmail": "alice@example.com"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(repeated["phase"], "waiting_login");
    assert_eq!(repeated["startedAt"], started["startedAt"]);

    let conflicting: Value = client
        .post(&reauth_url)
        .bearer_auth(&owner)
        .json(&json!({
            "accountId": "8:orgid:00000000-0000-4000-8000-000000000001",
            "tenantId": "00000000-0000-4000-8000-000000000002",
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(conflicting["phase"], "error");
    assert_eq!(conflicting["startedAt"], started["startedAt"]);
    assert!(
        tokio::time::timeout(
            Duration::from_millis(160),
            next_messenger_event(&mut ws, reauth_event),
        )
        .await
        .is_err(),
        "duplicate starts, conflicting starts, and polls must not trigger refreshes"
    );

    // Verify teamsReauthFlowPoll increments polls and transitions to "done" when signal file appears
    let polled = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let st: Value = client
                .get(format!(
                    "{}/api/messenger/bridge-reauth/teams",
                    gateway.base
                ))
                .bearer_auth(&owner)
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            if st["polls"].as_u64().unwrap_or(0) >= 1 {
                break true;
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    })
    .await
    .unwrap_or(false);
    assert!(polled, "teamsReauthFlowPoll must tick in the background");

    let _ = tokio::time::timeout(
        Duration::from_millis(200),
        next_messenger_event(&mut other_ws, bridge_event),
    )
    .await;
    let probes_before = std::fs::metadata(&probe_log).unwrap().len();
    std::fs::write(&status_file, r#"{"state":"expired"}"#).unwrap();
    std::fs::write(&signal_file, "ok").unwrap();
    let done = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let st: Value = client
                .get(format!(
                    "{}/api/messenger/bridge-reauth/teams",
                    gateway.base
                ))
                .bearer_auth(&owner)
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            if st["phase"] == "done" {
                break true;
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    })
    .await
    .unwrap_or(false);
    assert!(
        done,
        "teamsReauthFlowPoll must complete when signal appears"
    );
    assert_messenger_event(&mut ws, reauth_event).await;
    assert_messenger_event(&mut ws, bridge_event).await;
    assert_messenger_event(&mut other_ws, bridge_event).await;
    assert!(std::fs::metadata(&probe_log).unwrap().len() > probes_before);

    let cancelled: Value = client
        .delete(format!(
            "{}/api/messenger/bridge-reauth/teams",
            gateway.base
        ))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(cancelled["phase"], "idle");
    assert_messenger_event(&mut ws, reauth_event).await;
    assert!(
        tokio::time::timeout(
            Duration::from_millis(160),
            next_messenger_event(&mut other_ws, reauth_event),
        )
        .await
        .is_err(),
        "another signed-in user must not receive the owner's Teams events"
    );

    std::fs::remove_file(&signal_file).unwrap();
    client
        .post(&reauth_url)
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    assert_messenger_event(&mut ws, reauth_event).await;
    let probes_before = std::fs::metadata(&probe_log).unwrap().len();
    std::fs::write(&signal_file, "ok").unwrap();
    assert_messenger_event(&mut ws, reauth_event).await;
    tokio::time::timeout(Duration::from_secs(5), async {
        while std::fs::metadata(&probe_log).unwrap().len() == probes_before {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("completion must force a fresh bridge probe");
    assert!(
        tokio::time::timeout(
            Duration::from_millis(200),
            next_messenger_event(&mut ws, bridge_event)
        )
        .await
        .is_err(),
        "an otherwise unchanged status with a new checkedAt must not trigger a refresh"
    );

    // A registered assistant tab does not provide results for HTTP inbox search.
    ws.send(Message::Text(
        json!({ "type": "messenger.register", "payload": { "enabled": true } })
            .to_string()
            .into(),
    ))
    .await
    .unwrap();
    ws.send(Message::Ping(Vec::new().into())).await.unwrap();
    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            if matches!(ws.next().await.unwrap().unwrap(), Message::Pong(_)) {
                break;
            }
        }
    })
    .await
    .expect("registered Messenger socket remains responsive");

    let direct_search = async {
        client
            .get(format!(
                "{}/api/messenger/search?query=bridge-needle",
                gateway.base
            ))
            .bearer_auth(&owner)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<Value>()
            .await
            .unwrap()
    };
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(2), direct_search)
            .await
            .expect("inbox search must not wait for a browser reply"),
        json!({ "results": [] })
    );
    assert!(
        tokio::time::timeout(
            Duration::from_millis(150),
            next_messenger_event(&mut ws, "messenger.request"),
        )
        .await
        .is_err(),
        "inbox queries must stay within the gateway Matrix connection"
    );

    let _ = ws.close(None).await;
    let _ = std::fs::remove_dir_all(&fixture);
}

#[tokio::test]
async fn msteams_webhook_listener_and_whatsapp_connection_through_the_binary() {
    // Generate a genuine RSA-2048 JWKS + signed Bot Framework RS256 JWT via Node crypto
    let fixture = scratch_dir("batch4-msteams-jwt");
    let jwks_file = fixture.join("jwks.json");
    let out = Command::new("node")
        .args([
            "-e",
            r#"
            const crypto = require('node:crypto');
            const fs = require('node:fs');
            const { privateKey, publicKey } = crypto.generateKeyPairSync('rsa', { modulusLength: 2048 });
            const jwk = publicKey.export({ format: 'jwk' });
            jwk.kid = 'teams-kid-1';
            jwk.use = 'sig';
            jwk.alg = 'RS256';
            fs.writeFileSync(process.argv[1], JSON.stringify({ keys: [jwk] }));
            const b64u = (obj) => Buffer.from(JSON.stringify(obj)).toString('base64url');
            const now = Math.floor(Date.now() / 1000);
            const header = b64u({ alg: 'RS256', typ: 'JWT', kid: 'teams-kid-1' });
            const payload = b64u({
              iss: 'https://api.botframework.com',
              aud: 'app-id-1234',
              nbf: now - 30,
              exp: now + 600,
              serviceurl: 'https://smba.trafficmanager.net/amer/'
            });
            const sig = crypto.sign('RSA-SHA256', Buffer.from(`${header}.${payload}`), privateKey).toString('base64url');
            process.stdout.write(`${header}.${payload}.${sig}`);
            "#,
            jwks_file.to_str().unwrap(),
        ])
        .output()
        .expect("generate RS256 Teams test JWT");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let valid_jwt = String::from_utf8(out.stdout).unwrap();

    let gateway = Gateway::spawn(
        "batch4-channels",
        &[
            ("MSTEAMS_APP_ID", "app-id-1234".into()),
            ("MSTEAMS_TENANT_ID", "botframework.com".into()),
            (
                "MSTEAMS_TRUSTED_JWKS_FILE",
                jwks_file.to_string_lossy().into_owned(),
            ),
            ("JAIT_WHATSAPP_AUTO_OPEN", "1".into()),
        ],
    )
    .await;
    let client = reqwest::Client::new();
    let (owner, _other) = register_two_users(&client, &gateway.base).await;

    // Before msteams channel starts: POST /api/messages fails closed with 503
    assert_eq!(
        client
            .post(format!("{}/api/messages", gateway.base))
            .header("authorization", format!("Bearer {valid_jwt}"))
            .json(&json!({ "type": "message", "text": "hi" }))
            .send()
            .await
            .unwrap()
            .status(),
        503
    );

    // Start msteams channel (teamsWebhookListener)
    assert_eq!(
        client
            .post(format!("{}/api/channels/msteams/start", gateway.base))
            .bearer_auth(&owner)
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    let teams_status: Value = client
        .get(format!("{}/api/channels/msteams/status", gateway.base))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(teams_status["status"], "connected");

    // Missing/bad token -> 401
    assert_eq!(
        client
            .post(format!("{}/api/messages", gateway.base))
            .json(&json!({ "type": "message", "text": "hi" }))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    assert_eq!(
        client
            .post(format!("{}/api/messages", gateway.base))
            .header("authorization", "Bearer invalid.jwt.token")
            .json(&json!({ "type": "message", "text": "hi" }))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );

    // Disallowed serviceUrl -> 403 SSRF guard
    assert_eq!(
        client
            .post(format!("{}/api/messages", gateway.base))
            .header("authorization", format!("Bearer {valid_jwt}"))
            .json(&json!({
                "type": "message",
                "text": "hello",
                "serviceUrl": "https://evil.example.com/",
                "conversation": { "id": "conv-1" },
                "from": { "id": "user-1", "name": "Alice" }
            }))
            .send()
            .await
            .unwrap()
            .status(),
        403
    );

    // Valid RS256 JWT + allowed Teams serviceUrl -> 200 accepted
    let ok_msg: Value = client
        .post(format!("{}/api/messages", gateway.base))
        .header("authorization", format!("Bearer {valid_jwt}"))
        .json(&json!({
            "type": "message",
            "text": "<at>Jait</at> Hello from Teams!",
            "serviceUrl": "https://smba.trafficmanager.net/amer/",
            "conversation": { "id": "conv-1;messageid=99" },
            "from": { "id": "user-1", "aadObjectId": "aad-1", "name": "Alice" },
            "recipient": { "id": "bot-1" }
        }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(ok_msg["ok"], true);
    assert_eq!(ok_msg["accepted"], true);
    assert_eq!(ok_msg["receivedCount"], 1);

    // Stop msteams -> POST /api/messages returns 503 again
    assert_eq!(
        client
            .post(format!("{}/api/channels/msteams/stop", gateway.base))
            .bearer_auth(&owner)
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    assert_eq!(
        client
            .post(format!("{}/api/messages", gateway.base))
            .header("authorization", format!("Bearer {valid_jwt}"))
            .json(&json!({ "type": "message", "text": "after stop" }))
            .send()
            .await
            .unwrap()
            .status(),
        503
    );

    // WhatsApp channel (whatsappConnection): start -> connected -> stop -> stopped
    assert_eq!(
        client
            .post(format!("{}/api/channels/whatsapp/start", gateway.base))
            .bearer_auth(&owner)
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    let wa_connected = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let st: Value = client
                .get(format!("{}/api/channels/whatsapp/status", gateway.base))
                .bearer_auth(&owner)
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            if st["status"] == "connected" {
                break true;
            }
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
    })
    .await
    .unwrap_or(false);
    assert!(
        wa_connected,
        "whatsappConnection must reach connected state"
    );

    assert_eq!(
        client
            .post(format!("{}/api/channels/whatsapp/stop", gateway.base))
            .bearer_auth(&owner)
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    let wa_stopped: Value = client
        .get(format!("{}/api/channels/whatsapp/status", gateway.base))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(wa_stopped["status"], "stopped");

    let _ = std::fs::remove_dir_all(&fixture);
}

#[tokio::test]
async fn project_skill_proposals_are_reviewed_by_the_owner_through_the_binary() {
    let gateway = Gateway::spawn("project-skill-proposals", &[]).await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    let (owner, other) = register_two_users(&client, &gateway.base).await;
    let url = |path: &str| format!("{}{path}", gateway.base);
    let original = "---\nname: Fixture\ndescription: Check proposals\n---\nBefore\n";
    let proposed = "---\nname: Fixture\ndescription: Check proposals\n---\nAfter\n";
    let skill = gateway.directory.join(".jait/skills/fixture/SKILL.md");
    std::fs::create_dir_all(skill.parent().unwrap()).unwrap();
    std::fs::write(&skill, original).unwrap();
    let project: Value = client
        .post(url("/api/projects"))
        .bearer_auth(&owner)
        .json(&json!({"title":"Proposals","rootPath":gateway.directory,"nodeId":"gateway"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let session: Value = client
        .post(url("/api/sessions"))
        .bearer_auth(&owner)
        .json(&json!({"projectId":project["id"],"projectPath":gateway.directory}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let base = url(&format!(
        "/api/projects/{}/skill-proposals",
        project["id"].as_str().unwrap()
    ));
    let snapshot: Value = client
        .get(format!("{base}/skills/fixture"))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(snapshot["content"], original);
    let proposal = client.post(&base).bearer_auth(&owner)
        .json(&json!({"sourceSessionId":session["id"],"skillId":"fixture","baseDigest":snapshot["digest"],"afterContent":proposed}))
        .send().await.unwrap();
    assert_eq!(proposal.status(), 201);
    let proposal: Value = proposal.json().await.unwrap();
    let detail_url = format!("{base}/{}", proposal["id"].as_str().unwrap());
    let list: Value = client
        .get(&base)
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(list["proposals"][0]["id"], proposal["id"]);
    let detail: Value = client
        .get(&detail_url)
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(detail["beforeContent"], original);
    assert_eq!(detail["afterContent"], proposed);
    assert_eq!(client.get(&base).send().await.unwrap().status(), 401);
    assert_eq!(
        client
            .get(&base)
            .bearer_auth(&other)
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    let apply = format!("{detail_url}/apply");
    assert_eq!(
        client
            .post(&apply)
            .bearer_auth(&other)
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    assert_eq!(std::fs::read_to_string(&skill).unwrap(), original);
    let result: Value = client
        .post(&apply)
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(result["status"], "applied");
    assert_eq!(std::fs::read_to_string(&skill).unwrap(), proposed);
}
