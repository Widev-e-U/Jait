//! A WhatsApp contact sends the timeline event, but the bridge bot owns the
//! Matrix device. Exercise that distinction through the real sync and snapshot.
use super::*;

const ROOM: &str = "!whatsapp:local";
const BOT: &str = "@whatsappbot:local";
const CONTACT: &str = "@whatsapp_1234:local";
const USER: &str = "@me:local";

fn bridge_state() -> Value {
    json!([
        {"type":"m.bridge","state_key":"whatsapp://test","sender":BOT,
         "content":{"bridgebot":BOT,"protocol":{"id":"whatsapp","displayname":"WhatsApp"}}},
        {"type":"m.room.member","state_key":BOT,"sender":BOT,"content":{"membership":"join"}},
        {"type":"m.room.member","state_key":CONTACT,"sender":CONTACT,
         "content":{"membership":"join","displayname":"Contact"}}
    ])
}

struct Fixture {
    service: NativeMessengerService,
    server: JoinHandle<()>,
    sync: Arc<Mutex<Value>>,
    query: Arc<Mutex<String>>,
    requests: Arc<Mutex<Vec<Value>>>,
    devices: Arc<Mutex<Value>>,
    key: Value,
    event: Value,
    next_event: Value,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.server.abort();
        std::fs::remove_dir_all(&self.service.state_dir).unwrap();
    }
}

impl Fixture {
    async fn new() -> Self {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let service = NativeMessengerService::new(dir.clone(), Weak::new());
        let mut recipient = service.open_crypto_store("owner", "TEST").unwrap();
        let upload = recipient.device_keys_upload_body(USER).unwrap();
        recipient.mark_one_time_keys_uploaded().unwrap();
        let mut bot = NativeMatrixCryptoStore::open(dir.join("bot"), Some("BRIDGE")).unwrap();
        let device = bot.device_keys_upload_body(BOT).unwrap()["device_keys"].clone();
        let content = bot.room_key_to_device_content(ROOM).unwrap();
        let (id, one_time_key) = upload["one_time_keys"]
            .as_object()
            .unwrap()
            .iter()
            .next()
            .unwrap();
        let claim = json!({"one_time_keys":{(USER):{"TEST":{(id):one_time_key}}}});
        let delivery = bot
            .matrix_key_delivery(BOT, USER, "TEST", &upload["device_keys"], &claim, &content)
            .unwrap();
        let key = json!({"type":"m.room.encrypted","sender":BOT,"content":delivery});
        let mut incoming = |id: &str, body: &str| {
            let ciphertext = bot
                .encrypt_room_event(
                    ROOM,
                    "m.room.message",
                    &json!({"msgtype":"m.text","body":body}),
                    "BRIDGE",
                )
                .unwrap();
            json!({"event_id":id,"type":"m.room.encrypted","sender":CONTACT,
                "origin_server_ts":123,"content":ciphertext})
        };
        let event = incoming("$incoming", "hello from WhatsApp");
        let next_event = incoming("$second", "another message");
        let history = event.clone();
        let sync = Arc::new(Mutex::new(Value::Null));
        let next = sync.clone();
        let query = Arc::new(Mutex::new(String::new()));
        let received_query = query.clone();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let received = requests.clone();
        let devices = Arc::new(Mutex::new(json!({(BOT):{"BRIDGE":device}})));
        let keys = devices.clone();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let homeserver = format!("http://{}", listener.local_addr().unwrap());
        let router = Router::new()
            .route(
                "/_matrix/client/v3/sync",
                get(move |RawQuery(query): RawQuery| {
                    *received_query.lock().unwrap() = query.unwrap_or_default();
                    let body = next.lock().unwrap().take();
                    async move { Json(body) }
                }),
            )
            .route(
                "/_matrix/client/v3/rooms/{room}/messages",
                get(move || {
                    let event = history.clone();
                    async move { Json(json!({"chunk":[event]})) }
                }),
            )
            .route(
                "/_matrix/client/v3/rooms/{room}/joined_members",
                get(|| async { Json(json!({"joined":{(BOT):{},(CONTACT):{},(USER):{}}})) }),
            )
            .route(
                "/_matrix/client/v3/keys/query",
                post(move || {
                    let devices = keys.lock().unwrap().clone();
                    async move { Json(json!({"device_keys":devices})) }
                }),
            )
            .route(
                "/_matrix/client/v3/sendToDevice/m.room_key_request/{txn}",
                axum::routing::put(move |Json(body): Json<Value>| {
                    let received = received.clone();
                    async move {
                        received.lock().unwrap().push(body);
                        Json(json!({}))
                    }
                }),
            );
        let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let session = serde_json::from_value(json!({
            "owner_id":"owner","homeserver":homeserver,"user_id":USER,"device_id":"TEST",
            "access_token":"fixture"
        }))
        .unwrap();
        service
            .sessions
            .lock()
            .unwrap()
            .insert("owner".into(), session);
        Self {
            service,
            server,
            sync,
            query,
            requests,
            devices,
            key,
            event,
            next_event,
        }
    }

