use super::*;
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};

use crate::{services::users::UserSettingsPatch, tools::project_skill_proposals as skill_tool};

#[tokio::test]
async fn project_skill_publication_requires_a_current_passing_jait_run() {
    let fixture = FixtureDirectory(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .unwrap()
            .join(".jait/artifacts/disposable")
            .join(format!("skill-revision-tests-{}", uuidv7())),
    );
    let skill = fixture.0.join(".jait/skills/fixture/SKILL.md");
    let case_file = skill.with_file_name("tests.json");
    fs::create_dir_all(skill.parent().unwrap()).unwrap();
    fs::write(&skill, ORIGINAL).unwrap();
    let fixture_cases = json!({"cases":[
        {"name":"Missing confirmation","kind":"fix","prompt":"Case with a missing confirmation","expectedOutput":"ASK"},
        {"name":"Existing confirmation","kind":"regression","prompt":"Case with a completed confirmation","expectedOutput":"PROCEED"}
    ]}).to_string();

    let (sent, mut incoming) = mpsc::unbounded_channel::<(Value, oneshot::Sender<Value>)>();
    let model = Router::new().route(
        "/v1/chat/completions",
        axum::routing::post(move |axum::Json(body): axum::Json<Value>| {
            let sent = sent.clone();
            async move {
                let (reply, result) = oneshot::channel();
                sent.send((body, reply)).unwrap();
                axum::Json(result.await.unwrap())
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}/v1", listener.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, model).await.unwrap() });

    let db = rusqlite::Connection::open_in_memory().unwrap();
    migrate_database(&db).unwrap();
    let users = UserService::new(&db);
    let owner = users
        .create_user_with_hash("skill-test-owner", "hash")
        .unwrap();
    let other = users
        .create_user_with_hash("skill-test-other", "hash")
        .unwrap();
    users
        .update_settings(
            &owner.id,
            UserSettingsPatch {
                api_keys: Some(
                    [
                        ("OPENAI_BASE_URL".into(), endpoint),
                        ("OPENAI_API_KEY".into(), "fixture-key".into()),
                    ]
                    .into(),
                ),
                jait_backend: Some("openai".into()),
                ..Default::default()
            },
        )
        .unwrap();
    let projects = ProjectService::new(&db);
    let project = projects
        .create(CreateProject {
            user_id: Some(owner.id.clone()),
            root_path: Some(fixture.0.to_string_lossy().into_owned()),
            ..Default::default()
        })
        .unwrap();
    let other_project = projects
        .create(CreateProject {
            user_id: Some(owner.id.clone()),
            root_path: Some(fixture.0.join("other").to_string_lossy().into_owned()),
            ..Default::default()
        })
        .unwrap();
    let session = SessionService::new(&db)
        .create(CreateSession {
            user_id: Some(owner.id.clone()),
            project_id: Some(project.id.clone()),
            project_path: project.root_path,
            name: None,
            metadata: None,
        })
        .unwrap();

    let secret = "skill-revision-test-secret-long-enough";
    let token = |user: AuthUser| sign_auth_token(&user, secret).unwrap();
    let user_token = token(AuthUser {
        id: owner.id.clone(),
        username: owner.username,
    });
    let other_token = token(AuthUser {
        id: other.id,
        username: other.username,
    });
    let auth = AuthState::new(db, secret.into()).unwrap();
    let router = ProjectCollectionRoutes::new(auth.clone()).router();
    let base = format!("/api/projects/{}/skill-proposals", project.id);
    let read = skill_tool::execute(
        auth.worker(),
        owner.id.clone(),
        session.id.clone(),
        json!({"action":"read","skillId":"fixture"}),
    )
    .await;
    assert_eq!(read["ok"], true);
    let stage = |replacement: String| {
        skill_tool::execute(
            auth.worker(),
            owner.id.clone(),
            session.id.clone(),
            json!({"action":"propose","skillId":"fixture","baseDigest":read["data"]["digest"],"afterContent":replacement}),
        )
    };
    let staged = stage(PROPOSED.into()).await;
    assert_eq!(staged["data"]["testRequired"], true, "{staged}");
    let id = staged["data"]["id"].as_str().unwrap();
    let proposal_url = format!("{base}/{id}");
    let apply_url = format!("{proposal_url}/apply");
    let test_url = format!("{proposal_url}/test");
    let apply = || request(&router, &user_token, Method::POST, &apply_url, Value::Null);
    let model_input = || json!({"model":"fixture-model"});
    let test = || request(&router, &user_token, Method::POST, &test_url, model_input());
    let start = || {
        let (router, token, test_url) = (router.clone(), user_token.clone(), test_url.clone());
        tokio::spawn(async move {
            request(&router, &token, Method::POST, &test_url, model_input()).await
        })
    };

    assert_eq!(apply().await.0, 409);
    assert_eq!(test().await.0, 409);
    assert_eq!(
        request(
            &router,
            &other_token,
            Method::POST,
            &test_url,
            model_input()
        )
        .await
        .0,
        404
    );
    assert_eq!(
        request(
            &router,
            &user_token,
            Method::POST,
            &format!(
                "/api/projects/{}/skill-proposals/{id}/test",
                other_project.id
            ),
            model_input(),
        )
        .await
        .0,
        404
    );
    assert_eq!(
        request(
            &router,
            &user_token,
            Method::POST,
            &test_url,
            json!({"model":"fixture-model","passed":true}),
        )
        .await
        .0,
        400
    );

    let outside = fixture.0.join("untrusted-fixture.json");
    fs::write(&outside, &fixture_cases).unwrap();
    std::os::unix::fs::symlink(&outside, &case_file).unwrap();
    assert_eq!(test().await.0, 409);
    assert!(incoming.try_recv().is_err());
    fs::remove_file(&case_file).unwrap();
    fs::write(&case_file, &fixture_cases).unwrap();

    let failed = start();
    answer(
        &mut incoming,
        "Case with a missing confirmation",
        "ASK",
        "stop",
    )
    .await;
    answer(
        &mut incoming,
        "Case with a completed confirmation",
        "WRONG",
        "stop",
    )
    .await;
    let (status, detail) = failed.await.unwrap();
    assert_eq!(status, 200);
    assert_eq!(detail["test"]["status"], "failed");
    assert_eq!(detail["test"]["cases"][1]["outcome"], "failed");
    assert!(!detail["test"].to_string().contains("WRONG"));
    assert_eq!(apply().await.0, 409);

    let incomplete = start();
    answer(
        &mut incoming,
        "Case with a missing confirmation",
        "ASK",
        "length",
    )
    .await;
    answer(
        &mut incoming,
        "Case with a completed confirmation",
        "PROCEED",
        "stop",
    )
    .await;
    let (_, detail) = incomplete.await.unwrap();
    assert_eq!(detail["test"]["cases"][0]["outcome"], "unavailable");
    assert_eq!(apply().await.0, 409);

    let stale = start();
    let (_, reply) = next_request(&mut incoming).await;
    fs::write(&case_file, format!("{fixture_cases}\n")).unwrap();
    reply.send(completion("ASK", "stop")).unwrap();
    assert_eq!(stale.await.unwrap().0, 409);
    assert!(incoming.try_recv().is_err());

    let superseded = start();
    let (_, late_reply) = next_request(&mut incoming).await;
    let passing = start();
    answer(
        &mut incoming,
        "Case with a missing confirmation",
        "ASK",
        "stop",
    )
    .await;
    answer(
        &mut incoming,
        "Case with a completed confirmation",
        "PROCEED",
        "stop",
    )
    .await;
    let (status, detail) = passing.await.unwrap();
    assert_eq!(status, 200);
    assert_eq!(detail["status"], "pending");
    assert_eq!(detail["test"]["status"], "passed");
    assert_eq!(detail["test"]["cases"][1]["outcome"], "passed");
    assert_eq!(detail["test"]["model"], "fixture-model");
    late_reply.send(completion("WRONG", "stop")).unwrap();
    assert_eq!(superseded.await.unwrap().0, 409);
    assert_eq!(fs::read_to_string(&skill).unwrap(), ORIGINAL);

    let alternate = stage(format!("{PROPOSED}Alternate\n")).await;
    let alternate = alternate["data"]["id"].as_str().unwrap().to_owned();
    let alternate_apply = format!("{base}/{alternate}/apply");
    // Simulate an interrupted old approval before its file publication.
    auth.with_database(move |db| {
        db.execute(
            "UPDATE project_skill_proposals SET status='applying' WHERE id=?",
            [alternate],
        )?;
        Ok(())
    })
    .await
    .unwrap();
    assert_eq!(
        request(
            &router,
            &user_token,
            Method::POST,
            &alternate_apply,
            Value::Null
        )
        .await
        .0,
        409
    );
    assert_eq!(fs::read_to_string(&skill).unwrap(), ORIGINAL);

    fs::write(&case_file, &fixture_cases).unwrap();
    assert_eq!(apply().await.0, 409);
    fs::write(&case_file, format!("{fixture_cases}\n")).unwrap();
    fs::write(&skill, format!("{ORIGINAL}Changed\n")).unwrap();
    assert_eq!(apply().await.0, 409);
    fs::write(&skill, ORIGINAL).unwrap();

    let (status, applied) = apply().await;
    assert_eq!(status, 200, "{applied}");
    assert_eq!(applied["status"], "applied");
    assert_eq!(applied["test"], detail["test"]);
    assert_eq!(applied["beforeContent"], ORIGINAL);
    assert_eq!(fs::read_to_string(&skill).unwrap(), PROPOSED);
    assert_eq!(apply().await.1, applied);
    assert_eq!(
        request(
            &router,
            &other_token,
            Method::GET,
            &proposal_url,
            Value::Null
        )
        .await
        .0,
        404
    );
    assert_eq!(
        request(
            &router,
            &user_token,
            Method::GET,
            &proposal_url,
            Value::Null
        )
        .await
        .1,
        applied
    );
    server.abort();
    auth.shutdown().await.unwrap();
}

fn completion(content: &str, finish_reason: &str) -> Value {
    json!({"choices":[{"message":{"content":content},"finish_reason":finish_reason}]})
}

async fn next_request(
    incoming: &mut mpsc::UnboundedReceiver<(Value, oneshot::Sender<Value>)>,
) -> (Value, oneshot::Sender<Value>) {
    tokio::time::timeout(Duration::from_secs(5), incoming.recv())
        .await
        .unwrap()
        .unwrap()
}

async fn answer(
    incoming: &mut mpsc::UnboundedReceiver<(Value, oneshot::Sender<Value>)>,
    prompt: &str,
    content: &str,
    finish_reason: &str,
) {
    let (body, reply) = next_request(incoming).await;
    assert!(body.get("tools").is_none());
    assert_eq!(body["messages"].as_array().unwrap().len(), 3);
    assert_eq!(
        body["messages"][1],
        json!({"role":"system","content":PROPOSED})
    );
    assert_eq!(body["messages"][2], json!({"role":"user","content":prompt}));
    assert!(!body.to_string().contains("expectedOutput"));
    reply.send(completion(content, finish_reason)).unwrap();
}
