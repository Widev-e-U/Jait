//! Exercise the real opt-in runner against a gated loopback model.
use super::*;
use std::collections::{BTreeMap, BTreeSet};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn private_runner_bounds_parallel_claims_and_discards_revoked_or_partial_results() {
    let dir = scratch_dir("privaterunner");
    let state = dir.join(".jait");
    std::fs::create_dir_all(&state).unwrap();
    let gw = Gateway::spawn_in(dir, state, &[("JAIT_AGENT_AUTONOMY", "1")]).await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let (owner, _) = register_owner_and_foreign(&client, &gw.base).await;
    let (tx, mut requests) = tokio::sync::mpsc::unbounded_channel();
    let gate = Arc::new(tokio::sync::Semaphore::new(0));
    let hold = gate.clone();
    let seq = Arc::new(AtomicUsize::new(0));
    let app = axum::Router::new().route(
        "/v1/chat/completions",
        axum::routing::post(move |axum::Json(body): axum::Json<Value>| {
            let tx = tx.clone();
            let hold = hold.clone();
            let seq = seq.clone();
            async move {
                assert!(body.get("tools").is_none());
                let prompt: Value =
                    serde_json::from_str(body["messages"][1]["content"].as_str().unwrap()).unwrap();
                let id = prompt["agentId"].as_str().unwrap().to_owned();
                let rank = seq.fetch_add(1, Ordering::Relaxed);
                tx.send((rank, id.clone())).unwrap();
                hold.acquire().await.unwrap().forget();
                let finish = if rank == 1 { "length" } else { "stop" };
                let content =
                    json!({"result":format!("Complete {id}"),"note":"Finished"}).to_string();
                axum::Json(
                    json!({"choices":[{"finish_reason":finish,"message":{"content":content}}]}),
                )
            }
        }),
    );
    let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}/v1", socket.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(socket, app).await.unwrap() });
    client.patch(format!("{}/api/auth/settings",gw.base)).bearer_auth(&owner)
        .json(&json!({"api_keys":{"OPENAI_API_KEY":"fixture-key","OPENAI_MODEL":"fixture","OPENAI_BASE_URL":origin}}))
        .send().await.unwrap().error_for_status().unwrap();
    let url = |id: &str| format!("{}/api/persona-agents/{id}", gw.base);
    let mut subscriptions = BTreeMap::new();
    for index in 0..6 {
        let id = format!("private-{index}");
        let mut profile = persona_profile();
        profile["name"] = json!(format!("Private {index}"));
        client
            .put(url(&id))
            .bearer_auth(&owner)
            .json(&profile)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
        let response: Value = client
            .post(format!("{}/subscriptions", url(&id)))
            .bearer_auth(&owner)
            .json(&json!({"action":"create","rule":{"source":"manual","purpose":"private brief"}}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        subscriptions.insert(id, response["id"].as_str().unwrap().to_owned());
    }
    let mut claimed = BTreeMap::new();
    for _ in 0..4 {
        let (rank, id) = tokio::time::timeout(Duration::from_secs(12), requests.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(claimed.insert(rank, id).is_none());
    }
    assert_eq!(claimed.values().collect::<BTreeSet<_>>().len(), 4);
    // Keep every response blocked for at least one subsequent scheduler tick.
    assert!(
        tokio::time::timeout(Duration::from_millis(2200), requests.recv())
            .await
            .is_err()
    );
    let revoked = &claimed[&0];
    client
        .post(format!("{}/subscriptions", url(revoked)))
        .bearer_auth(&owner)
        .json(&json!({"action":"pause","id":subscriptions[revoked],"revision":1,"paused":true}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    gate.add_permits(6);
    for _ in 0..2 {
        let (rank, id) = tokio::time::timeout(Duration::from_secs(12), requests.recv())
            .await
            .unwrap()
            .unwrap();
        claimed.insert(rank, id);
    }
    assert_eq!(claimed.values().collect::<BTreeSet<_>>().len(), 6);
    let db = rusqlite::Connection::open(gw.state_dir.join("gateway.sqlite")).unwrap();
    db.busy_timeout(Duration::from_secs(3)).unwrap();
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let count: i64 = db
                .query_row(
                    "SELECT count(*) FROM agent_work WHERE state='done'",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            let incomplete: i64 = db
                .query_row(
                    "SELECT count(*) FROM agent_work WHERE agent_id=? AND blocker IS NOT NULL",
                    [&claimed[&1]],
                    |row| row.get(0),
                )
                .unwrap();
            if count >= 4 && incomplete == 1 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("private results did not settle");
    for (rank, id) in claimed {
        let (answer, revision): (Option<String>, i64) = db
            .query_row(
                "SELECT result,note_revision FROM agent_work WHERE agent_id=?",
                [&id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        if rank <= 1 {
            assert_eq!(answer, None);
            assert_eq!(revision, 0);
        } else {
            assert_eq!(answer, Some(format!("Complete {id}")));
            assert_eq!(revision, 1);
        }
    }
    server.abort();
}
