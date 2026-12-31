#[path = "../src/internal_driver.rs"]
mod internal_driver;
#[path = "../../../packages/gateway-rust/src/services/notification_delivery.rs"]
mod notification_delivery;
use jait_gateway::db;
use jait_gateway::services::{attention::*, json_state};
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    collections::HashMap,
    path::PathBuf,
    rc::Rc,
    sync::{Arc, Mutex},
};
#[derive(Clone)]
struct Transport {
    effects: Arc<Mutex<Vec<Value>>>,
    surfaces: Vec<String>,
    current: Rc<RefCell<Value>>,
    notifications: bool,
}
impl Transport {
    fn check(&self, name: &str) -> Result<(), String> {
        if self.current.borrow()["fail"] == name {
            Err(format!("{name} failed"))
        } else {
            Ok(())
        }
    }
}
impl AttentionTransport for Transport {
    fn live_surfaces(&self, user: Option<&str>) -> Result<Vec<String>, String> {
        self.effects
            .lock()
            .unwrap()
            .push(json!({"op":"live","user":user}));
        self.check("live")?;
        Ok(self.surfaces.clone())
    }
    fn broadcast_by_surface(
        &self,
        user: Option<&str>,
        make: &dyn Fn(&str) -> Value,
    ) -> Result<(), String> {
        self.effects.lock().unwrap().push(json!({"op":"bySurface","user":user,"events":self.surfaces.iter().map(|surface|json!({"surface":surface,"event":make(surface)})).collect::<Vec<_>>()}));
        self.check("bySurface")
    }
    fn broadcast_to_user(&self, user: &str, event: Value) -> Result<(), String> {
        self.effects
            .lock()
            .unwrap()
            .push(json!({"op":"user","user":user,"event":event}));
        self.check("user")
    }
    fn track_notification(&self, user: &str, key: &str) -> Result<bool, String> {
        if !self.notifications {
            return Ok(true);
        }
        self.effects
            .lock()
            .unwrap()
            .push(json!({"op":"track","user":user,"key":key}));
        Ok(self.current.borrow()["allowTracking"] != false)
    }
    fn read_notification(&self, user: &str, key: &str) -> Result<(), String> {
        if self.notifications {
            self.effects
                .lock()
                .unwrap()
                .push(json!({"op":"read","user":user,"key":key}));
        }
        Ok(())
    }
    fn broadcast_all(&self, event: Value) -> Result<(), String> {
        self.effects
            .lock()
            .unwrap()
            .push(json!({"op":"all","event":event}));
        self.check("all")
    }
}
struct Sink {
    id: String,
    effects: Arc<Mutex<Vec<Value>>>,
    modes: Value,
}
impl Sink {
    fn deliver(&self, op: &str, value: Value) -> SinkResult {
        self.effects
            .lock()
            .unwrap()
            .push(json!({"op":format!("sink.{op}"),"id":self.id,"value":value}));
        match self.modes[op].as_str() {
            Some("throw") => Err("sink throw".into()),
            Some("reject") => Ok(Some(Box::pin(async { Err("sink rejection".into()) }))),
            _ => Ok(None),
        }
    }
}
impl AttentionSink for Sink {
    fn raised(&self, item: &AttentionItem) -> SinkResult {
        self.deliver("raised", json!(item))
    }
    fn cleared(&self, event: &AttentionCleared) -> SinkResult {
        self.deliver("cleared", json!(event))
    }
}
async fn trace(call: &Value) -> Value {
    let effects = Arc::new(Mutex::new(vec![]));
    let current = Rc::new(RefCell::new(Value::Null));
    let now = Rc::new(RefCell::new("2026-10-20T10:00:00.000Z".to_owned()));
    let transport = Transport {
        effects: effects.clone(),
        surfaces: serde_json::from_value(
            call.get("surfaces")
                .cloned()
                .unwrap_or(json!(["web", "desktop", "android", "watch"])),
        )
        .unwrap(),
        current: current.clone(),
        notifications: call["notifications"] == true,
    };
    let resolver: Option<UserResolver> = if call["noResolver"] == true {
        None
    } else {
        let effects = effects.clone();
        let config = call.clone();
        Some(Box::new(move |session| {
            effects
                .lock()
                .unwrap()
                .push(json!({"op":"resolve","session":session}));
            if config["resolveFail"] == session {
                Err("resolver failed".into())
            } else {
                Ok(config["users"][session].as_str().map(String::from))
            }
        }))
    };
    let clock = now.clone();
    let pending = Rc::new(RefCell::new(Vec::<SinkFuture>::new()));
    let sink_pending = pending.clone();
    let mut service = AttentionService::new(
        Box::new(transport),
        resolver,
        Box::new(move || clock.borrow().clone()),
        Box::new(move |task| sink_pending.borrow_mut().push(task)),
    );
    let mut objects: HashMap<String, Arc<dyn AttentionSink>> = HashMap::new();
    let mut removers = vec![];
    let mut results = vec![];
    for step in call["steps"].as_array().unwrap() {
        *current.borrow_mut() = step.clone();
        if let Some(time) = step["now"].as_str() {
            *now.borrow_mut() = time.into();
        }
        let result: Result<Value, String> = match step["op"].as_str().unwrap() {
            "add" => {
                let id = step["id"].as_str().unwrap();
                let sink = objects
                    .entry(id.into())
                    .or_insert_with(|| {
                        Arc::new(Sink {
                            id: id.into(),
                            effects: effects.clone(),
                            modes: call["sinks"][id].clone(),
                        })
                    })
                    .clone();
                removers.push(service.add_sink(sink));
                Ok(Value::Null)
            }
            "remove" => {
                service.remove_sink(&removers[step["index"].as_u64().unwrap() as usize]);
                Ok(Value::Null)
            }
            "raise" => service
                .raise(serde_json::from_value(step["input"].clone()).unwrap())
                .map(|v| json!(v)),
            "clear" => service
                .clear(
                    serde_json::from_value(step["kind"].clone()).unwrap(),
                    step["request"].as_str().unwrap(),
                    serde_json::from_value(step["reason"].clone()).unwrap(),
                    step["device"].as_str(),
                )
                .map(|v| json!(v)),
            "list" => Ok(json!(service.list(step["user"].as_str()))),
            "get" => Ok(json!(service.get(step["key"].as_str().unwrap()))),
            _ => panic!("unknown trace step"),
        };
        results.push(result.unwrap_or_else(|e| json!({"error":e})));
        let tasks = std::mem::take(&mut *pending.borrow_mut());
        for task in tasks {
            assert!(task.await.is_ok());
        }
    }
    let effects = effects.lock().unwrap().clone();
    json!({"results":results,"effects":effects,"open":service.list(None)})
}
async fn compare(calls: Vec<Value>) {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap();
    let expected = internal_driver::call(
        &root,
        &root.join(".jait/artifacts/gateway-rust/parallel-20261020/attention/contracts"),
        json!({"version":1,"calls":calls}),
        &|| false,
    )
    .unwrap();
    for (index, call) in calls.iter().enumerate() {
        assert_eq!(trace(call).await, expected[index], "case {index}: {call}");
    }
}
fn input(kind: &str, id: &str, extra: Value) -> Value {
    let mut base = json!({"kind":kind,"requestId":id,"sessionId":"session","title":"Title","body":"Body","urgent":true,"actions":[],"link":"/chat?sessionId=session","expiresAt":null});
    base.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    base
}
fn call(steps: Vec<Value>) -> Value {
    json!({"op":"nativeattention.trace","steps":steps})
}
#[tokio::test]
async fn notification_tracking_suppresses_duplicate_delivery_and_clear_marks_read() {
    let mut trace = call(vec![
        json!({"op":"add","id":"sink"}),
        json!({"op":"raise","input":input("question","r",json!({"userId":"owner"}))}),
        json!({"op":"raise","allowTracking":false,"input":input("question","r",json!({"userId":"owner"}))}),
        json!({"op":"list","user":"owner"}),
        json!({"op":"clear","kind":"question","request":"r","reason":"cancelled"}),
        json!({"op":"clear","kind":"question","request":"r","reason":"cancelled"}),
    ]);
    trace["notifications"] = json!(true);
    compare(vec![trace]).await;
}

