//! Drive Outlook changes through the real HTTP tool and consent routes.
//! The provider terminates on loopback, including the signed upload session.
use super::{Gateway, connect_via_oauth, register};
use axum::{
    Json, Router,
    body::Bytes,
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, Method, StatusCode, Uri},
    response::{IntoResponse, Response},
    routing::any,
};
use serde_json::{Value, json};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
const ADDRESS: &str = "refresh-owner@outlook.example";
const ATTACHMENT: &[u8] = b"\0project\xff";
const SESSION: &str =
    "https://outlook.office.com/api/v2.0/me/AttachmentSessions('fixture')?token=private-session";
const NEXT: &str = "https://graph.microsoft.com/v1.0/me/mailFolders?$skip=50";

#[derive(Clone, Default)]
struct Graph {
    on_attachments: Arc<Mutex<Option<Box<dyn FnOnce() + Send>>>>,
    revision: Arc<AtomicUsize>,
    writes: Arc<Mutex<Vec<(String, Value)>>>,
    unauthorized: Arc<AtomicUsize>,
    downloads: Arc<AtomicUsize>,
    fail_offset: Arc<AtomicUsize>,
}

fn error(code: StatusCode) -> Response {
    (code, Json(json!({}))).into_response()
}
fn upload(mock: &Graph, method: Method, uri: &Uri, headers: &HeaderMap, body: Bytes) -> Response {
    if headers.contains_key("authorization") || uri.query() != Some("token=private-session") {
        mock.unauthorized.fetch_add(1, Ordering::SeqCst);
        return error(StatusCode::UNAUTHORIZED);
    }
    if method == Method::DELETE {
        mock.writes
            .lock()
            .unwrap()
            .push(("cancel".into(), Value::Null));
        return StatusCode::NO_CONTENT.into_response();
    }
    if method != Method::PUT
        || headers["content-type"] != "application/octet-stream"
        || !body.iter().all(|v| *v == 12)
    {
        return error(StatusCode::BAD_REQUEST);
    }
    let range = headers["content-range"].to_str().unwrap();
    let len = headers["content-length"]
        .to_str()
        .unwrap()
        .parse::<usize>()
        .unwrap();
    assert_eq!(len, body.len());
    mock.writes
        .lock()
        .unwrap()
        .push(("chunk".into(), json!([range, len])));
    if mock.fail_offset.load(Ordering::SeqCst) != 0 {
        return Json(json!({"nextExpectedRanges":["0"],"uploadUrl":SESSION})).into_response();
    }
    match range {
        "bytes 0-2097151/3000000" => {
            Json(json!({"nextExpectedRanges":["2097152"]})).into_response()
        }
        "bytes 2097152-2999999/3000000" => (
            StatusCode::CREATED,
            [(
                "location",
                "https://outlook.office.com/api/v2.0/Attachments('file%2B%2F%3D')",
            )],
        )
            .into_response(),
        _ => error(StatusCode::BAD_REQUEST),
    }
}
async fn provider(
    State(mock): State<Graph>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if method == Method::POST && uri.path() == "/login.microsoftonline.com/common/oauth2/v2.0/token"
    {
        return Json(json!({"access_token":"mock-outlook-access","refresh_token":"mock-outlook-refresh","expires_in":3600})).into_response();
    }
    if uri.path() == "/outlook.office.com/api/v2.0/me/AttachmentSessions('fixture')" {
        return upload(&mock, method, &uri, &headers, body);
    }
    let Some(path) = uri.path().strip_prefix("/graph.microsoft.com/v1.0/me") else {
        return error(StatusCode::NOT_FOUND);
    };
    if headers.get("authorization").and_then(|v| v.to_str().ok())
        != Some("Bearer mock-outlook-access")
    {
        mock.unauthorized.fetch_add(1, Ordering::SeqCst);
        return error(StatusCode::UNAUTHORIZED);
    }
    let attachment = json!({"id":"a/1","@odata.type":"#microsoft.graph.fileAttachment","name":"report.dat","size":ATTACHMENT.len(),"contentType":"application/octet-stream","contentBytes":"private-bytes"});
    let request = if body.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&body).unwrap()
    };
    if method != Method::GET {
        mock.writes
            .lock()
            .unwrap()
            .push((path.to_owned(), request.clone()));
    }
    let result = match (method.as_str(), path) {
        ("GET", "") => json!({"mail":ADDRESS}),
        ("GET", "/mailFolders/inbox/messages") => json!({"value":[]}),
        ("GET", "/mailFolders") if uri.query() == Some("$skip=50") => json!({"value":[]}),
        ("GET", "/mailFolders") => {
            json!({"value":[{"id":"inbox","displayName":"Inbox","unreadItemCount":2}],"@odata.nextLink":NEXT})
        }
        ("GET", "/mailFolders/inbox/messageRules") => {
            json!({"value":[{"id":"one","displayName":"Priority","sequence":1,"isEnabled":true}]})
        }
        ("GET", "/messages/draft") => {
            json!({"id":"draft","isDraft":true,"changeKey":mock.revision.load(Ordering::SeqCst).to_string(),"subject":"Review","body":{"contentType":"Text","content":"Hello\n\nLocal fixture"},"bccRecipients":[{"emailAddress":{"address":"private@example.test"}}],"hasAttachments":true})
        }
        ("GET", "/messages/draft/attachments") => {
            let action = mock.on_attachments.lock().unwrap().take();
            if let Some(action) = action {
                action();
            }
            json!({"value":[attachment]})
        }
        ("GET", "/messages/draft/attachments/a%2F1") => attachment,
        ("GET", "/messages/draft/attachments/a%2F1/$value") => {
            mock.downloads.fetch_add(1, Ordering::SeqCst);
            return ATTACHMENT.into_response();
        }
        ("GET", "/messages/draft/attachments/reference") => {
            json!({"id":"reference","@odata.type":"#microsoft.graph.referenceAttachment"})
        }
        ("GET", "/messages/draft/attachments/huge") => json!({"id":"huge","size":26_214_401}),
        ("POST", "/messages/draft/attachments") => {
            json!({"id":"attached","name":request["name"],"@odata.type":"#microsoft.graph.fileAttachment"})
        }
        ("POST", "/messages/draft/attachments/createUploadSession") => json!({"uploadUrl":SESSION}),
        ("POST", "/messages/draft/send") => return StatusCode::ACCEPTED.into_response(),
        ("DELETE", "/messages/draft/attachments/a%2F1") => {
            return StatusCode::NO_CONTENT.into_response();
        }
        ("PATCH", "/messages/draft") => {
            json!({"id":"draft","isRead":request["isRead"],"flag":request["flag"]})
        }
        _ => return error(StatusCode::NOT_FOUND),
    };
    Json(result).into_response()
}

