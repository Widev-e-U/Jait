//! Live Messenger snapshot projections; only cached state and transport are fixtures.
#[path = "../src/internal_driver.rs"]
mod internal_driver;
use jait_gateway::{
    services::messenger_service::{MessengerService, MessengerSession, MessengerStatus, Room},
    tools::core_jait::JaitPort,
};
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};

fn room(service: Option<&str>, direct: bool) -> Value {
    let mut summary = json!({
        "id":"!room:test","name":"Contact","membership":"join","timestamp":1,"unread":0
    });
    if let Some(service) = service {
        summary["service"] = json!(service);
    }
    let mut room = json!({
        "summary":summary,"states":[
            {"type":"m.room.member","state_key":"@peer:test","content":{"displayname":"Contact"}},
            {"type":"m.room.member","state_key":"@other:test","content":{"displayname":"Contact"}}
        ],"events":[
            {"event_id":"$peer","type":"m.room.message","sender":"@peer:test","content":{"body":"peer"}},
            {"event_id":"$other","type":"m.room.message","sender":"@other:test","content":{"body":"other"}},
            {"event_id":"$own","type":"m.room.message","sender":"@self:test","content":{"body":"own"}},
            {"event_id":"$anonymous","type":"m.room.message","content":{"body":"anonymous"}},
            {"event_id":"$empty","type":"m.room.message","sender":"","content":{"body":"empty"}}
        ]
    });
    if direct {
        room["peer"] = json!({"userId":"@peer:test","name":"Contact"});
    }
    room
}
fn presence(state: &str) -> Value {
    json!({"events":[
        {"type":"m.presence","sender":"@peer:test","content":{"presence":state,"last_active_ago":50}},
        {"type":"m.presence","sender":"@other:test","content":{"presence":"unavailable"}},
        {"type":"m.presence","sender":"@self:test","content":{"presence":"online"}}
    ]})
}
fn call(service: Option<&str>, direct: bool, steps: Vec<Value>) -> Value {
    json!({"op":"nativemessengerpresence.trace","room":room(service,direct),"steps":steps})
}
fn project(snapshot: Value) -> Value {
    let rooms: Vec<_> = snapshot["rooms"]
        .as_array()
        .unwrap()
        .iter()
        .map(|room| {
            let mut out = json!({"id":room["id"]});
            if let Some(peer) = room.get("peer") {
                out["peer"] = peer.clone();
            }
            for key in [
                "latestSender",
                "latestSenderId",
                "latestSenderAvatarUrl",
                "latestEventId",
            ] {
                if let Some(value) = room.get(key) {
                    out[key] = value.clone();
                }
            }
            out
        })
        .collect();
    let messages: Vec<_> = snapshot["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|message| {
            let mut out = json!({"id":message["id"]});
            for key in [
                "body",
                "edited",
                "readBy",
                "reactions",
                "senderId",
                "senderAvatarUrl",
                "senderPresence",
                "threadRootId",
                "replyTo",
                "bridgeStatus",
            ] {
                if let Some(value) = message.get(key) {
                    out[key] = value.clone();
                }
            }
            out
        })
        .collect();
    json!({"rooms":rooms,"messages":messages})
}
async fn native(input: &Value, root: &std::path::Path) -> Value {
    let calls = Arc::new(Mutex::new(Vec::<Value>::new()));
    let recorder = calls.clone();
    let drive_sync = input["op"] == "nativemessengerpresence.sync";
    let next_sync = Arc::new(Mutex::new(None::<Value>));
    let response = next_sync.clone();
    let checkpoint = Arc::new(tokio::sync::Notify::new());
    let sync_ready = checkpoint.clone();
    let port: JaitPort<()> = Arc::new(move |action, args, _| {
        if drive_sync {
            assert_eq!(
                action, "messenger.request",
                "unexpected sync fixture transport"
            );
            assert_eq!(args[0], "GET");
            assert_eq!(args[1], "/_matrix/client/v3/sync");
            let reply = response.lock().unwrap().take();
            return match reply {
                Some(reply) => Box::pin(async move { Ok(Some(reply)) }),
                None => {
                    sync_ready.notify_one();
                    Box::pin(std::future::pending())
                }
            };
        }
        assert_eq!(action, "messenger.presence", "unexpected fixture transport");
        recorder.lock().unwrap().extend(args);
        Box::pin(async { Ok(Some(json!({"state":"online"}))) })
    });
    let service = MessengerService::new(
        root.join(".jait/artifacts/gateway-rust/messenger-presence/native"),
        Some(port),
    );
    let connection = service.connection("owner");
    connection.set_status(MessengerStatus::Ready, None);
    connection.set_session(Some(MessengerSession {
        homeserver: "https://matrix.invalid".into(),
        user_id: "@self:test".into(),
        device_id: "fixture".into(),
        access_token: "fixture-token".into(),
        crypto_store: "fixture-store".into(),
    }));
    let room = &input["room"];
    connection.put_room(
        "!room:test",
        Room {
            summary: room["summary"].clone(),
            events: serde_json::from_value(room["events"].clone()).unwrap(),
            states: serde_json::from_value(room["states"].clone()).unwrap(),
            previous: None,
            receipts: room
                .get("receipts")
                .and_then(Value::as_object)
                .map(|receipts| {
                    receipts
                        .iter()
                        .map(|(event_id, users)| {
                            (
                                event_id.clone(),
                                users
                                    .as_object()
                                    .unwrap()
                                    .iter()
                                    .map(|(user_id, receipt)| {
                                        (
                                            user_id.clone(),
                                            serde_json::from_value(receipt.clone()).unwrap(),
                                        )
                                    })
                                    .collect(),
                            )
                        })
                        .collect()
                })
                .unwrap_or_default(),
            peer: room
                .get("peer")
                .map(|peer| serde_json::from_value(peer.clone()).unwrap()),
        },
    );
    if input["op"] == "nativemessengerpresence.probe" {
        connection.probe_presence("!room:test", &()).await;
        return json!({
            "calls":calls.lock().unwrap().clone(),
            "snapshot":project(json!(connection.snapshot(Some("!room:test"))))
        });
    }
    let mut trace = Vec::new();
    for update in input["steps"].as_array().unwrap() {
        if drive_sync {
            *next_sync.lock().unwrap() = Some(update.clone());
            // The following blocked poll starts only after the previous response is applied.
            tokio::time::timeout(Duration::from_secs(5), async {
                tokio::select! {
                    _ = checkpoint.notified() => {}
                    _ = connection.sync_loop(&()) => panic!("fixture sync loop stopped unexpectedly"),
                }
            }).await.expect("sync fixture must reach its next poll");
        } else {
            connection.track_presence(update);
        }
        trace.push(project(json!(connection.snapshot(Some("!room:test")))));
    }
    json!({
        "trace":trace,
        "other":project(json!(service.connection("other").snapshot(Some("!room:test"))))
    })
}
async fn compare(calls: Vec<Value>) {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap();
    let expected = internal_driver::call(
        &root,
        &root.join(".jait/artifacts/gateway-rust/messenger-presence"),
        json!({"version":1,"calls":calls}),
        &|| false,
    )
    .unwrap();
    let expected = expected.as_array().unwrap();
    for (call, expected) in calls.iter().zip(expected) {
        assert_eq!(
            numeric(native(call, &root).await),
            numeric(expected.clone()),
            "call={call:?}"
        );
    }
}
fn numeric(value: Value) -> Value {
    match value {
        Value::Number(number) => json!(number.as_f64().unwrap()),
        Value::Array(values) => Value::Array(values.into_iter().map(numeric).collect()),
        Value::Object(values) => Value::Object(
            values
                .into_iter()
                .map(|(key, value)| (key, numeric(value)))
                .collect(),
        ),
        value => value,
    }
}