#[tokio::test]
async fn attention_agent_identity_survives_delivery_and_resets_on_replacement() {
    let identity = json!({
        "userId":"owner", "agentId":"reviewer", "agentName":"Ana",
        "agentRole":"Reviewer", "agentAvatar":"owl"
    });
    compare(vec![call(vec![
        json!({"op":"add","id":"sink"}),
        json!({"op":"raise","input":input("question","q",identity)}),
        json!({"op":"list","user":"owner"}),
        json!({"op":"list","user":"other"}),
        json!({"op":"raise","input":input("question","q",json!({"userId":"owner"}))}),
        json!({"op":"get","key":"question:q"}),
    ])])
    .await;
}

#[tokio::test]
async fn stable_replacement_order_and_kind_identity() {
    compare(vec![call(vec![json!({"op":"raise","input":input("consent","same",json!({"userId":"owner"}))}),json!({"op":"raise","input":input("question","same",json!({}))}),json!({"op":"raise","input":input("consent","same",json!({"title":"Replacement","createdAt":"","detail":{"questions":[{"id":"x"}]}}))}),json!({"op":"get","key":"consent:same"}),json!({"op":"list"}),json!({"op":"get","key":"missing"})])]).await;
}
#[tokio::test]
async fn owner_resolution_nullish_values_and_list_filtering() {
    let mut c = call(vec![
        json!({"op":"raise","input":input("question","resolved",json!({"userId":null}))}),
        json!({"op":"raise","input":input("question","explicit",json!({"userId":"other"}))}),
        json!({"op":"raise","input":input("question","empty",json!({"userId":""}))}),
        json!({"op":"list","user":"owner"}),
        json!({"op":"list","user":""}),
        json!({"op":"list","user":null}),
        json!({"op":"clear","kind":"question","request":"empty","reason":"cancelled","device":""}),
        json!({"op":"clear","kind":"question","request":"resolved","reason":"answered","device":"watch"}),
    ]);
    c["users"] = json!({"session":"owner"});
    compare(vec![c]).await;
}
#[tokio::test]
async fn browser_only_unknown_surface_and_unattributed_clear() {
    let mut c = call(vec![
        json!({"op":"raise","input":input("consent","r",json!({"expiresAt":"soon","createdAt":"custom"}))}),
        json!({"op":"clear","kind":"consent","request":"r","reason":"timeout"}),
        json!({"op":"clear","kind":"consent","request":"r","reason":"superseded"}),
    ]);
    c["surfaces"] = json!(["web", "unknown", "watch"]);
    c["noResolver"] = json!(true);
    compare(vec![c]).await;
}
#[tokio::test]
async fn duplicate_sink_identity_unsubscribe_and_failure_isolation() {
    let mut c = call(vec![
        json!({"op":"add","id":"bad"}),
        json!({"op":"add","id":"async"}),
        json!({"op":"add","id":"good"}),
        json!({"op":"add","id":"good"}),
        json!({"op":"raise","input":input("question","r",json!({}))}),
        json!({"op":"remove","index":3}),
        json!({"op":"raise","input":input("question","r",json!({}))}),
        json!({"op":"remove","index":3}),
        json!({"op":"remove","index":3}),
        json!({"op":"clear","kind":"question","request":"r","reason":"answered"}),
    ]);
    c["sinks"] = json!({"bad":{"raised":"throw","cleared":"reject"},"async":{"raised":"reject","cleared":"throw"}});
    compare(vec![c]).await;
}
#[tokio::test]
async fn transport_failure_order_keeps_prior_state_changes() {
    let mut calls = vec![];
    for fail in ["live", "bySurface", "all", "user"] {
        calls.push(call(vec![json!({"op":"add","id":"sink"}),json!({"op":"raise","input":input("consent","r",json!({"userId":if fail=="user" {json!("owner")} else {Value::Null}})),"fail":fail}),json!({"op":"get","key":"consent:r"}),json!({"op":"clear","kind":"consent","request":"r","reason":"cancelled","fail":fail}),json!({"op":"get","key":"consent:r"})]));
    }
    let mut resolver = call(vec![
        json!({"op":"raise","input":input("question","r",json!({}))}),
        json!({"op":"list"}),
    ]);
    resolver["resolveFail"] = json!("session");
    calls.push(resolver);
    compare(calls).await;
}
#[test]
fn exported_action_and_surface_helpers_match() {
    let requests = vec![
        json!({"questions":[]}),
        json!({"questions":[{"id":"q","options":[{"label":"a"},{"label":"a:b"},{"label":"😀"},{"label":"fourth"}],"allowFreeformInput":true}]}),
        json!({"questions":[{"id":"q","options":[],"allowFreeformInput":true}]}),
        json!({"questions":[{"id":"q","options":[{"label":"a"}],"multiSelect":true,"allowFreeformInput":true}]}),
        json!({"questions":[{"id":"q","options":[{"label":"a"}],"multiSelect":true}]}),
        json!({"questions":[{"id":"q","allowFreeformInput":true},{"id":"b"}]}),
        json!({"questions":[{"id":"none"}]}),
    ];
    let keys = vec![
        json!({"kind":"consent","request":"a:b"}),
        json!({"kind":"question","request":""}),
    ];
    let surfaces: Vec<_> = ["web", "desktop", "android", "watch", "unknown"]
        .into_iter()
        .flat_map(|surface| {
            [
                json!({"surface":surface,"live":[]}),
                json!({"surface":surface,"live":["desktop","web"]}),
            ]
        })
        .collect();
    let call = json!({"op":"nativeattention.helpers","keys":keys,"surfaces":surfaces,"questions":requests});
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap();
    let expected = internal_driver::call(
        &root,
        &root.join(".jait/artifacts/gateway-rust/parallel-20261020/attention/helpers"),
        json!({"version":1,"calls":[call]}),
        &|| false,
    )
    .unwrap();
    let actual = json!({"actions":consent_attention_actions(),"keys":keys.iter().map(|v|attention_key(serde_json::from_value(v["kind"].clone()).unwrap(),v["request"].as_str().unwrap())).collect::<Vec<_>>(),"surfaces":surfaces.iter().map(|v|should_notify_natively(v["surface"].as_str().unwrap(),&serde_json::from_value::<Vec<String>>(v["live"].clone()).unwrap())).collect::<Vec<_>>(),"questions":requests.iter().map(|v|attention_actions_for_question(&serde_json::from_value::<Vec<AttentionQuestion>>(v["questions"].clone()).unwrap())).collect::<Vec<_>>()});
    assert_eq!(actual, expected[0]);
}