    async fn receive(&self, state: Value, events: Value, keys: Value) -> MessengerSnapshot {
        let rooms = if state.is_null() && events.is_null() {
            json!({})
        } else {
            json!({"join":{(ROOM):{"state":{"events":state},"timeline":{"events":events}}}})
        };
        *self.sync.lock().unwrap() =
            json!({"next_batch":"next","rooms":rooms,"to_device":{"events":keys}});
        self.service.sync_all_once().await;
        let sessions = self.service.sessions.lock().unwrap();
        messenger_snapshot(sessions.get("owner"), Some(ROOM))
    }
}

fn assert_received(snapshot: &MessengerSnapshot) {
    assert_eq!(snapshot.messages.len(), 1);
    let message = &snapshot.messages[0].message;
    assert_eq!(message["body"], "hello from WhatsApp");
    assert_eq!(message["senderId"], CONTACT);
    assert_eq!(message["sender"], "Contact");
    assert_eq!(message["encrypted"], true);
    assert_eq!(message["unableToDecrypt"], false);
    assert_eq!(snapshot.rooms[0].summary["preview"], "hello from WhatsApp");
}

#[tokio::test]
async fn whatsapp_contact_uses_bots_key_on_initial_and_incremental_sync() {
    let f = Fixture::new().await;
    let snapshot = f
        .receive(bridge_state(), json!([f.event]), json!([f.key]))
        .await;
    assert_received(&snapshot);
    let snapshot = f.receive(json!([]), json!([f.next_event]), json!([])).await;
    assert_eq!(snapshot.messages.len(), 2);
    assert_eq!(snapshot.messages[1].message["body"], "another message");
    assert_eq!(snapshot.messages[1].message["senderId"], CONTACT);
    assert!(f.requests.lock().unwrap().is_empty());
}

#[tokio::test]
async fn whatsapp_key_only_sync_unlocks_the_cached_contact_message() {
    let f = Fixture::new().await;
    let locked = f.receive(bridge_state(), json!([f.event]), json!([])).await;
    assert_eq!(locked.messages[0].message["unableToDecrypt"], true);
    let unlocked = f.receive(Value::Null, Value::Null, json!([f.key])).await;
    assert_received(&unlocked);
}

#[tokio::test]
async fn whatsapp_missing_key_request_targets_the_bot_once_after_legacy_request() {
    let f = Fixture::new().await;
    let content = &f.event["content"];
    f.service
        .open_crypto_store("owner", "TEST")
        .unwrap()
        .mark_key_requested(
            ROOM,
            content["session_id"].as_str().unwrap(),
            CONTACT,
            content["sender_key"].as_str().unwrap(),
        )
        .unwrap();
    f.receive(bridge_state(), json!([f.event]), json!([])).await;
    f.receive(Value::Null, Value::Null, json!([])).await;
    let requests = f.requests.lock().unwrap();
    assert_eq!(requests.len(), 1);
    let body = &requests[0]["messages"][BOT]["BRIDGE"]["body"];
    assert_eq!(body["session_id"], content["session_id"]);
    assert_eq!(body["sender_key"], content["sender_key"]);
    assert_eq!(body["room_id"], ROOM);
}

#[tokio::test]
async fn whatsapp_late_bridge_state_routes_cached_requests_immediately() {
    let f = Fixture::new().await;
    f.receive(json!([]), json!([f.event]), json!([])).await;
    assert!(f.requests.lock().unwrap().is_empty());
    f.receive(bridge_state(), json!([]), json!([])).await;
    let requests = f.requests.lock().unwrap();
    assert_eq!(requests.len(), 1);
    assert!(requests[0]["messages"][BOT]["BRIDGE"].is_object());
}

#[tokio::test]
async fn whatsapp_direct_device_keeps_its_own_request_in_a_bridged_room() {
    let f = Fixture::new().await;
    let mut event = f.event.clone();
    event["content"]["sender_key"] = json!("direct-key");
    f.devices.lock().unwrap()[CONTACT] =
        json!({"PHONE":{"keys":{"curve25519:PHONE":"direct-key"}}});
    f.receive(bridge_state(), json!([event]), json!([])).await;
    f.receive(Value::Null, Value::Null, json!([])).await;
    let requests = f.requests.lock().unwrap();
    assert_eq!(requests.len(), 1);
    assert!(requests[0]["messages"][CONTACT]["PHONE"].is_object());
    assert!(requests[0]["messages"].get(BOT).is_none());
}

