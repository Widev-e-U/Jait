//! Local protocol peers exercise the live session owner across three turns.
use super::super::{
    AcpProviderConfig, AcpSessionOwner, AcpTransport, AcpTurnOptions, AcpTurnSettlement,
    ReusableAcpTransport,
};
use crate::execution::process_runner::ProcessCancellation;
use serde_json::json;
use std::{collections::BTreeMap, time::Duration};

const PEER: &str = r#"set -eu
read_prompt() {
  IFS= read -r line
  case "$line" in *\"text\":\"$1\"*) ;; *) exit 91;; esac
}
read_prompt first
printf '%s\n' \
  '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"agent","update":{"sessionUpdate":"available_commands_update","availableCommands":[{"name":"compress"},{"name":"compact"}]}}}' \
  '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"agent","update":{"sessionUpdate":"usage_update","used":90000,"size":100000}}}' \
  '{"jsonrpc":"2.0","id":1,"result":{"stopReason":"end_turn"}}'
read_prompt /compact
case "$1" in
  success)
    printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{"stopReason":"end_turn","usage":{"inputTokens":23,"outputTokens":5}}}' ;;
  rejection)
    printf '%s\n' '{"jsonrpc":"2.0","id":2,"error":{"code":-32000,"message":"compaction failed"}}' ;;
  failure)
    printf '%s\n' '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"agent","update":{"sessionUpdate":"usage_update","_meta":{"jetbrains":{"air":{"sessionFailure":{"message":"auxiliary error"}}}}}}}' \
        '{"jsonrpc":"2.0","id":2,"result":{"stopReason":"end_turn"}}' ;;
  quota)
    printf '%s\n' '{"jsonrpc":"2.0","id":2,"error":{"code":-32000,"message":"FreeUsageLimitError"}}' ;;
  interrupt)
    printf '%s\n' '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"agent","update":{"sessionUpdate":"usage_update","used":91000,"size":100000}}}'
    IFS= read -r line
    case "$line" in *session/cancel*) ;; *) exit 92;; esac
    printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{"stopReason":"cancelled"}}' ;;
esac
read_prompt work
printf '%s\n' '{"jsonrpc":"2.0","id":3,"result":{"stopReason":"end_turn","usage":{"inputTokens":7,"outputTokens":3}}}'
read_prompt next
printf '%s\n' '{"jsonrpc":"2.0","id":4,"result":{"stopReason":"end_turn"}}'
while IFS= read -r line; do :; done"#;

async fn turn(peer: ReusableAcpTransport, text: &str, interrupt: bool) -> AcpTurnSettlement {
    let (owner, mut events) = AcpSessionOwner::start_with_options(
        peer.transport,
        peer.events,
        "gateway".into(),
        "agent".into(),
        text.to_owned(),
        json!([{"type":"text","text":text}]),
        AcpTurnOptions {
            thread_scope: None,
            cancellation: ProcessCancellation::default(),
            steering: None,
            keep_alive: text != "next",
        },
    )
    .unwrap();
    tokio::time::timeout(Duration::from_secs(8), async move {
        if interrupt {
            events.recv().await.expect("compaction started");
            owner.interrupt().await.unwrap();
        }
        while events.recv().await.is_some() {}
        owner.settle().await.unwrap()
    })
    .await
    .expect("session owner did not settle")
}

async fn ready(scenario: &str) -> ReusableAcpTransport {
    let config = AcpProviderConfig {
        id: "test".into(),
        provider_type: "test".into(),
        execution_node_id: None,
        command: "/bin/sh".into(),
        args: vec!["-c".into(), PEER.into(), "peer".into(), scenario.into()],
    };
    let (transport, events, _) = AcpTransport::spawn(&config, ".", &BTreeMap::new()).unwrap();
    let first = turn(ReusableAcpTransport { transport, events }, "first", false).await;
    first.result.unwrap();
    first.reusable.unwrap()
}

#[tokio::test]
async fn compacts_once_adds_only_measured_usage_and_waits_for_new_occupancy() {
    let work = turn(ready("success").await, "work", false).await;
    assert_eq!(
        work.result.unwrap()["usage"],
        json!({"inputTokens":30,"outputTokens":8})
    );
    turn(work.reusable.unwrap(), "next", false)
        .await
        .result
        .unwrap();
}

#[tokio::test]
async fn settled_compaction_failure_backs_off_and_sends_the_user_prompt_once() {
    for reason in ["rejection", "failure"] {
        let work = turn(ready(reason).await, "work", false).await;
        assert_eq!(
            work.result.unwrap()["usage"],
            json!({"inputTokens":7,"outputTokens":3})
        );
        turn(work.reusable.unwrap(), "next", false)
            .await
            .result
            .unwrap();
    }
}

#[tokio::test]
async fn interruption_and_quota_during_compaction_fence_the_real_prompt_and_reuse() {
    for (scenario, reason) in [
        ("interrupt", "Context compaction cancelled"),
        ("quota", "FreeUsageLimitError"),
    ] {
        let work = turn(ready(scenario).await, "work", scenario == "interrupt").await;
        assert!(work.result.unwrap_err().contains(reason));
        assert!(work.compaction_aborted);
        assert!(work.reusable.is_none());
    }
}