#[test]
fn unread_receipts_are_owner_scoped_and_clear_on_read() {
    use notification_delivery::{external_is_unread, publish, read, track, user_is_unread};

    let db = rusqlite::Connection::open_in_memory().unwrap();
    db::migrate_database(&db).unwrap();
    let notice = json!({"id":"local","title":"Ready"});
    assert!(publish(&db, "owner", "local", &notice).unwrap());
    assert!(track(&db, "owner", "external").unwrap());

    let payload = notice.as_object().unwrap();
    assert!(user_is_unread(&db, "owner", payload).unwrap());
    assert!(external_is_unread(&db, "owner", "external").unwrap());
    assert!(!user_is_unread(&db, "other", payload).unwrap());
    assert!(!external_is_unread(&db, "other", "external").unwrap());

    assert!(read(&db, "owner", "local").unwrap());
    assert!(!user_is_unread(&db, "owner", payload).unwrap());
    assert!(external_is_unread(&db, "owner", "external").unwrap());
    assert!(read(&db, "owner", "external").unwrap());
    assert!(!external_is_unread(&db, "owner", "external").unwrap());
}

#[test]
fn persisted_notification_inbox_matches_reference_for_expiry_deduplication_and_receipts() {
    use jait_gateway::db::open_database;
    use notification_delivery::{publish, read, track, visible};

    let now = chrono::Utc::now().timestamp_millis();
    let cutoff = now - 7 * 24 * 60 * 60 * 1000;
    let steps = json!([
        {"op":"seed", "owner":"owner", "entries":[
            {"id":"recent", "createdAt": (cutoff + 60_000) as f64 + 0.5,
             "notification":{"id":"recent","title":"Seeded","body":"Body","synchronized":true}},
            {"id":"expired", "createdAt": cutoff - 60_000, "external":true},
        ]},
        {"op":"snapshot","owner":"owner"},
        {"op":"publish","owner":"owner","id":"recent"},
        {"op":"publish","owner":"owner","id":"expired"},
        {"op":"publish","owner":"other","id":"recent"},
        {"op":"track","owner":"owner","id":"tracked"},
        {"op":"track","owner":"owner","id":"tracked"},
        {"op":"snapshot","owner":"owner"},
        {"op":"read","owner":"other","id":"tracked"},
        {"op":"read","owner":"owner","id":"tracked"},
        {"op":"read","owner":"owner","id":"recent"},
        {"op":"restart"},
        {"op":"track","owner":"owner","id":"tracked"},
        {"op":"read","owner":"owner","id":"recent"},
        {"op":"publish","owner":"owner","id":"tracked"},
        {"op":"snapshot","owner":"owner"},
        {"op":"snapshot","owner":"other"},
        {"op":"seed","owner":"full","entries": (0..256).map(|id| {
            json!({"id":format!("notice-{id}"),"createdAt":now - id,"external":true})
        }).collect::<Vec<_>>()},
        {"op":"publish","owner":"full","id":"new"},
        {"op":"limits","owner":"full"},
    ]);
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap();
    let directory = root
        .join(".jait/artifacts/gateway-rust/native-notification-delivery")
        .join(uuid::Uuid::new_v4().to_string());
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("notification.sqlite");
    let mut db = open_database(&path).unwrap();
    jait_gateway::db::migrate_database(&db).unwrap();
    let mut results = Vec::new();
    for step in steps.as_array().unwrap() {
        let owner = step["owner"].as_str().unwrap_or_default();
        let id = step["id"].as_str().unwrap_or_default();
        let store = json_state::SessionStateService::new(&db);
        let scope = format!("notifications:{owner}");
        let result = match step["op"].as_str().unwrap() {
            "seed" => {
                let entries = serde_json::Map::from_iter([(
                    "notification.delivery".into(),
                    step["entries"].clone(),
                )]);
                store.set(&scope, &entries).unwrap();
                continue;
            }
            "restart" => {
                drop(db);
                db = open_database(&path).unwrap();
                continue;
            }
            "publish" => json!(
                publish(
                    &db,
                    owner,
                    id,
                    &json!({"id":id,"title":"Title","body":"Body","synchronized":true})
                )
                .unwrap()
            ),
            "track" => json!(track(&db, owner, id).unwrap()),
            "read" => json!(read(&db, owner, id).unwrap()),
            "snapshot" => {
                let deliveries = visible(&db, owner)
                    .unwrap()
                    .into_iter()
                    .map(|mut entry| {
                        let fields = entry.as_object_mut().unwrap();
                        let time = fields.remove("createdAt").unwrap();
                        fields.insert("hasTimestamp".into(), json!(time.is_number()));
                        entry
                    })
                    .collect::<Vec<_>>();
                json!(deliveries)
            }
            "limits" => {
                let rows = store
                    .get(&scope, Some(&["notification.delivery".into()]))
                    .unwrap();
                let entries = rows["notification.delivery"].as_array().unwrap();
                json!({"count":entries.len(),"first":entries.first().unwrap()["id"],"last":entries.last().unwrap()["id"]})
            }
            _ => panic!("unknown notification delivery step"),
        };
        results.push(result);
    }
    assert_eq!(results[0][0]["id"], "recent");
    assert_eq!(
        results.last().unwrap(),
        &json!({"count":256,"first":"new","last":"notice-254"})
    );
    assert_eq!(
        notification_delivery::receipt("tracked"),
        json!({"id":"tracked","sessionId":"","replaceId":"tracked","read":true})
    );
    let expected = internal_driver::call(
        &root,
        &directory,
        json!({"version":1,"calls":[{
            "op":"nativeattention.notificationDeliveries","now":now,"steps":steps,
        }]}),
        &|| false,
    )
    .unwrap();
    assert_eq!(json!(results), expected[0]);
}