#[tokio::test]
async fn matrix_presence_preserves_sender_identity_and_omits_own_and_missing_presence() {
    compare(
        ["online", "unavailable", "offline"]
            .map(|state| call(Some("Matrix"), true, vec![presence(state)]))
            .into(),
    )
    .await;
}

#[tokio::test]
async fn bridged_offline_is_unknown_for_peers_and_absent_for_senders() {
    compare(
        [
            Some("Teams"),
            Some("WhatsApp"),
            Some("Slack"),
            Some("Discord"),
            None,
        ]
        .map(|service| call(service, true, vec![presence("offline")]))
        .into(),
    )
    .await;
}

#[tokio::test]
async fn positive_signals_remain_visible_in_direct_and_group_bridge_rooms() {
    let mut calls = Vec::new();
    for service in ["Matrix", "Teams", "WhatsApp"] {
        for direct in [true, false] {
            calls.push(call(
                Some(service),
                direct,
                vec![
                    presence("online"),
                    presence("unavailable"),
                    presence("offline"),
                ],
            ));
        }
    }
    compare(calls).await;
}

#[tokio::test]
async fn unknown_and_invalid_updates_do_not_replace_cached_signals_or_leak_to_other_owners() {
    compare(vec![call(
        Some("Matrix"),
        true,
        vec![
            json!({"events":[]}),
            presence("online"),
            presence("unknown"),
            presence("invalid"),
            json!({"events":[
                {"type":"m.presence","sender":"@peer:test","content":{"presence":"offline","last_active_ago":-1}}
            ]}),
        ],
    )])
    .await;
}

