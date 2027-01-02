//! Initial surface frames must remain contiguous even when this viewer wins size control.
#[path = "support/fixture.rs"]
mod fixture;

use fixture::Gateway;
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::time::Duration;
use tokio_tungstenite::{connect_async, tungstenite::Message};

#[tokio::test]
async fn terminal_replay_precedes_size_control_on_first_subscription_and_reconnect() {
    let gateway = Gateway::launch(
        "terminal-order",
        "isolated-terminal-order-secret",
        |_, _| {},
    );
    let http = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let post = |path: &str, token: Option<&str>, body: Value| {
        let request = http.post(format!("{}{path}", gateway.base)).json(&body);
        let request = if let Some(token) = token {
            request.bearer_auth(token)
        } else {
            request
        };
        async move {
            request
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .json::<Value>()
                .await
                .unwrap()
        }
    };
    let account = post(
        "/api/auth/register",
        None,
        json!({"username":"owner","password":"owner-pass-123"}),
    )
    .await;
    let token = account["access_token"].as_str().unwrap();
    let terminal = post("/api/terminals", Some(token), json!({"nodeId":"gateway"})).await;
    let id = terminal["id"].as_str().unwrap();
    let command = post(
        &format!("/api/terminals/{id}/execute"),
        Some(token),
        json!({"command":"echo buffered-$((6*7))"}),
    )
    .await;
    assert!(command["output"].as_str().unwrap().contains("buffered-42"));
    let url = format!(
        "{}/ws?token={token}",
        gateway.base.replacen("http://", "ws://", 1)
    );
    let (mut socket, _) = connect_async(url).await.unwrap();
    let frame = |body: Value| Message::Text(body.to_string().into());
    let subscribe = json!({"type":"terminal.subscribe","terminalId":id});

    // Do not filter by payload type. A size-control frame in a replay slot is a failure.
    async fn next_surface(
        socket: &mut tokio_tungstenite::WebSocketStream<
            tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
        >,
        id: &str,
    ) -> Value {
        tokio::time::timeout(Duration::from_secs(12), async {
            while let Some(message) = socket.next().await {
                let Message::Text(text) = message.unwrap() else {
                    continue;
                };
                let body: Value = serde_json::from_str(&text).unwrap();
                if body["type"] == "surface.connected" && body["payload"]["terminalId"] == id {
                    return body["payload"].clone();
                }
            }
            panic!("socket closed before terminal frame")
        })
        .await
        .expect("terminal frame timed out")
    }

    // An empty bounded window must still elect the first viewer, without inventing output.
    let mut empty = subscribe.clone();
    empty["outputEndOffset"] = json!(0);
    socket.send(frame(empty)).await.unwrap();
    assert_eq!(next_surface(&mut socket, id).await["subscribed"], true);
    let initial = next_surface(&mut socket, id).await;
    assert_eq!(initial["type"], "terminal.size-leader");
    assert!(
        initial["leaderClientId"]
            .as_str()
            .is_some_and(|s| !s.is_empty())
    );
    for closed in [false, true] {
        socket
            .send(frame(
                json!({"type":"terminal.unsubscribe","terminalId":id}),
            ))
            .await
            .unwrap();
        socket.send(frame(subscribe.clone())).await.unwrap();
        assert_eq!(next_surface(&mut socket, id).await["subscribed"], true);
        let replay = next_surface(&mut socket, id).await;
        assert_eq!(replay["type"], "terminal.output");
        assert_eq!(replay["replay"], true);
        assert!(replay["data"].as_str().unwrap().contains("buffered-42"));
        if closed {
            assert_eq!(next_surface(&mut socket, id).await["type"], "terminal.exit");
        }
        let leader = next_surface(&mut socket, id).await;
        assert_eq!(leader, initial);
        if !closed {
            socket
                .send(frame(
                    json!({"type":"terminal.input","terminalId":id,"data":"exit 7\n"}),
                ))
                .await
                .unwrap();
            tokio::time::timeout(Duration::from_secs(15), async {
                loop {
                    let event = next_surface(&mut socket, id).await;
                    if event["type"] == "terminal.exit" {
                        assert_eq!(event["exitCode"], 7);
                        break;
                    }
                    assert_eq!(event["type"], "terminal.output");
                    assert_ne!(event["replay"], true);
                }
            })
            .await
            .expect("shell exit timed out");
        }
    }
}
