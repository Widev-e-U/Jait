//! Exercise the public device tool protocol after filesystem access has been revoked.
use super::{body, event, set_grants};
use reqwest::RequestBuilder;
use serde_json::{Value, json};
use std::{fs, path::Path, time::Duration};
use tokio::{
    net::TcpStream,
    time::{sleep, timeout},
};

pub(super) async fn check(
    socket: &mut TcpStream,
    id: &str,
    root: &Path,
    call: &impl Fn(&str, Value, bool) -> RequestBuilder,
) {
    let run = |tool: &str, args: Value| body(call(tool, args, false));
    assert_eq!(
        call("os.query", json!({}), false)
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    set_grants(socket, id, json!({"agent":true})).await;
    let info = run("os.query", json!({"query":"info"})).await;
    let data = &info["data"];
    assert_eq!(data["platform"], "linux");
    assert!(data["cpus"].as_i64().unwrap() > 0);
    assert!(data["totalMemory"].as_u64().unwrap() >= data["freeMemory"].as_u64().unwrap());
    assert_eq!(data["homedir"], json!(root.parent().unwrap()));
    set_grants(socket, id, json!({"agent":false,"terminal":true})).await;
    assert_eq!(
        call("os.query", json!({}), false)
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    for name in ["execute", "jait.terminal", "terminal.run"] {
        let response=run(name,json!({"command":"test -z \"$JAIT_PRIMARY_TOKEN$JWT_SECRET$OPENAI_API_KEY\" && test \"$GIT_TERMINAL_PROMPT\" = 0 && pwd","cwd":"dir"})).await;
        assert_eq!(response["data"]["exitCode"], 0);
        assert_eq!(response["data"]["output"], json!(root.join("dir")));
    }
    for args in [
        json!({"command":"touch wrong","cwd":"../"}),
        json!({"command":"touch wrong","cwd":"dir/sym"}),
        json!({"command":"touch wrong","elevated":true}),
        json!({"command":"touch wrong","sandbox":true}),
        json!({"command":"touch wrong","env":{"FOO":"untrusted"}}),
    ] {
        assert_eq!(run("execute", args).await["ok"], false);
    }
    assert!(!root.join("wrong").exists());
    let failure = run(
        "execute",
        json!({"command":"printf 'exit status' >&2; exit 23"}),
    )
    .await;
    assert_eq!(failure["ok"], false);
    assert_eq!(failure["data"]["exitCode"], 23);
    assert_eq!(failure["data"]["output"], "exit status");
    let timed = run("terminal.run", json!({"command":"sleep 4","timeout":120})).await;
    assert_eq!(timed["data"]["timedOut"], true);

    for command in ["printf done; exit 7", "sleep 0.1; printf done; exit 7"] {
        let started = run("execute", json!({"command":command,"isBackground":true})).await;
        assert_eq!(started["data"]["watched"], true);
        let done = event(socket, "tool.result").await;
        assert_eq!(done["nodeId"], id);
        assert_eq!(done["backgroundId"], started["data"]["backgroundId"]);
        assert_eq!(done["output"], "done");
        assert_eq!(done["exitCode"], 7);
    }

    let started = run(
        "execute",
        json!({"command":"printf '%s' \"$$\" > process; exec sleep 45","isBackground":true}),
    )
    .await;
    assert_eq!(started["data"]["watched"], true);
    let pid: i32 = timeout(Duration::from_secs(8), async {
        loop {
            if let Some(pid) = fs::read_to_string(root.join("process"))
                .ok()
                .and_then(|s| s.parse().ok())
            {
                break pid;
            }
            sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .unwrap();
    let process = std::path::PathBuf::from(format!("/proc/{pid}"));
    assert!(pid > 1 && process.exists());
    set_grants(socket, id, json!({"terminal":false})).await;
    timeout(Duration::from_secs(8), async {
        while process.exists() {
            sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(
        call("execute", json!({"command":"printf disabled"}), false)
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    set_grants(socket, id, json!({"terminal":true})).await;
    assert_eq!(
        run("execute", json!({"command":"printf restored"})).await["data"]["output"],
        "restored"
    );
}