#[tokio::test]
async fn presence_probes_only_target_direct_matrix_peers() {
    let mut calls = Vec::new();
    for service in [Some("Matrix"), Some("Teams"), Some("WhatsApp"), None] {
        for direct in [true, false] {
            let mut input = call(service, direct, vec![]);
            input["op"] = json!("nativemessengerpresence.probe");
            calls.push(input);
        }
    }
    compare(calls).await;
}

fn thread_call(relation: Value) -> Value {
    let mut input = call(Some("Teams"), false, vec![presence("online")]);
    input["room"]["events"].as_array_mut().unwrap().push(json!({
        "event_id":"$thread","type":"m.room.message","sender":"@peer:test",
        "origin_server_ts":1,"content":{"body":"thread reply","m.relates_to":relation}
    }));
    input
}

#[tokio::test]
async fn thread_messages_keep_roots_even_when_history_is_missing_and_other_relations_stay_hidden() {
    let mut calls = Vec::new();
    for root in [
        json!("$peer"),
        json!("$unloaded"),
        json!(""),
        Value::Null,
        json!(42),
    ] {
        calls.push(thread_call(json!({"rel_type":"m.thread","event_id":root})));
    }
    for relation in [
        json!({}),
        json!({"rel_type":""}),
        json!({"rel_type":null}),
        json!({"rel_type":false}),
        json!({"rel_type":0}),
        json!({"rel_type":true}),
        json!({"rel_type":1}),
        json!({"rel_type":{}}),
        json!({"rel_type":[]}),
        json!({"rel_type":"m.reference","event_id":"$peer"}),
        json!({"rel_type":"m.annotation","event_id":"$peer"}),
    ] {
        calls.push(thread_call(relation));
    }
    compare(calls).await;
}

#[tokio::test]
async fn thread_fallback_reply_is_suppressed_only_for_literal_true_with_a_nonempty_root() {
    let mut calls = Vec::new();
    for root in [json!("$peer"), json!("$unloaded"), json!(""), Value::Null] {
        for falling_back in [
            json!(true),
            json!(false),
            Value::Null,
            json!("true"),
            json!(1),
        ] {
            calls.push(thread_call(json!({
                "rel_type":"m.thread","event_id":root,"is_falling_back":falling_back,
                "m.in_reply_to":{"event_id":"$peer"}
            })));
        }
    }
    compare(calls).await;
}