#[tokio::test]
async fn whatsapp_key_in_leave_sync_does_not_use_stale_membership() {
    let f = Fixture::new().await;
    f.receive(bridge_state(), json!([f.event]), json!([])).await;
    *f.sync.lock().unwrap() = json!({
        "next_batch":"left", "rooms":{"leave":{(ROOM):{}}},
        "to_device":{"events":[f.key]}
    });
    f.service.sync_all_once().await;
    {
        let sessions = f.service.sessions.lock().unwrap();
        let room = &sessions["owner"].rooms[0];
        assert!(!room.joined);
        assert!(room.events[0].pending_encrypted.is_some());
    }
    let rejoined = f.receive(bridge_state(), json!([]), json!([])).await;
    assert_received(&rejoined);
}

#[tokio::test]
async fn whatsapp_ambiguous_bot_devices_are_not_guessed() {
    let f = Fixture::new().await;
    f.devices.lock().unwrap()[BOT]["SECOND"] = json!({"keys":{"curve25519:SECOND":"other-key"}});
    let mut raw = f.event.clone();
    raw["content"].as_object_mut().unwrap().remove("sender_key");
    f.receive(bridge_state(), json!([raw]), json!([])).await;
    assert!(f.requests.lock().unwrap().is_empty());
    f.receive(json!([]), json!([f.next_event]), json!([])).await;
    let requests = f.requests.lock().unwrap();
    assert_eq!(requests.len(), 1);
    let targets = &requests[0]["messages"][BOT];
    assert!(targets["BRIDGE"].is_object() && targets.get("SECOND").is_none());
}

#[tokio::test]
async fn whatsapp_replayed_event_replaces_the_whole_pending_message() {
    let f = Fixture::new().await;
    let mut direct = f.event.clone();
    direct["sender"] = json!(BOT);
    f.receive(bridge_state(), json!([direct]), json!([])).await;
    let replayed = f.receive(json!([]), json!([direct]), json!([f.key])).await;
    assert_eq!(replayed.messages.len(), 1);
    assert_eq!(replayed.messages[0].message["body"], "hello from WhatsApp");
    assert_eq!(replayed.messages[0].message["encrypted"], true);
}

#[tokio::test]
async fn whatsapp_direct_and_plain_events_keep_distinct_encryption_flags() {
    let f = Fixture::new().await;
    let mut direct = f.event.clone();
    direct["sender"] = json!(BOT);
    let plain = json!({"type":"m.room.message","event_id":"$plain","sender":CONTACT,
        "unsigned":{"jaitEncrypted":true},"content":{"msgtype":"m.text","body":"plain"}});
    let snapshot = f
        .receive(bridge_state(), json!([direct, plain]), json!([f.key]))
        .await;
    assert_eq!(snapshot.messages[0].message["body"], "hello from WhatsApp");
    assert_eq!(snapshot.messages[0].message["unableToDecrypt"], false);
    assert_eq!(snapshot.messages[0].message["encrypted"], true);
    assert_eq!(snapshot.messages[1].message["encrypted"], false);
}

#[tokio::test]
async fn whatsapp_bridge_requires_matching_state_membership_and_session() {
    // All the encrypted test events are genuine. Only the declared owner,
    // sender, or envelope changes between cases.
    let f = Fixture::new().await;
    let mut untrusted = bridge_state();
    untrusted[0]["sender"] = json!(CONTACT);
    let mut other_service = bridge_state();
    other_service[0]["content"]["protocol"]["id"] = json!("telegram");
    let mut left = bridge_state();
    left[1]["content"]["membership"] = json!("leave");
    let mut other_bot = bridge_state();
    other_bot[0]["sender"] = json!("@else:local");
    other_bot[0]["content"]["bridgebot"] = json!("@else:local");
    other_bot[1]["state_key"] = json!("@else:local");
    let mut session = f.service.open_crypto_store("owner", "TEST").unwrap();
    assert_eq!(
        session.receive_matrix_room_key(USER, &f.key).as_deref(),
        Some(ROOM)
    );
    for state in [json!([]), untrusted, other_service, left, other_bot] {
        let mut room: LoadedRoom = serde_json::from_value(json!({
            "id":ROOM,"name":"Fixture","joined":true
        }))
        .unwrap();
        room.artwork = RoomArtworkState::from_sync_room(&json!({"state":{"events":state}}), true);
        room.events = parse_timeline_events([&f.event], None).0;
        assert!(!retry_cached_messages(
            std::slice::from_mut(&mut room),
            &session
        ));
        assert!(room.events[0].pending_encrypted.is_some());
    }
    let mut wrong_device = f.event.clone();
    wrong_device["content"]["sender_key"] = json!("unexpected");
    let mut outside_room = f.event.clone();
    outside_room["sender"] = json!("@other:local");
    outside_room["event_id"] = json!("$other");
    let mut malformed = f.event.clone();
    malformed["event_id"] = json!("$bad");
    malformed["content"]["ciphertext"] = json!("AAAA");
    let snapshot = f
        .receive(
            bridge_state(),
            json!([wrong_device, outside_room, malformed]),
            json!([]),
        )
        .await;
    assert_eq!(snapshot.messages.len(), 3);
    assert!(
        snapshot
            .messages
            .iter()
            .all(|message| message.message["unableToDecrypt"] == true)
    );
}

