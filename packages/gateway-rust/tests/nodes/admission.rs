//! Pairing phases must not cross authentication, registration, or socket boundaries.
use super::{Gateway, LIMIT, Value, command, credential_path, fs, json, stop, timeout};
use futures_util::{SinkExt, StreamExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::{
    WebSocketStream, accept_hdr_async,
    tungstenite::{
        Message,
        handshake::server::{Request, Response},
    },
};

type Socket = WebSocketStream<TcpStream>;

#[expect(
    clippy::result_large_err,
    reason = "Tungstenite fixes the handshake callback error type"
)]
async fn accept(listener: &TcpListener, expected: &str) -> Socket {
    let (stream, _) = timeout(LIMIT, listener.accept()).await.unwrap().unwrap();
    timeout(
        LIMIT,
        accept_hdr_async(stream, |request: &Request, response: Response| {
            assert_eq!(request.uri().path(), "/sub/ws");
            assert!(request.uri().query().is_none());
            assert!(
                request.headers()["authorization"].to_str().unwrap()
                    == format!("Bearer {expected}")
            );
            Ok(response)
        }),
    )
    .await
    .unwrap()
    .unwrap()
}

async fn send(socket: &mut Socket, kind: &str, data: Value) {
    let value = json!({"type":kind,"payload":data});
    timeout(LIMIT, socket.send(Message::Text(value.to_string().into())))
        .await
        .unwrap()
        .unwrap();
}

