//! One encrypted message and a loopback-only backup for the Messenger binary fixture.
use axum::{
    Json, Router,
    http::{HeaderMap, Uri},
    routing::get,
};
use jait_gateway_messenger::{
    messenger_history::{BACKUP_ALGORITHM, BackupCrypto, KEYS_PATH, RecoveryKey, VERSION_PATH},
    messenger_matrix_runtime::{MegolmOutboundSession, NativeBackupCrypto},
};
use serde_json::{Value, json};
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};

// The same 0..31 synthetic test vector used by messenger_history.rs.
pub const KEY: &str = "EsSzykH7LCZx7CaecmKDwcmYJRXiYbtu8iQ3t8EznRwKpUY1";
const INVALID: &str = "EsTk-recovery-key-1234";
const ROOM: &str = "!encrypted:local";
const EVENT: &str = "$recoverable";
const TEXT: &str = "Message from a restored session";

#[derive(Default)]
pub struct Backup {
    versions: AtomicUsize,
    downloads: AtomicUsize,
    complete: AtomicBool,
}

impl Backup {
    pub fn fixture() -> (Arc<Self>, Router, Value) {
        let public = NativeBackupCrypto
            .public_key(&RecoveryKey::decode(KEY).unwrap())
            .unwrap();
        let mut outbound = MegolmOutboundSession::new().unwrap();
        let session = outbound.session_id();
        let exported = json!({
            "algorithm":"m.megolm.v1.aes-sha2", "session_key":outbound.export_session_key(),
            "sender_key":public,"sender_claimed_keys":{},"forwarding_curve25519_key_chain":[]
        });
        let blob =
            NativeBackupCrypto::encrypt_session_for_public_key(&public, &exported.to_string())
                .unwrap();
        let content = outbound
            .encrypt_room_event(
                ROOM,
                "m.room.message",
                &json!({"msgtype":"m.text","body":TEXT}),
                &public,
                "ARCHIVE",
            )
            .unwrap();
        let event = json!({"event_id":EVENT, "type":"m.room.encrypted", "sender":"@alice:local",
            "origin_server_ts":6045, "content":content});
        let encrypted_session = json!({
            "ephemeral": blob.ephemeral,
            "ciphertext": blob.ciphertext,
            "mac": blob.mac,
        });
        let keys = json!({
            "rooms": { (ROOM): { "sessions": { (session): { "session_data": encrypted_session } } } }
        });
        let backup = Arc::new(Self::default());
        let version = backup.clone();
        let download = backup.clone();
        let routes = Router::new()
            .route(
                VERSION_PATH,
                get(move |headers: HeaderMap| {
                    assert_eq!(headers["authorization"], "Bearer syt_mock_matrix_token");
                    version.versions.fetch_add(1, Ordering::SeqCst);
                    let mut metadata = json!({"version":"1","algorithm":BACKUP_ALGORITHM});
                    if version.complete.load(Ordering::SeqCst) {
                        metadata["auth_data"] = json!({"public_key":public});
                    }
                    async move { Json(metadata) }
                }),
            )
            .route(
                KEYS_PATH,
                get(move |headers: HeaderMap, uri: Uri| {
                    assert_eq!(headers["authorization"], "Bearer syt_mock_matrix_token");
                    assert_eq!(uri.query(), Some("version=1"));
                    download.downloads.fetch_add(1, Ordering::SeqCst);
                    let response = keys.clone();
                    async move { Json(response) }
                }),
            );
        (backup, routes, event)
    }

    #[track_caller]
    fn assert_calls(&self, versions: usize, downloads: usize) {
        assert_eq!(self.versions.load(Ordering::SeqCst), versions);
        assert_eq!(self.downloads.load(Ordering::SeqCst), downloads);
    }

