use crate::services::messenger_matrix_runtime::decrypt_media;
use serde_json::Value;

pub(super) fn decrypt_attachment(ciphertext: &mut [u8], file: &Value) -> Option<()> {
    decrypt_media(ciphertext, file).ok()
}

#[cfg(test)]
mod tests {
    use super::super::{
        NativeMessengerService, PersistedSession, SyncReadiness, decrypt_room_events,
    };
    use super::*;
    use axum::{
        Json, Router,
        body::Bytes,
        http::{HeaderMap, StatusCode, Uri},
        routing,
    };
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    use serde_json::json;
    use std::{
        sync::{
            Arc, Mutex, Weak,
            atomic::{AtomicBool, Ordering},
        },
        time::Duration,
    };
    use uuid::Uuid;

    #[tokio::test]
    async fn encrypted_attachment_upload_round_trips_through_the_matrix_send_endpoint() {
        let uploads = Arc::new(Mutex::new(None));
        let sends = Arc::new(Mutex::new(None));
        let upload = uploads.clone();
        let send = sends.clone();
        let router = Router::new()
            .route(
                "/_matrix/media/v3/upload",
                routing::post(
                    move |uri: Uri, headers: HeaderMap, body: Bytes| async move {
                        *upload.lock().unwrap() = Some((uri, headers, body));
                        Json(json!({"content_uri":"mxc://local/encrypted-media"}))
                    },
                ),
            )
            .route(
                "/_matrix/client/v3/rooms/{room}/send/m.room.encrypted/{txn}",
                routing::put(move |Json(body): Json<Value>| async move {
                    *send.lock().unwrap() = Some(body);
                    Json(json!({"event_id":"$encrypted-attachment"}))
                }),
            )
            .route(
                "/_matrix/client/v3/rooms/{room}/joined_members",
                routing::get(|| async { Json(json!({"joined": {"@me:local": {}}})) }),
            )
            .route(
                "/_matrix/client/v3/keys/query",
                routing::post(|| async {
                    Json(json!({
                        "device_keys": {"@me:local": {"TEST": {"keys": {
                            "curve25519:TEST": "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"
                        }}}},
                        "failures": {}
                    }))
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let homeserver = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let state_dir = std::env::temp_dir().join(Uuid::new_v4().to_string());
        let service = NativeMessengerService::new(state_dir.clone(), Weak::new());
        let mut session: PersistedSession = serde_json::from_value(json!({
            "owner_id":"owner", "homeserver":homeserver, "user_id":"@me:local",
            "device_id":"TEST", "access_token":"fixture",
            "rooms":[{"id":"!room:local","joined":true,"encrypted":true,"name":"Room"}]
        }))
        .unwrap();
        session.sync_readiness = SyncReadiness::Ready;
        service
            .sessions
            .lock()
            .unwrap()
            .insert("owner".into(), session);

        let input = json!({"roomId":"!room:local", "name":"sample.txt", "mime":"text/plain"});
        let plaintext = b"fixture attachment";
        let result = tokio::time::timeout(
            Duration::from_secs(5),
            service.send_attachment("owner", &input, plaintext.to_vec()),
        )
        .await;
        server.abort();
        let store = service.open_crypto_store("owner", "TEST").unwrap();
        let body = sends.lock().unwrap().take().expect("encrypted send");
        let clear = decrypt_room_events(
            Some(&store),
            "!room:local",
            [json!({"type":"m.room.encrypted", "content":body})],
        );
        std::fs::remove_dir_all(state_dir).unwrap();

        assert_eq!(result.unwrap().unwrap(), "$encrypted-attachment");
        let (uri, headers, ciphertext) = uploads.lock().unwrap().take().expect("media upload");
        assert!(uri.query().is_none());
        assert_eq!(headers["content-type"], "application/octet-stream");
        assert_ne!(ciphertext.as_ref(), plaintext);
        assert_eq!(clear[0]["type"], "m.room.message");
        let content = &clear[0]["content"];
        assert_eq!(content["msgtype"], "m.file");
        assert_eq!(content["filename"], "sample.txt");
        assert_eq!(content["file"]["url"], "mxc://local/encrypted-media");
        assert!(content.get("url").is_none());
        let mut bytes = ciphertext.to_vec();
        assert!(decrypt_attachment(&mut bytes, &content["file"]).is_some());
        assert_eq!(bytes, plaintext);
    }

    #[tokio::test]
    async fn attachment_send_stops_if_room_encryption_changes_during_upload() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let homeserver = format!("http://{}", listener.local_addr().unwrap());
        let state_dir = std::env::temp_dir().join(Uuid::new_v4().to_string());
        let service = Arc::new(NativeMessengerService::new(state_dir, Weak::new()));
        let mut session: PersistedSession = serde_json::from_value(json!({
            "owner_id":"owner", "homeserver":homeserver, "user_id":"@me:local",
            "device_id":"TEST", "access_token":"fixture",
            "rooms":[{"id":"!room:local","joined":true,"encrypted":false,"name":"Room"}]
        }))
        .unwrap();
        session.sync_readiness = SyncReadiness::Ready;
        service
            .sessions
            .lock()
            .unwrap()
            .insert("owner".into(), session);

        let upload_service = Arc::clone(&service);
        let sent = Arc::new(AtomicBool::new(false));
        let send = Arc::clone(&sent);
        let router = Router::new()
            .route(
                "/_matrix/media/v3/upload",
                routing::post(move || async move {
                    let mut sessions = upload_service.sessions.lock().unwrap();
                    sessions.get_mut("owner").unwrap().rooms[0].encrypted = Some(true);
                    Json(json!({"content_uri":"mxc://local/media"}))
                }),
            )
            .route(
                "/_matrix/client/v3/rooms/{room}/send/{event_type}/{txn}",
                routing::put(move || async move {
                    send.store(true, Ordering::Relaxed);
                    StatusCode::BAD_REQUEST
                }),
            );
        let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let input = json!({"roomId":"!room:local", "name":"sample.txt"});
        let result = tokio::time::timeout(
            Duration::from_secs(5),
            service.send_attachment("owner", &input, b"fixture attachment".to_vec()),
        )
        .await;
        server.abort();

        let sessions = service.sessions.lock().unwrap();
        assert_eq!(sessions["owner"].rooms[0].encrypted, Some(true));
        assert!(!sent.load(Ordering::Relaxed));
        assert_eq!(result.unwrap(), Err(()));
    }

    #[test]
    fn decrypts_attachment_generated_by_the_typescript_gateway_dependency() {
        // Generated with matrix-encrypt-attachment's encryptAttachment, which
        // supplies the TypeScript gateway's encrypted download format.
        let mut ciphertext = STANDARD
            .decode("IrwT0DOridPhujPjDi+xsqdE3vYmCxIMBu7K0VJwy3Fi/50=")
            .unwrap();
        let file = json!({
            "v": "v2",
            "key": {
                "kty": "oct",
                "key_ops": ["encrypt", "decrypt"],
                "alg": "A256CTR",
                "k": "9vm1FTJgireYUlAi01yfnE_0t2H00VYjoMgyjK0wzco",
                "ext": true,
            },
            "iv": "dgrtupHCIgkAAAAAAAAAAA",
            "hashes": {"sha256": "HK5LQc9fPeO33IuzCUvH09d+G5t6yYqP7OsedJmL6nw"},
        });
        let mut changed = ciphertext.clone();
        changed[0] ^= 0x80;
        let expected = changed.clone();
        assert!(decrypt_attachment(&mut changed, &file).is_none());
        assert_eq!(changed, expected);
        assert!(decrypt_attachment(&mut ciphertext, &file).is_some());
        assert_eq!(ciphertext, "Jait Matrix attachment fixture\0🧪".as_bytes());
    }

    #[tokio::test]
    async fn encrypted_attachment_shares_room_key_before_send_and_only_once() {
        use crate::services::messenger_matrix_runtime::{
            NativeMatrixCryptoStore, olm_decrypt_message,
        };
        fn x25519_pub(seed: &[u8; 32]) -> String {
            use aws_lc_rs::agreement;
            let private =
                agreement::PrivateKey::from_private_key(&agreement::X25519, seed).unwrap();
            base64::engine::general_purpose::STANDARD_NO_PAD
                .encode(private.compute_public_key().unwrap().as_ref())
        }
        let bob_identity_seed = [5u8; 32];
        let bob_otk_seed = [7u8; 32];
        let bob_curve_pub = x25519_pub(&bob_identity_seed);
        let bob_otk_pub = x25519_pub(&bob_otk_seed);
        let order = Arc::new(Mutex::new(Vec::<&'static str>::new()));
        let shares = Arc::new(Mutex::new(None));
        let sends = Arc::new(Mutex::new(None));
        let (ord1, ord2) = (order.clone(), order.clone());
        let (share_slot, send_slot) = (shares.clone(), sends.clone());
        use ed25519_dalek::{Signer, SigningKey};
        let signer = SigningKey::from_bytes(&[9; 32]);
        let encode = base64::engine::general_purpose::STANDARD_NO_PAD;
        let sign = |mut body: Value| {
            body.sort_all_objects();
            encode.encode(signer.sign(body.to_string().as_bytes()).to_bytes())
        };
        let mut bob_device = json!({
            "user_id": "@bob:example.org",
            "device_id": "BOBDEV",
            "keys": {
                "curve25519:BOBDEV": bob_curve_pub,
                "ed25519:BOBDEV": encode.encode(signer.verifying_key().to_bytes())
            }
        });
        let device_signature = sign(bob_device.clone());
        bob_device["signatures"] =
            json!({"@bob:example.org": {"ed25519:BOBDEV": device_signature}});
        let mut bob_otk = json!({"key": bob_otk_pub});
        let otk_signature = sign(bob_otk.clone());
        bob_otk["signatures"] = json!({"@bob:example.org": {"ed25519:BOBDEV": otk_signature}});
        let claim_count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let router = Router::new()
            .route(
                "/_matrix/media/v3/upload",
                routing::post(|| async {
                    Json(json!({"content_uri":"mxc://local/encrypted-media"}))
                }),
            )
            .route(
                "/_matrix/client/v3/rooms/{room}/joined_members",
                routing::get(|| async {
                    Json(json!({"joined": {"@me:local": {}, "@bob:example.org": {}}}))
                }),
            )
            .route(
                "/_matrix/client/v3/keys/query",
                routing::post(move |Json(body): Json<Value>| {
                    let bob_device = bob_device.clone();
                    async move {
                        assert_eq!(body["device_keys"]["@bob:example.org"], json!([]));
                        Json(json!({
                            "device_keys": {
                                "@me:local": {"TEST": {"keys": {
                                    "curve25519:TEST": "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"
                                }}},
                                "@bob:example.org": {"BOBDEV": bob_device}
                            },
                            "failures": {}
                        }))
                    }
                }),
            )
            .route(
                "/_matrix/client/v3/keys/claim",
                routing::post(move |Json(body): Json<Value>| {
                    let mut bob_otk = bob_otk.clone();
                    if claim_count.fetch_add(1, std::sync::atomic::Ordering::Relaxed) == 0 {
                        // A substituted key with the original signature must not be used.
                        bob_otk["key"] = json!(x25519_pub(&[8; 32]));
                    }
                    async move {
                        assert_eq!(
                            body["one_time_keys"]["@bob:example.org"]["BOBDEV"],
                            "signed_curve25519"
                        );
                        Json(json!({"one_time_keys": {
                            "@bob:example.org": {"BOBDEV": {"signed_curve25519:0": bob_otk}}
                        }, "failures": {}}))
                    }
                }),
            )
            .route(
                "/_matrix/client/v3/sendToDevice/m.room_key/{txn}",
                routing::put(move |Json(body): Json<Value>| {
                    let (ord, slot) = (ord1.clone(), share_slot.clone());
                    async move {
                        ord.lock().unwrap().push("share");
                        *slot.lock().unwrap() = Some(body);
                        Json(json!({}))
                    }
                }),
            )
            .route(
                "/_matrix/client/v3/rooms/{room}/send/m.room.encrypted/{txn}",
                routing::put(move |Json(body): Json<Value>| {
                    let (ord, slot) = (ord2.clone(), send_slot.clone());
                    async move {
                        ord.lock().unwrap().push("send");
                        *slot.lock().unwrap() = Some(body);
                        Json(json!({"event_id":"$shared-attachment"}))
                    }
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let homeserver = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let state_dir = std::env::temp_dir().join(Uuid::new_v4().to_string());
        let service = NativeMessengerService::new(state_dir.clone(), Weak::new());
        let mut session: PersistedSession = serde_json::from_value(json!({
            "owner_id":"owner", "homeserver":homeserver, "user_id":"@me:local",
            "device_id":"TEST", "access_token":"fixture",
            "rooms":[{"id":"!room:local","joined":true,"encrypted":true,"name":"Room"}]
        }))
        .unwrap();
        session.sync_readiness = SyncReadiness::Ready;
        service
            .sessions
            .lock()
            .unwrap()
            .insert("owner".into(), session);

        let input = json!({"roomId":"!room:local", "name":"sample.txt", "mime":"text/plain"});
        let result = tokio::time::timeout(Duration::from_secs(10), async {
            let rejected = service
                .send_attachment("owner", &input, b"fixture attachment".to_vec())
                .await;
            assert!(rejected.is_err());
            assert!(order.lock().unwrap().is_empty());
            let first = service
                .send_attachment("owner", &input, b"fixture attachment".to_vec())
                .await;
            let second = service
                .send_attachment("owner", &input, b"fixture attachment".to_vec())
                .await;
            (first, second)
        })
        .await;
        server.abort();
        let shared_body = shares.lock().unwrap().take().expect("room key share");
        let sent_body = sends.lock().unwrap().take().expect("encrypted send");
        let order = order.lock().unwrap().clone();
        std::fs::remove_dir_all(&state_dir).unwrap();

        let (first, second) = result.unwrap();
        assert_eq!(first.unwrap(), "$shared-attachment");
        assert_eq!(second.unwrap(), "$shared-attachment");
        assert_eq!(order, ["share", "send", "send"]);
        let message = &shared_body["messages"]["@bob:example.org"]["BOBDEV"];
        assert_eq!(message["type"], "m.room_key");
        let content = &message["content"];
        let plaintext = olm_decrypt_message(
            &bob_otk_seed,
            &bob_identity_seed,
            content["sender_key"].as_str().unwrap(),
            content["ciphertext"].as_str().unwrap(),
        )
        .unwrap();
        let room_key: Value = serde_json::from_slice(&plaintext).unwrap();
        assert_eq!(room_key["room_id"], "!room:local");
        assert_eq!(room_key["algorithm"], "m.megolm.v1.aes-sha2");
        assert!(
            room_key["session_key"]
                .as_str()
                .is_some_and(|k| !k.is_empty())
        );
        assert!(
            room_key["session_id"]
                .as_str()
                .is_some_and(|k| !k.is_empty())
        );

        // Bob can decrypt the room event with the shared session key alone.
        let bob_dir = std::env::temp_dir().join(Uuid::new_v4().to_string());
        let mut bob_store = NativeMatrixCryptoStore::open(&bob_dir, Some("BOBDEV")).unwrap();
        bob_store
            .import_inbound_session("!room:local", room_key["session_key"].as_str().unwrap())
            .unwrap();
        let clear = decrypt_room_events(
            Some(&bob_store),
            "!room:local",
            [json!({"type":"m.room.encrypted", "content": sent_body})],
        );
        std::fs::remove_dir_all(bob_dir).unwrap();
        assert_eq!(clear[0]["type"], "m.room.message");
        assert_eq!(clear[0]["content"]["filename"], "sample.txt");
    }
}