async fn receive(socket: &mut Socket) -> Value {
    let msg = timeout(LIMIT, socket.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    serde_json::from_str(msg.to_text().unwrap()).unwrap()
}

async fn register(socket: &mut Socket) -> String {
    send(socket, "session.created", json!({"authenticated":true})).await;
    let hello = receive(socket).await;
    assert_eq!(hello["type"], "node.hello");
    assert_eq!(hello["payload"]["pairCredential"], true);
    assert_eq!(
        hello["payload"]["capabilities"]["surfaces"],
        json!(["filesystem", "terminal"])
    );
    let registration = receive(socket).await;
    assert_eq!(registration["type"], "fs.register-node");
    assert_eq!(registration["payload"]["confirmRegistration"], true);
    assert_eq!(registration["payload"]["id"], hello["payload"]["id"]);
    registration["payload"]["id"].as_str().unwrap().to_owned()
}

#[tokio::test]
async fn node_command_admission_never_persists_unacknowledged_credentials_or_reuses_login() {
    let primary = Gateway::start();
    let state = primary.directory.join("device");
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}/sub/ws", listener.local_addr().unwrap());
    let path = credential_path(&state, &url);
    let init = "user-bootstrap-token";
    let start = || {
        command(&primary)
            .arg(&url)
            .env("JAIT_PRIMARY_TOKEN", init)
            .spawn()
            .unwrap()
    };
    for case in ["anonymous", "refused", "missing", "wrong-node", "invalid"] {
        let child = start();
        let mut socket = accept(&listener, init).await;
        if case == "anonymous" {
            send(
                &mut socket,
                "session.created",
                json!({"authenticated":false}),
            )
            .await;
            assert!(!matches!(
                timeout(LIMIT, socket.next()).await.unwrap(),
                Some(Ok(Message::Text(_)))
            ));
        } else {
            let id = register(&mut socket).await;
            if case != "missing" {
                let owner = if case == "wrong-node" {
                    "different-node"
                } else {
                    &id
                };
                let token = if case == "invalid" {
                    init
                } else {
                    "jait-node-unconfirmed"
                };
                send(
                    &mut socket,
                    "node.credential",
                    json!({"nodeId":owner,"credential":token}),
                )
                .await;
            }
            if !matches!(case, "wrong-node" | "invalid") {
                send(
                    &mut socket,
                    "node.registration",
                    json!({"id":id,"ok":case!="refused"}),
                )
                .await;
            }
        }
        let failure = timeout(LIMIT, child.wait_with_output())
            .await
            .unwrap()
            .unwrap();
        assert!(!failure.status.success());
        let error = String::from_utf8_lossy(&failure.stderr);
        assert!(!error.contains(init) && !error.contains("jait-node-unconfirmed"));
        assert!(
            !path.exists() && !state.join("node-connection.json").exists(),
            "{case}"
        );
    }

    let mut child = start();
    let mut first = accept(&listener, init).await;
    let id = register(&mut first).await;
    let credential = "jait-node-reconnect-fixture";
    send(
        &mut first,
        "node.credential",
        json!({"nodeId":id,"credential":credential}),
    )
    .await;
    send(
        &mut first,
        "fs.roots-request",
        json!({"requestId":"before-admission"}),
    )
    .await;
    let root = primary.directory.join("fixture-checkout");
    fs::create_dir(&root).unwrap();
    send(&mut first,"fs.op-request",json!({"requestId":"too-early","op":"write","path":"premature","projectRoot":root,"content":"no"})).await;
    send(&mut first, "node.registration", json!({"id":id,"ok":true})).await;
    send(
        &mut first,
        "fs.roots-request",
        json!({"requestId":"admitted"}),
    )
    .await;
    assert_eq!(
        receive(&mut first).await["payload"]["requestId"],
        "admitted"
    );
    assert!(!root.join("premature").exists());
    #[cfg(target_os = "linux")]
    {
        for input in [
            json!({"op":"write","requestId":"missing","path":"notes.txt","content":"unsafe"}),
            json!({"op":"write","requestId":"outside","projectRoot":root,"path":"../notes.txt","content":"unsafe"}),
            json!({"op":"write","requestId":"state","projectRoot":state,"path":"node-id","content":"unsafe"}),
            json!({"op":"read","requestId":"home","projectRoot":primary.directory,"path":"notes.txt"}),
            json!({"op":"git","requestId":"unsupported","projectRoot":root,"path":"."}),
        ] {
            send(&mut first, "fs.op-request", input.clone()).await;
            let response = receive(&mut first).await;
            assert_eq!(response["type"], "fs.op-response");
            assert_eq!(response["payload"]["requestId"], input["requestId"]);
            assert!(response["payload"]["error"].is_string());
            assert!(response["payload"].get("result").is_none());
        }
        assert_eq!(
            fs::read_to_string(primary.directory.join("notes.txt")).unwrap(),
            "binary-policy-marker"
        );
        send(&mut first,"fs.op-request",json!({"requestId":"write","op":"write","projectRoot":root,"path":"dir/live.txt","content":"admitted"})).await;
        assert_eq!(receive(&mut first).await["payload"]["result"]["ok"], true);
        send(
            &mut first,
            "fs.op-request",
            json!({"requestId":"list","op":"list","projectRoot":root,"path":"."}),
        )
        .await;
        assert_eq!(
            receive(&mut first).await["payload"]["result"],
            json!(["dir/"])
        );
        send(&mut first,"tool.op-request",json!({"requestId":"read","tool":"read","projectRoot":root,"args":{"path":"dir/live.txt"}})).await;
        let reply = receive(&mut first).await;
        assert_eq!(reply["type"], "tool.op-response");
        assert_eq!(reply["payload"]["result"]["data"]["content"], "admitted");
        send(
            &mut first,
            "tool.op-request",
            json!({"requestId":"invalid","tool":"settings.get","projectRoot":root,"args":{}}),
        )
        .await;
        assert!(receive(&mut first).await["payload"]["error"].is_string());
    }
    assert!(fs::read_to_string(path).unwrap().contains(credential));
    first.close(None).await.unwrap();
    let mut second = accept(&listener, credential).await;
    assert_eq!(register(&mut second).await, id);
    send(&mut second, "node.registration", json!({"id":id,"ok":true})).await;
    send(
        &mut second,
        "terminal.op-request",
        json!({"requestId":"reuse","op":"start","terminalId":"absent","reuseOnly":true}),
    )
    .await;
    let response = receive(&mut second).await;
    assert_eq!(response["type"], "terminal.op-response");
    assert_eq!(response["payload"]["requestId"], "reuse");
    assert!(response["payload"]["error"].is_string());
    stop(&mut child).await;

    let saved: Value =
        serde_json::from_slice(&fs::read(state.join("node-connection.json")).unwrap()).unwrap();
    assert_eq!(saved["gateway"], url);
    let mut resumed = command(&primary).spawn().unwrap();
    let mut third = accept(&listener, credential).await;
    assert_eq!(register(&mut third).await, id);
    send(&mut third, "node.registration", json!({"id":id,"ok":true})).await;
    send(
        &mut third,
        "fs.roots-request",
        json!({"requestId":"saved-connection"}),
    )
    .await;
    assert_eq!(
        receive(&mut third).await["payload"]["requestId"],
        "saved-connection"
    );
    stop(&mut resumed).await;
}