    pub async fn check_rejections(
        &self,
        client: &reqwest::Client,
        url: &str,
        owner: &str,
        other: &str,
    ) {
        let post = || client.post(format!("{url}/keys"));
        let valid = json!({"recoveryKey":KEY});
        assert_eq!(post().body("invalid").send().await.unwrap().status(), 401);
        assert_eq!(
            post()
                .bearer_auth(other)
                .json(&valid)
                .send()
                .await
                .unwrap()
                .status(),
            400
        );
        assert_eq!(
            post()
                .bearer_auth(owner)
                .header("content-type", "application/xml")
                .body("<key/>")
                .send()
                .await
                .unwrap()
                .status(),
            415
        );
        for body in [
            json!({}),
            json!([KEY]),
            json!({"recoveryKey":KEY,"extra":true}),
            json!({"recoveryKey":INVALID}),
        ] {
            let response = post().bearer_auth(owner).json(&body).send().await.unwrap();
            assert_eq!(response.status(), 400);
            assert_eq!(response.headers()["cache-control"], "no-store");
            let expected = if body["recoveryKey"] == INVALID {
                "Could not restore encrypted history. Check the recovery key and server backup."
            } else {
                "A Matrix backup recovery key is required."
            };
            assert_eq!(
                response.json::<Value>().await.unwrap(),
                json!({"error":expected})
            );
        }
        self.assert_calls(0, 0);
        for body in [
            format!(r#"{{"recoveryKey":"{INVALID}","recoveryKey":"{KEY}"}}"#),
            format!(r#"{{"recoveryKey":null,"recovery\u004bey":"{KEY}"}}"#),
            format!(r#"{{"recoveryKey":"{KEY}","recoveryKey":"{KEY}"}}"#),
            format!(r#"{{"recoveryKey":"{KEY}","recoveryKey":"{INVALID}"}}"#),
            format!(r#"{{"recoveryKey":"{KEY}","__proto__":{{}}}}"#),
            "{".to_owned(),
        ] {
            let response = post()
                .bearer_auth(owner)
                .header("content-type", "application/json")
                .body(body)
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), 400);
            self.assert_calls(0, 0);
            assert_eq!(response.headers()["cache-control"], "no-store");
            let error = response.json::<Value>().await.unwrap();
            assert_eq!(error["code"], "FST_ERR_CTP_INVALID_JSON_BODY");
            let text = error.to_string();
            assert!(!text.contains(KEY) && !text.contains(INVALID));
        }
        // Retain the original incomplete version as a negative control.
        let incomplete = post().bearer_auth(owner).json(&valid).send().await.unwrap();
        assert_eq!(incomplete.status(), 400);
        assert_eq!(incomplete.headers()["cache-control"], "no-store");
        assert_eq!(
            incomplete.json::<Value>().await.unwrap(),
            json!({
                "error": "Could not restore encrypted history. Check the recovery key and server backup."
            })
        );
        self.assert_calls(1, 0);
        self.complete.store(true, Ordering::SeqCst);
    }

    pub fn assert_pending(&self, messages: &[Value]) {
        let pending = messages.iter().find(|m| m["id"] == EVENT).unwrap();
        assert_eq!(pending["unableToDecrypt"], true);
        assert_ne!(pending["body"], TEXT);
    }

    pub async fn assert_restored(&self, client: &reqwest::Client, url: &str, owner: &str) {
        self.assert_calls(2, 1);
        let result = client
            .get(url)
            .query(&[("roomId", ROOM)])
            .bearer_auth(owner)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        let messages = result["snapshot"]["messages"].as_array().unwrap();
        let restored = messages.iter().find(|m| m["id"] == EVENT).unwrap();
        assert_eq!(restored["body"], TEXT);
        assert_eq!(restored["unableToDecrypt"], false);
        assert_eq!(restored["encrypted"], true);
        let unrelated = messages
            .iter()
            .find(|m| m["id"] == "$search-encrypted")
            .unwrap();
        assert_eq!(unrelated["unableToDecrypt"], true);
    }
}
