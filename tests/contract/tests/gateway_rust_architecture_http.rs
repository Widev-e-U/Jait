#[path = "../src/internal_driver.rs"]
mod internal_driver;
use jait_gateway::{
    config::GatewayConfig,
    db,
    health::HealthState,
    routes::auth::AuthState,
    runtime::Gateway,
    security::http_auth::{self, AuthUser},
};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};
fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}
async fn compare(mut call: Value) {
    let dir = root()
        .join(".jait/artifacts/gateway-rust/architecture-http")
        .join(uuid::Uuid::new_v4().to_string());
    fs::create_dir_all(&dir).unwrap();
    let project = dir.join("project");
    let name = project.to_str().unwrap();
    call["op"] = json!("nativearchitecturehttp.http");
    call["root"] = json!(name);
    let expected =
        internal_driver::call(&root(), &dir, json!({"version":1,"calls":[call]}), &|| {
            false
        })
        .unwrap()[0]
            .clone();
    assert_eq!(expected, json!({"statuses":[404,404],"fileText":null}));
    fs::remove_dir_all(&project).unwrap();
    fs::create_dir_all(&project).unwrap();
    let db = db::open_database(Path::new(":memory:")).unwrap();
    db::migrate_database(&db).unwrap();
    db.execute_batch("INSERT INTO users(id,username,password_hash,created_at,updated_at)VALUES('owner','alice','fixture','old','old'),('other','bob','fixture','old','old');").unwrap();
    let auth = AuthState::new(db, "architecture-fixture".into()).unwrap();
    let gateway = Gateway::bind_authenticated(
        GatewayConfig {
            address: "127.0.0.1:0".parse().unwrap(),
            allow_non_loopback: false,
        },
        HealthState::default(),
        auth.clone(),
    )
    .await
    .unwrap();
    let base = format!("http://{}", gateway.local_addr().unwrap());
    let (tx, rx) = tokio::sync::oneshot::channel();
    let task = tokio::spawn(gateway.serve(async {
        let _ = rx.await;
    }));
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(8))
        .build()
        .unwrap();
    let mut results = vec![];
    for step in call["steps"].as_array().unwrap() {
        let encoded = url_encode(name);
        let path = step["path"].as_str().unwrap().replace("$ROOT", &encoded);
        let mut request = client
            .request(
                step["method"].as_str().unwrap().parse().unwrap(),
                format!("{base}{path}"),
            )
            .header("host", "fixture.local")
            .header("connection", "close");
        if let Some(headers) = step["headers"].as_object() {
            for (k, v) in headers {
                request = request.header(k, v.as_str().unwrap());
            }
        }
        for (key, cookie) in [("user", false), ("cookie", true)] {
            if let Some(id) = step[key].as_str() {
                let token = http_auth::sign_auth_token(
                    &AuthUser {
                        id: id.into(),
                        username: if id == "owner" { "alice" } else { "bob" }.into(),
                    },
                    "architecture-fixture",
                )
                .unwrap();
                request = if cookie {
                    request.header("cookie", format!("jait_token={token}"))
                } else {
                    request.bearer_auth(token)
                };
            }
        }
        if let Some(raw) = step["raw"].as_str() {
            request = request.body(raw.to_string());
        } else if let Some(body) = step.get("body") {
            let encoded = serde_json::to_string(body).unwrap().replace("$ROOT", name);
            request = request.body(encoded);
            if step["headers"]["content-type"].is_null() {
                request = request.header("content-type", "application/json");
            }
        }
        let response = request.send().await.unwrap();
        let status = response.status().as_u16();
        results.push(status);
    }
    let file = fs::read_to_string(project.join(".jait/architecture.mmd")).ok();
    let actual = json!({"statuses":results,"fileText":file});
    tx.send(()).unwrap();
    task.await.unwrap().unwrap();
    auth.shutdown().await.unwrap();
    assert_eq!(actual, expected);
}
fn url_encode(value: &str) -> String {
    // URLs need only encode the project fixture's POSIX slashes and UUID-safe text.
    value.replace('%', "%25").replace('/', "%2F")
}
#[tokio::test]
async fn retired_architecture_routes_stay_unmounted_and_do_not_write_files() {
    compare(json!({"steps":[
        {"method":"PUT","path":"/api/architecture","user":"owner","body":{"projectRoot":"$ROOT","diagram":"graph TD; A-->B"}},
        {"method":"GET","path":"/api/architecture?projectRoot=$ROOT","user":"owner"}
    ]})).await;
}