#[tokio::test]
async fn whatsapp_bridge_state_can_arrive_late_and_survive_restart() {
    let f = Fixture::new().await;
    let initial = f.receive(json!([]), json!([f.event]), json!([f.key])).await;
    assert_eq!(initial.messages[0].message["unableToDecrypt"], true);
    let mut state = bridge_state();
    state[0]["type"] = json!("uk.half-shot.bridge");
    let restored = f.receive(state, json!([]), json!([])).await;
    assert_received(&restored);
    f.service.sessions.lock().unwrap().clear();
    assert_eq!(f.service.restore_persisted(), 1);
    let after_restart = f.receive(Value::Null, Value::Null, json!([])).await;
    assert_received(&after_restart);
}

#[tokio::test]
async fn whatsapp_pagination_uses_the_same_bridge_and_encryption_flags() {
    let f = Fixture::new().await;
    f.receive(bridge_state(), json!([]), json!([f.key])).await;
    f.service
        .sessions
        .lock()
        .unwrap()
        .get_mut("owner")
        .unwrap()
        .rooms[0]
        .history = Some(HistoryCursor::Previous("earlier".to_owned()));
    f.service
        .load_earlier("owner", ROOM, |_| true)
        .await
        .unwrap();
    let sessions = f.service.sessions.lock().unwrap();
    assert_received(&messenger_snapshot(sessions.get("owner"), Some(ROOM)));
}

#[tokio::test]
async fn whatsapp_legacy_cache_refreshes_bridge_state_without_rewinding_sync() {
    let f = Fixture::new().await;
    let mut store = f.service.open_crypto_store("owner", "TEST").unwrap();
    assert_eq!(
        store.receive_matrix_room_key(USER, &f.key).as_deref(),
        Some(ROOM)
    );
    let state = bridge_state();
    let mut legacy = json!(RoomArtworkState::from_sync_room(
        &json!({"state":{"events":state}}),
        true
    ));
    legacy["bridges"][0]
        .as_object_mut()
        .unwrap()
        .remove("published_by_bot");
    let pending = parse_timeline_events([&f.event], None).0;
    {
        let mut sessions = f.service.sessions.lock().unwrap();
        let s = sessions.get_mut("owner").unwrap();
        s.rooms.push(
            serde_json::from_value(json!({
                "id":ROOM, "name":"Contact", "joined":true, "encrypted":true,
                "artwork":legacy, "events":pending
            }))
            .unwrap(),
        );
        s.next_batch = Some("old-token".into());
        s.invite_state_synced = true;
        f.service.save_session(s);
        sessions.clear();
    }
    assert_eq!(f.service.restore_persisted(), 1);
    let restored = f.receive(state, json!([]), json!([])).await;
    assert_received(&restored);
    let query = f.query.lock().unwrap().clone();
    assert!(query.contains("since=old-token") && query.contains("full_state=true"));
    f.receive(Value::Null, Value::Null, json!([])).await;
    let query = f.query.lock().unwrap().clone();
    assert!(query.contains("since=next") && !query.contains("full_state=true"));
}

#[tokio::test]
async fn whatsapp_sender_key_may_be_absent_for_a_single_bot_device() {
    let f = Fixture::new().await;
    let mut raw = f.event.clone();
    raw["content"].as_object_mut().unwrap().remove("sender_key");
    raw["content"].as_object_mut().unwrap().remove("device_id");
    f.receive(bridge_state(), json!([raw]), json!([])).await;
    let request = f.requests.lock().unwrap().first().cloned().unwrap();
    assert_eq!(
        request["messages"][BOT]["BRIDGE"]["body"]["sender_key"],
        f.event["content"]["sender_key"]
    );
    let snapshot = f.receive(Value::Null, Value::Null, json!([f.key])).await;
    assert_received(&snapshot);
}