#[tokio::test]
async fn thread_edits_keep_original_roots_with_reactions_receipts_and_redacted_parents() {
    let mut input = thread_call(json!({
        "rel_type":"m.thread","event_id":"$peer","m.in_reply_to":{"event_id":"$peer"}
    }));
    input["room"]["events"].as_array_mut().unwrap().extend([
        json!({
            "event_id":"$edit","type":"m.room.message","sender":"@peer:test","origin_server_ts":2,
            "content":{"m.relates_to":{"rel_type":"m.replace","event_id":"$thread"},
                "m.new_content":{"body":"updated","m.relates_to":{"rel_type":"m.thread","event_id":"$wrong-root"}}}
        }),
        json!({
            "event_id":"$forged","type":"m.room.message","sender":"@other:test","origin_server_ts":3,
            "content":{"m.relates_to":{"rel_type":"m.replace","event_id":"$thread"},"m.new_content":{"body":"forged"}}
        }),
        json!({
            "event_id":"$reaction","type":"m.reaction","sender":"@self:test",
            "content":{"m.relates_to":{"rel_type":"m.annotation","event_id":"$thread","key":"+1"}}
        }),
        json!({
            "event_id":"$other-reaction","type":"m.reaction","sender":"@other:test",
            "content":{"m.relates_to":{"rel_type":"m.annotation","event_id":"$thread","key":"+1"}}
        }),
        json!({"event_id":"$redact-reaction","type":"m.room.redaction","redacts":"$reaction","content":{}}),
        json!({
            "event_id":"$child","type":"m.room.message","sender":"@self:test",
            "content":{"body":"child","m.relates_to":{"rel_type":"m.thread","event_id":"$thread",
                "m.in_reply_to":{"event_id":"$thread"}}}
        }),
    ]);
    input["room"]["receipts"] = json!({
        "$thread":{"@reader:test":{"ts":101}},
        "$child":{"@reader:test":{"ts":202}}
    });
    let mut redacted = input.clone();
    redacted["room"]["events"]
        .as_array_mut()
        .unwrap()
        .push(json!({"event_id":"$redact-thread","type":"m.room.redaction","redacts":"$thread","content":{}}));
    compare(vec![input, redacted]).await;
}

fn receipt_call(receipts: Value, bridge: Option<Value>) -> Value {
    let mut input = call(Some("Matrix"), false, vec![json!({"events":[]})]);
    input["room"]["receipts"] = receipts;
    if let Some(bridge) = bridge {
        input["room"]["states"].as_array_mut().unwrap().push(bridge);
    }
    input
}

#[tokio::test]
async fn bridge_state_identifies_bot_receipts_without_guessing_from_user_names() {
    let mut calls = Vec::new();
    for (kind, bot) in [
        ("m.bridge", json!("@bridge:test")),
        ("uk.half-shot.bridge", json!("@bridge:test")),
        ("m.room.topic", json!("@bridge:test")),
        ("m.bridge", Value::Null),
        ("m.bridge", json!("")),
        ("m.bridge", json!(42)),
    ] {
        calls.push(receipt_call(
            json!({"$own":{
                "@bridge:test":{"ts":30},
                "@reader:test":{"ts":31},
                "@self:test":{"ts":32}
            }}),
            Some(json!({"type":kind,"state_key":"bridge","content":{"bridgebot":bot}})),
        ));
    }
    let mut multiple = receipt_call(
        json!({"$own":{
            "@bridge:test":{"ts":30},
            "@second-bridge:test":{"ts":31},
            "@reader:test":{"ts":32}
        }}),
        Some(json!({"type":"m.bridge","state_key":"first","content":{"bridgebot":"@bridge:test"}})),
    );
    multiple["room"]["states"]
        .as_array_mut()
        .unwrap()
        .push(json!({
            "type":"uk.half-shot.bridge","state_key":"second",
            "content":{"bridgebot":"@second-bridge:test"}
        }));
    calls.push(multiple);
    compare(calls).await;
}

#[tokio::test]
async fn main_timeline_receipts_preserve_reference_scope_and_falsy_legacy_values() {
    let mut calls = vec![receipt_call(
        json!({"$own":{"@reader:test":{"ts":1}}}),
        None,
    )];
    for scope in [
        Value::Null,
        json!(false),
        json!(0),
        json!(""),
        json!("main"),
        json!("$thread"),
        json!("Main"),
        json!(true),
        json!(1),
        json!([]),
        json!({}),
    ] {
        calls.push(receipt_call(
            json!({"$own":{"@reader:test":{"ts":1,"thread_id":scope}}}),
            None,
        ));
    }
    compare(calls).await;
}

#[tokio::test]
async fn later_thread_watermarks_do_not_displace_earlier_main_reads_or_leak_bridge_reads() {
    compare(vec![receipt_call(
        json!({
            "$peer":{"@reader:test":{"ts":10,"thread_id":"main"}},
            "$other":{"@other-reader:test":{"ts":15}},
            "$own":{
                "@reader:test":{"ts":20,"thread_id":"$thread"},
                "@thread-reader:test":{"ts":21,"thread_id":"$thread"},
                "@bridge:test":{"ts":22},
                "@self:test":{"ts":23,"thread_id":"main"}
            },
            "$missing":{"@reader:test":{"ts":100,"thread_id":"main"}}
        }),
        Some(json!({
            "type":"m.bridge","state_key":"bridge","content":{"bridgebot":"@bridge:test"}
        })),
    )])
    .await;
}