struct Fixture {
    gw: Gateway,
    http: reqwest::Client,
    owner: String,
    account: String,
    session: String,
    #[cfg(target_os = "linux")]
    project: std::path::PathBuf,
    graph: Graph,
}

impl Fixture {
    async fn start() -> Self {
        let graph = Graph::default();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let app = Router::new()
            .route("/{*path}", any(provider))
            .layer(DefaultBodyLimit::max(5 * 1024 * 1024))
            .with_state(graph.clone());
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        let gw = Gateway::spawn(&base);
        let http = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(30))
            .build()
            .unwrap();
        let owner = register(&http, &gw.base, "graph-owner", None).await;
        let account = connect_via_oauth(
            &http,
            &gw,
            &owner,
            "outlook",
            "d4529e37-b0f0-424c-8e36-ece9b790a74e",
            ADDRESS,
        )
        .await;
        let project = gw.directory.join("active-project");
        std::fs::create_dir(&project).unwrap();
        let session = http
            .post(format!("{}/api/sessions", gw.base))
            .bearer_auth(&owner)
            .json(&json!({"projectPath":project}))
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        assert!(session["projectId"].is_string(), "{session}");
        Self {
            gw,
            http,
            owner,
            account,
            session: session["id"].as_str().unwrap().to_owned(),
            #[cfg(target_os = "linux")]
            project,
            graph,
        }
    }
    fn post(&self, path: &str) -> reqwest::RequestBuilder {
        self.http
            .post(format!("{}/api/{path}", self.gw.base))
            .bearer_auth(&self.owner)
    }
    fn tool(&self, name: &str, input: Value) -> reqwest::RequestBuilder {
        self.post("tools/execute").json(
            &json!({"sessionId":self.session,"tool":name,"input":input,"consentTimeoutMs":15000}),
        )
    }
    async fn run(&self, name: &str, input: Value) -> Value {
        self.tool(name, input)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap()
    }
    async fn reviewed(
        &self,
        name: &str,
        input: Value,
        approve: bool,
        before: impl FnOnce(&Value),
    ) -> Value {
        let count = self.graph.writes.lock().unwrap().len();
        let request = self.tool(name, input);
        let running =
            tokio::spawn(
                async move { request.send().await.unwrap().json::<Value>().await.unwrap() },
            );
        let sending = name == "email_draft_send";
        let endpoint = if sending {
            "user-questions/requests"
        } else {
            "consent/pending"
        };
        let pending = tokio::time::timeout(Duration::from_secs(12), async {
            loop {
                let pending = self
                    .http
                    .get(format!("{}/api/{endpoint}", self.gw.base))
                    .bearer_auth(&self.owner)
                    .send()
                    .await
                    .unwrap()
                    .json::<Value>()
                    .await
                    .unwrap();
                if let Some(prompt) = pending["requests"].as_array().and_then(|a| a.first()) {
                    break Some(prompt.clone());
                }
                if running.is_finished() {
                    break None;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();
        let Some(prompt) = pending else {
            panic!("No review for {name} {}", running.await.unwrap())
        };
        if sending {
            let text = prompt["questions"][0]["question"].as_str().unwrap();
            let preview: Value = serde_json::from_str(text.split_once("\n\n").unwrap().1).unwrap();
            assert_eq!(prompt["sessionId"], self.session);
            assert_eq!(preview["accountId"], self.account);
            assert_eq!(preview["mailbox"]["email"], ADDRESS);
            before(&preview);
            assert_eq!(self.graph.writes.lock().unwrap().len(), count);
            let choice = if approve { "Send" } else { "Cancel" };
            let target = format!(
                "user-questions/requests/{}/submit",
                prompt["id"].as_str().unwrap()
            );
            assert!(
                self.post(&target)
                    .json(&json!({"answers":{"delivery":{"selected":[choice]}}}))
                    .send()
                    .await
                    .unwrap()
                    .status()
                    .is_success()
            );
        } else {
            assert_eq!(prompt["sessionId"], self.session);
            assert_eq!(prompt["toolName"], name);
            assert_eq!(prompt["individualApproval"], true);
            assert_ne!(prompt["canApproveForever"], true);
            assert_eq!(prompt["preview"]["accountId"], self.account);
            assert_eq!(prompt["preview"]["mailbox"]["email"], ADDRESS);
            before(&prompt["preview"]);
            assert_eq!(self.graph.writes.lock().unwrap().len(), count);
            let action = if approve { "approve" } else { "reject" };
            let applied = self
                .post(&format!(
                    "consent/{}/{action}",
                    prompt["id"].as_str().unwrap()
                ))
                .json(&json!({}))
                .send()
                .await
                .unwrap();
            assert!(applied.status().is_success());
        }

        let result = running.await.unwrap();
        assert_eq!(self.graph.unauthorized.load(Ordering::SeqCst), 0);
        for secret in [
            "mock-outlook-access",
            "mock-outlook-refresh",
            "private-session",
            "private-bytes",
        ] {
            assert!(!result.to_string().contains(secret));
            assert!(!prompt.to_string().contains(secret));
        }
        result
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mail_tools_outlook_rechecks_authority_before_submitting_a_reviewed_draft() {
    let f = Fixture::start().await;
    let path = f.gw.directory.join("state/gateway.sqlite");
    let db = rusqlite::Connection::open(&path).unwrap();
    let (owner, root): (String, String) = db
        .query_row(
            "SELECT user_id,project_path FROM sessions WHERE id=?1",
            [&f.session],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    let send = "email_draft_send";
    for change in ["tool", "chat", "mailbox", "deleted"] {
        let path = path.clone();
        let user = owner.clone();
        let session = f.session.clone();
        let account = f.account.clone();
        let result = f.reviewed(send, json!({"id":"draft"}), true, |_| {
            // The preview has already been read. Revoke during the final provider read.
            *f.graph.on_attachments.lock().unwrap() = Some(Box::new(move || {
                let db = rusqlite::Connection::open(path).unwrap();
                let affected = match change {
                    "tool" => db.execute(r#"UPDATE user_settings SET disabled_tools='["email_draft_send"]' WHERE user_id=?1"#,[user]),
                    "chat" => db.execute("UPDATE sessions SET project_path=NULL WHERE id=?1",[session]),
                    "mailbox" => db.execute("UPDATE email_accounts SET display_name='Changed mailbox' WHERE id=?1",[account]),
                    _ => db.execute("UPDATE sessions SET status='deleted' WHERE id=?1",[session]),
                }.unwrap();
                assert_eq!(affected,1);
            }));
        }).await;
        assert!(f.graph.on_attachments.lock().unwrap().is_none());
        assert_eq!(result["ok"], false, "{change}: {result}");
        assert_eq!(
            result["message"],
            "Outlook send approval is no longer valid. Review the current draft before sending."
        );
        assert!(f.graph.writes.lock().unwrap().is_empty());
        db.execute(
            "UPDATE user_settings SET disabled_tools='[]' WHERE user_id=?1",
            [&owner],
        )
        .unwrap();
        db.execute(
            "UPDATE sessions SET status='active',project_path=?1 WHERE id=?2",
            [&root, &f.session],
        )
        .unwrap();
    }
    let accepted = f.reviewed(send, json!({"id":"draft"}), true, |_| {}).await;
    assert_eq!(accepted["ok"], true, "{accepted}");
    assert_eq!(accepted["data"]["draftMessageId"], "draft");
    assert_eq!(accepted["data"]["accountId"], f.account);
    let writes = f.graph.writes.lock().unwrap();
    assert_eq!(writes.len(), 1);
    assert_eq!(writes[0].0, "/messages/draft/send");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mail_tools_outlook_review_tracks_draft_versions_and_collection_scope() {
    let f = Fixture::start().await;
    let first = f.run("email_folders", json!({})).await;
    assert_eq!(first["ok"], true, "{first}");
    assert_eq!(first["data"]["nextCursor"], NEXT);
    assert_eq!(first["data"]["folders"][0]["id"], "inbox");
    let next = f.run("email_folders", json!({"cursor":NEXT})).await;
    assert_eq!(next["data"]["folders"], json!([]));
    let wrong = f.run("email_rules", json!({"cursor":NEXT})).await;
    assert_eq!(wrong["ok"], false);
    let rules = f.run("email_rules", json!({})).await;
    assert_eq!(rules["data"]["rules"][0]["id"], "one");
    let files = f.run("email_attachments", json!({"id":"draft"})).await;
    assert_eq!(files["data"]["attachments"][0]["id"], "a/1");
    assert!(!files.to_string().contains("private-bytes"));
    let send = "email_draft_send";
    let args = json!({"id":"draft"});
    for decision in ["reject", "change", "approve"] {
        let reply = f
            .reviewed(send, args.clone(), decision != "reject", |preview| {
                let draft = &preview["draft"];
                assert_eq!(draft["subject"], "Review");
                assert_eq!(
                    draft["bccRecipients"][0]["emailAddress"]["address"],
                    "private@example.test"
                );
                assert_eq!(draft["attachments"][0]["id"], "a/1");
                if decision == "change" {
                    f.graph.revision.fetch_add(1, Ordering::SeqCst);
                }
            })
            .await;
        assert_eq!(reply["ok"], decision == "approve", "{reply}");
        assert_eq!(
            f.graph.writes.lock().unwrap().len(),
            usize::from(decision == "approve")
        );
    }
    let change = f
        .reviewed(
            "email_message_state",
            json!({"id":"draft","isRead":false,"flagStatus":"flagged"}),
            true,
            |_| {},
        )
        .await;
    assert_eq!(change["data"]["unread"], true, "{change}");
    let remove = f
        .reviewed(
            "email_draft_attachment_remove",
            json!({"id":"draft","attachmentId":"a/1"}),
            true,
            |_| {},
        )
        .await;
    assert_eq!(remove["ok"], true, "{remove}");
    let writes = f.graph.writes.lock().unwrap();
    assert_eq!(writes[0].0, "/messages/draft/send");
    assert_eq!(
        writes[1].1,
        json!({"isRead":false,"flag":{"flagStatus":"flagged"}})
    );
    assert_eq!(writes[2].0, "/messages/draft/attachments/a%2F1");
}

#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mail_tools_outlook_files_bind_the_project_and_only_publish_new_files() {
    use sha2::{Digest, Sha256};
    use std::{
        fs,
        os::unix::fs::{PermissionsExt, symlink},
    };
    let f = Fixture::start().await;
    let add = "email_draft_attachment_add";
    let save = "email_attachment_save";
    let p = f.project.join("report.dat");
    fs::write(&p, ATTACHMENT).unwrap();
    fs::create_dir(f.project.join("directory")).unwrap();
    fs::File::create(f.project.join("oversized.dat"))
        .unwrap()
        .set_len(25 * 1024 * 1024 + 1)
        .unwrap();
    symlink(&p, f.project.join("link")).unwrap();
    symlink(&f.gw.directory, f.project.join("elsewhere")).unwrap();
    fs::hard_link(&p, f.project.join("second")).unwrap();
    for path in [
        "../report.dat",
        "/etc/passwd",
        "link",
        "elsewhere/gateway.sqlite",
        "second",
        ".env.local",
        "unavailable",
        "directory",
        "oversized.dat",
    ] {
        let r = f.run(add, json!({"id":"draft","path":path})).await;
        assert_eq!(r["ok"], false, "{path} {r}");
    }
    fs::remove_file(f.project.join("second")).unwrap();
    let input = json!({"id":"draft","path":"report.dat"});
    let digest = hex::encode(Sha256::digest(ATTACHMENT));
    let stale = f
        .reviewed(add, input.clone(), true, |preview| {
            assert_eq!(preview["file"]["sha256"], digest);
            assert_eq!(preview["projectRoot"], json!(f.project));
            fs::write(&p, b"changed").unwrap();
        })
        .await;
    assert_eq!(stale["ok"], false);
    assert!(f.graph.writes.lock().unwrap().is_empty());
    fs::write(&p, ATTACHMENT).unwrap();
    let sent = f.reviewed(add, input, true, |_| {}).await;
    assert_eq!(sent["data"]["id"], "attached", "{sent}");
    {
        use base64::{Engine, engine::general_purpose::STANDARD};
        let writes = f.graph.writes.lock().unwrap();
        assert_eq!(writes.len(), 1);
        assert_eq!(writes[0].0, "/messages/draft/attachments");
        assert_eq!(writes[0].1["contentBytes"], STANDARD.encode(ATTACHMENT));
    }
    for id in ["reference", "huge"] {
        let reply = f
            .reviewed(
                save,
                json!({"id":"draft","attachmentId":id,"path":"new.dat"}),
                true,
                |_| {},
            )
            .await;
        assert_eq!(reply["ok"], false);
        assert!(!f.project.join("new.dat").exists());
    }
    let input = json!({"id":"draft","attachmentId":"a/1","path":".jait/artifacts/new.dat"});
    let path = f.project.join(".jait/artifacts/new.dat");
    let refused = f.reviewed(save, input.clone(), false, |_| {}).await;
    assert_eq!(refused["ok"], false);
    assert!(!path.exists());
    assert_eq!(f.graph.downloads.load(Ordering::SeqCst), 0);
    let response = f.reviewed(save, input.clone(), true, |_| {}).await;
    assert_eq!(response["ok"], true, "{response}");
    assert_eq!(response["data"]["size"], ATTACHMENT.len());
    assert_eq!(fs::read(&path).unwrap(), ATTACHMENT);
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let existing = f.run(save, input).await;
    assert_eq!(existing["ok"], false);
    assert_eq!(f.graph.downloads.load(Ordering::SeqCst), 1);
    let raced = f
        .reviewed(
            save,
            json!({"id":"draft","attachmentId":"a/1","path":"new.dat"}),
            true,
            |_| {
                fs::write(f.project.join("new.dat"), b"preserve").unwrap();
            },
        )
        .await;
    assert_eq!(raced["ok"], false);
    assert_eq!(fs::read(f.project.join("new.dat")).unwrap(), b"preserve");
    let moved = f
        .reviewed(add, json!({"id":"draft","path":"report.dat"}), true, |_| {
            fs::rename(&f.project, f.gw.directory.join("old")).unwrap();
            fs::create_dir(&f.project).unwrap();
            fs::write(&p, ATTACHMENT).unwrap();
        })
        .await;
    assert_eq!(moved["ok"], false);
    assert_eq!(f.graph.writes.lock().unwrap().len(), 1);
}

#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mail_tools_outlook_uploads_exact_ranges_or_cancels_the_session() {
    let f = Fixture::start().await;
    std::fs::write(f.project.join("big.bin"), vec![12u8; 3_000_000]).unwrap();
    let input = json!({"id":"draft","path":"big.bin"});
    let add = "email_draft_attachment_add";
    let result = f.reviewed(add, input.clone(), true, |_| {}).await;
    assert_eq!(result["data"]["id"], "file+/=", "{result}");
    {
        let writes = f.graph.writes.lock().unwrap();
        assert_eq!(writes.len(), 3);
        assert_eq!(
            writes[0].1["AttachmentItem"],
            json!({"attachmentType":"file","name":"big.bin","size":3000000})
        );
        assert_eq!(writes[1].1, json!(["bytes 0-2097151/3000000", 2097152]));
        assert_eq!(
            writes[2].1,
            json!(["bytes 2097152-2999999/3000000", 902848])
        );
    }
    f.graph.fail_offset.store(1, Ordering::SeqCst);
    let refused = f.reviewed(add, input, true, |_| {}).await;
    assert_eq!(refused["ok"], false);
    let writes = f.graph.writes.lock().unwrap();
    assert_eq!(writes.len(), 6);
    assert_eq!(writes[5].0, "cancel");
}
