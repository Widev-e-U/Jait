//! Nested device calls use the same consent executor as a model tool call.
use super::{body, set_grants};
use reqwest::{Client, RequestBuilder};
use serde_json::{Value, json};
use std::path::Path;
use tokio::{
    net::TcpStream,
    time::{Duration, sleep, timeout},
};

pub(super) struct Review<'a> {
    pub client: &'a Client,
    pub token: &'a str,
    pub base: &'a str,
    pub session: &'a str,
    pub node: &'a str,
    pub root: &'a Path,
}

enum Decision {
    Accept,
    Reject,
    Revoke,
    AcceptTimedOut,
}

impl Review<'_> {
    fn tool(&self, name: &str, input: Value) -> RequestBuilder {
        self.client
            .post(format!("{}/api/tools/execute", self.base))
            .bearer_auth(self.token)
            .json(&json!({"tool":name,"input":input,"sessionId":self.session}))
    }

    async fn review(
        &self,
        socket: &mut TcpStream,
        name: &str,
        mut input: Value,
        decision: Decision,
    ) -> Value {
        input["nodeId"] = json!(self.node);
        let pending = self.tool(name, input.clone());
        let target = format!("{}/api/consent", self.base);
        let decide = async {
            let item = timeout(Duration::from_secs(8), async {
                loop {
                    let data = body(
                        self.client
                            .get(format!("{target}/pending"))
                            .bearer_auth(self.token),
                    )
                    .await;
                    if data["requests"][0].is_object() {
                        break data["requests"][0].clone();
                    }
                    sleep(Duration::from_millis(25)).await;
                }
            })
            .await
            .unwrap();
            assert_eq!(
                item["individualApproval"], true,
                "expected individual approval for {name}"
            );
            assert_ne!(item["canApproveForever"], true);
            assert_eq!(item["sessionId"], self.session);
            assert_eq!(item["toolName"], name);
            input["projectRoot"] = json!(self.root);
            assert_eq!(item["preview"], input);
            let answer = |action: &str| {
                self.client
                    .post(format!(
                        "{target}/{}/{action}",
                        item["id"].as_str().unwrap()
                    ))
                    .bearer_auth(self.token)
                    .json(&json!({}))
            };
            assert_eq!(answer("approve-all").send().await.unwrap().status(), 409);
            if matches!(decision, Decision::Revoke) {
                set_grants(socket, self.node, json!({"filesystem":false})).await;
                set_grants(socket, self.node, json!({"filesystem":true})).await;
            }
            answer(if matches!(decision, Decision::Reject) {
                "reject"
            } else {
                "approve"
            })
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
        };
        let (response, ()) = tokio::join!(body(pending), decide);
        assert_eq!(
            response["ok"],
            matches!(decision, Decision::Accept),
            "{response}"
        );
        response["data"].clone()
    }

    pub(super) async fn check(&self, socket: &mut TcpStream) {
        set_grants(
            socket,
            self.node,
            json!({"filesystem":true,"terminal":true}),
        )
        .await;
        for node in [json!("missing"), json!([]), json!(false), json!(" ")] {
            let bad = body(self.tool(
                "terminal.run",
                json!({"nodeId":node,"command":"touch wrong"}),
            ))
            .await;
            assert_eq!(bad["ok"], false);
        }
        let write = json!({"path":"wrong","content":"unapproved"});
        for action in [Decision::Reject, Decision::Revoke] {
            self.review(socket, "file.write", write.clone(), action)
                .await;
        }
        assert!(!self.root.join("wrong").exists());
        self.review(
            socket,
            "file.write",
            json!({"path":"approved","content":"owner"}),
            Decision::Accept,
        )
        .await;
        assert_eq!(
            self.review(
                socket,
                "file.read",
                json!({"path":"approved"}),
                Decision::Accept
            )
            .await["content"],
            "owner"
        );
        let run = "terminal.run";
        self.review(
            socket,
            run,
            json!({"command":"touch wrong"}),
            Decision::Reject,
        )
        .await;
        assert!(!self.root.join("wrong").exists());
        let initial=self.review(socket,run,json!({"command":"export DEVICE_VALUE=retained; echo device-$((6*7))","timeout":8000}),Decision::Accept).await;
        assert!(initial["output"].as_str().unwrap().contains("device-42"));
        let id = initial["terminalId"].as_str().unwrap();
        let term = || {
            self.client
                .get(format!("{}/api/terminals/{id}", self.base))
                .bearer_auth(self.token)
        };
        let snapshot = body(term()).await;
        assert_eq!(snapshot["sessionId"], self.session);
        assert_eq!(snapshot["metadata"]["nodeId"], self.node);
        assert_eq!(snapshot["metadata"]["remote"], true);
        let reused = self
            .review(
                socket,
                run,
                json!({"command":"echo \"$DEVICE_VALUE\"","terminalId":id}),
                Decision::Accept,
            )
            .await;
        assert_eq!(reused["terminalId"], id);
        assert_eq!(reused["output"], "retained");
        let running = self
            .review(
                socket,
                run,
                json!({"command":"sleep 0.6; echo tracked","yieldTimeMs":10,"timeout":4000}),
                Decision::Accept,
            )
            .await;
        assert_eq!(running["terminalId"], id);
        assert_eq!(running["watched"], true);
        assert_eq!(running["isBackground"], true);
        timeout(Duration::from_secs(6),async{
            loop{
                let result = body(self.tool("terminal.execution",json!({"terminalId":id,"executionId":running["executionId"],"action":"inspect"}))).await;
                if result["data"]["status"]=="completed"{
                    assert_eq!(result["data"]["output"],"tracked");
                    break;
                }
                sleep(Duration::from_millis(50)).await;
            }
        }).await.unwrap();
        let expired = self
            .review(
                socket,
                run,
                json!({"command":"sleep 12; touch wrong","timeout":140}),
                Decision::AcceptTimedOut,
            )
            .await;
        assert_eq!(expired["timedOut"], true);
        assert_eq!(body(term()).await["state"], "stopped");
        assert!(!self.root.join("wrong").exists());
    }
}