fn avatar_member(user: &str, avatar: Value) -> Value {
    json!({
        "type":"m.room.member","state_key":user,
        "content":{"membership":"join","displayname":"Contact","avatar_url":avatar}
    })
}

#[tokio::test]
async fn sender_avatars_use_matching_member_mxc_metadata_not_names_or_room_artwork() {
    let mut calls = Vec::new();
    for avatar in [
        Value::Null,
        json!(false),
        json!(42),
        json!([]),
        json!({"url":"mxc://fixture/object"}),
        json!(""),
        json!("https://example.invalid/avatar"),
        json!("javascript:ignored"),
        json!("MXC://fixture/case"),
        json!(" mxc://fixture/space"),
        json!("mxc://"),
        json!("mxc://fixture/peer"),
        json!("mxc://fixture/\u{4e2d}\u{1f980}"),
        json!(format!("mxc://fixture/{}", "x".repeat(5000))),
    ] {
        let mut input = call(Some("Matrix"), false, vec![json!({"events":[]})]);
        input["room"]["summary"]["avatarUrl"] = json!("mxc://fixture/room");
        input["room"]["states"] = json!([
            avatar_member("@peer:test", avatar),
            avatar_member("@other:test", json!("mxc://fixture/other")),
            avatar_member("@self:test", json!("mxc://fixture/self")),
        ]);
        calls.push(input);
    }
    compare(calls).await;
}

#[tokio::test]
async fn sender_avatars_follow_original_authors_through_edits_threads_and_undecryptable_events() {
    let mut input = call(Some("Matrix"), false, vec![json!({"events":[]})]);
    input["room"]["states"] = json!([
        avatar_member("@peer:test", json!("mxc://fixture/first-member")),
        avatar_member("@peer:test", json!("mxc://fixture/duplicate-member")),
    ]);
    input["room"]["events"][1]["content"]["avatar_url"] = json!("mxc://fixture/message-spoof");
    input["room"]["events"].as_array_mut().unwrap().extend([
        json!({
            "type":"m.room.message","event_id":"$edit","sender":"@peer:test","origin_server_ts":2,
            "content":{"m.relates_to":{"rel_type":"m.replace","event_id":"$peer"},
                "m.new_content":{"body":"updated","avatar_url":"mxc://fixture/edit-spoof"}}
        }),
        json!({
            "type":"m.room.message","event_id":"$forged","sender":"@other:test","origin_server_ts":3,
            "content":{"m.relates_to":{"rel_type":"m.replace","event_id":"$peer"},
                "m.new_content":{"body":"forged","avatar_url":"mxc://fixture/forged-spoof"}}
        }),
        json!({
            "type":"m.room.message","event_id":"$thread","sender":"@peer:test",
            "content":{"body":"thread","m.relates_to":{"rel_type":"m.thread","event_id":"$unloaded"}}
        }),
        json!({"type":"m.room.encrypted","event_id":"$encrypted","sender":"@peer:test","content":{}}),
    ]);
    compare(vec![input]).await;
}

#[tokio::test]
async fn sync_refreshes_latest_sender_identity_and_clears_obsolete_profile_fields() {
    let mut input = call(Some("Matrix"), false, vec![]);
    input["op"] = json!("nativemessengerpresence.sync");
    input["room"]["events"] = json!([]);
    input["room"]["states"] = json!([]);
    input["steps"] = json!([
        {"next_batch":"one","rooms":{"join":{"!room:test":{
            "state":{"events":[
                avatar_member("@peer:test", json!("mxc://fixture/peer")),
                avatar_member("@other:test", json!("mxc://fixture/other"))
            ]},
            "timeline":{"events":[
                {"type":"m.room.message","event_id":"$peer","sender":"@peer:test","origin_server_ts":1,"content":{"body":"first"}},
                {"type":"m.room.message","event_id":"$other","sender":"@other:test","origin_server_ts":2,"content":{"body":"second"}}
            ]}
        }}}},
        {"next_batch":"two","rooms":{"join":{"!room:test":{
            "state":{"events":[avatar_member("@other:test", json!("mxc://fixture/refreshed"))]}
        }}}},
        {"next_batch":"three","rooms":{"join":{"!room:test":{
            "state":{"events":[{"type":"m.room.member","state_key":"@other:test",
                "content":{"membership":"join","displayname":"Updated contact"}}]}
        }}}},
        {"next_batch":"four","rooms":{"join":{"!room:test":{
            "timeline":{"events":[
                {"type":"m.room.message","event_id":"$own","sender":"@self:test","origin_server_ts":3,"content":{"body":"own"}}
            ]}
        }}}},
        {"next_batch":"five","rooms":{"join":{"!room:test":{
            "timeline":{"events":[
                {"type":"m.room.redaction","event_id":"$redact-own","redacts":"$own","content":{}},
                {"type":"m.room.redaction","event_id":"$redact-other","redacts":"$other","content":{}},
                {"type":"m.room.redaction","event_id":"$redact-peer","redacts":"$peer","content":{}}
            ]}
        }}}}
    ]);
    let mut empty = input.clone();
    empty["room"]["summary"]["latestSender"] = json!("stale");
    empty["room"]["summary"]["latestSenderId"] = json!("@stale:test");
    empty["room"]["summary"]["latestSenderAvatarUrl"] = json!("mxc://fixture/stale");
    empty["room"]["summary"]["latestEventId"] = json!("$stale");
    empty["steps"] = json!([{"rooms":{"join":{"!room:test":{}}}}]);
    compare(vec![input, empty]).await;
}

fn bridge_event(id: &str, sender: Value, target: Value, status: Value, recipients: Value) -> Value {
    json!({
        "event_id":id,"type":"com.beeper.message_send_status","sender":sender,
        "content":{"m.relates_to":{"rel_type":"m.reference","event_id":target},
            "status":status,"delivered_to_users":recipients}
    })
}

fn bridge_call(events: Vec<Value>, receipts: Value) -> Value {
    let mut input = receipt_call(
        receipts,
        Some(
            json!({"type":"m.bridge","state_key":"bridge","content":{"bridgebot":"@bridge:test"}}),
        ),
    );
    input["room"]["events"]
        .as_array_mut()
        .unwrap()
        .extend(events);
    input
}

#[tokio::test]
async fn bridge_receipts_acknowledge_only_the_exact_owned_main_timeline_message() {
    let mut calls = Vec::new();
    for scope in [
        Value::Null,
        json!(false),
        json!(0),
        json!(""),
        json!("main"),
        json!("$thread"),
        json!(true),
        json!([]),
        json!({}),
    ] {
        for target in ["$own", "$peer", "$missing"] {
            calls.push(bridge_call(
                vec![],
                json!({(target):{
                    "@bridge:test":{"ts":50,"thread_id":scope}
                }}),
            ));
        }
    }
    let mut later = bridge_call(
        vec![],
        json!({
            "$own-later":{"@bridge:test":{"ts":50}},
            "$own":{"@reader:test":{"ts":51}}
        }),
    );
    later["room"]["events"].as_array_mut().unwrap().push(json!({
        "event_id":"$own-later","type":"m.room.message","sender":"@self:test","content":{"body":"later"}
    }));
    calls.push(later);
    compare(calls).await;
}

#[tokio::test]
async fn bridge_status_requires_the_declared_bot_an_owned_reference_and_explicit_valid_recipients()
{
    let event = || {
        bridge_event(
            "$status",
            json!("@bridge:test"),
            json!("$own"),
            json!("SUCCESS"),
            json!(["@recipient:test"]),
        )
    };
    let mut calls = Vec::new();
    for sender in [
        json!("@bridge:test"),
        json!("@other:test"),
        Value::Null,
        json!(""),
    ] {
        let mut value = event();
        value["sender"] = sender;
        calls.push(bridge_call(vec![value], json!({})));
    }
    for target in [
        json!("$own"),
        json!("$peer"),
        json!("$missing"),
        json!(""),
        Value::Null,
        json!(42),
    ] {
        let mut value = event();
        value["content"]["m.relates_to"]["event_id"] = target;
        calls.push(bridge_call(vec![value], json!({})));
    }
    for relation in [
        json!("m.reference"),
        json!("m.thread"),
        json!("m.annotation"),
        Value::Null,
        json!(42),
    ] {
        let mut value = event();
        value["content"]["m.relates_to"]["rel_type"] = relation;
        calls.push(bridge_call(vec![value], json!({})));
    }
    for status in [json!("UNKNOWN"), json!("success"), Value::Null, json!(true)] {
        let mut value = event();
        value["content"]["status"] = status;
        calls.push(bridge_call(vec![value], json!({})));
    }
    for recipients in [
        Value::Null,
        json!(" @recipient:test"),
        json!({}),
        json!([]),
        json!([
            null,
            false,
            42,
            {},
            [],
            "invalid",
            "@:test",
            "@user:",
            "@self:test",
            "@bridge:test"
        ]),
        json!(["@recipient:test"]),
        json!(["@user:server:port"]),
        json!(["@user:\u{0085}server"]),
        json!(["@\u{0085}user:server"]),
        json!(["@user:\u{feff}server"]),
        json!(["@\u{feff}user:server"]),
        json!(["@user:ser ver"]),
        json!(["@user:ser\tver"]),
        json!([format!("@{}:{}", "u".repeat(600), "s".repeat(600))]),
    ] {
        let mut value = event();
        value["content"]["delivered_to_users"] = recipients;
        calls.push(bridge_call(vec![value], json!({})));
    }
    let mut second_bot = event();
    second_bot["content"]["delivered_to_users"] = json!(["@second-bridge:test"]);
    let mut input = bridge_call(vec![second_bot], json!({}));
    input["room"]["states"].as_array_mut().unwrap().push(json!({
        "type":"uk.half-shot.bridge","state_key":"second","content":{"bridgebot":"@second-bridge:test"}
    }));
    calls.push(input);
    compare(calls).await;
}

#[tokio::test]
async fn bridge_delivery_survives_retry_updates_but_failures_and_recovery_follow_arrival_order() {
    let mut events = Vec::new();
    let mut calls = Vec::new();
    for (index, (status, recipients)) in [
        ("SUCCESS", json!([])),
        ("PENDING", Value::Null),
        ("SUCCESS", json!(["@recipient:test"])),
        ("SUCCESS", json!([])),
        ("PENDING", Value::Null),
        ("FAIL_RETRIABLE", Value::Null),
        ("FAIL_PERMANENT", Value::Null),
        ("SUCCESS", Value::Null),
        ("FAIL_RETRIABLE", Value::Null),
        ("UNKNOWN", Value::Null),
        ("SUCCESS", json!(["@recipient:test"])),
    ]
    .into_iter()
    .enumerate()
    {
        let mut event = bridge_event(
            &format!("$status-{index}"),
            json!("@bridge:test"),
            json!("$own"),
            json!(status),
            recipients,
        );
        event["origin_server_ts"] = json!(1000 - index);
        events.push(event);
        calls.push(bridge_call(
            events.clone(),
            json!({"$own":{"@bridge:test":{"ts":5000}}}),
        ));
    }
    let delivered = bridge_event(
        "$delivered",
        json!("@bridge:test"),
        json!("$own"),
        json!("SUCCESS"),
        json!(["@recipient:test"]),
    );
    calls.push(bridge_call(vec![
        delivered.clone(),
        json!({"event_id":"$redact-status","type":"m.room.redaction","redacts":"$delivered","content":{}}),
    ], json!({"$own":{"@bridge:test":{"ts":50}}})));
    let mut redacted_failure = bridge_event(
        "$failed",
        json!("@bridge:test"),
        json!("$own"),
        json!("FAIL_PERMANENT"),
        Value::Null,
    );
    redacted_failure["unsigned"] = json!({"redacted_because":{}});
    calls.push(bridge_call(
        vec![delivered.clone(), redacted_failure],
        json!({}),
    ));
    calls.push(bridge_call(vec![
        delivered,
        json!({"event_id":"$redact-message","type":"m.room.redaction","redacts":"$own","content":{}}),
    ], json!({})));
    compare(calls).await;
}
