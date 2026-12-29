//! Test fixture comparison only. Live plan workers always use their owned workspaces.
#[path = "../../../packages/gateway-rust/tests/plans/inert_workspaces.rs"]
mod inert_workspaces;

use inert_workspaces::{InertWorkspaces, WorkspaceProvider, WorkspaceRef};
use serde_json::{Value, json};

#[tokio::test]
async fn retry_and_recovery_return_fresh_results_like_the_reference() {
    let output=std::process::Command::new("bun").current_dir(concat!(env!("CARGO_MANIFEST_DIR"),"/../.."))
        .args(["--no-env-file","--no-install","-e",r#"
import { inertWorkspaces as work } from "./packages/gateway/src/services/orchestration/inert-workspaces.ts";
const result=[];
for (let run=0;run<3;run++) {
  for (const repoId of [undefined,"repo"]) {
    const ref={userId:"owner",repoId,runId:String(run),taskId:"t"};
    const write=["src"],guard=["src/*.test.ts"];
    work.assertRunHost(ref.userId,repoId);
    const previous=await work.prepareWrite(ref,write,guard);
    previous.branch="modified";
    const read=await work.prepareRead(ref);
    const next=await work.prepareWrite(ref,write,guard);
    const check=await work.checkScope(ref,read.path,write,guard,["outside"]);
    const done=await work.integrate(ref,write,"retry",guard);
    result.push([read,next,check,done]);
  }
}
console.log(JSON.stringify(result));
"#]).output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let expected: Vec<Value> = serde_json::from_slice(&output.stdout).unwrap();
    let mut actual = Vec::new();
    let work: &dyn WorkspaceProvider = &InertWorkspaces;
    for run in 0..3 {
        for repo_id in [None, Some("repo".to_owned())] {
            let item = WorkspaceRef {
                user_id: "owner".into(),
                repo_id,
                run_id: run.to_string(),
                task_id: "t".into(),
            };
            work.assert_run_host(&item.user_id, item.repo_id.as_deref());
            let writes = ["src".into()];
            let guards = ["src/*.test.ts".into()];
            let mut first = work.prepare_write(&item, &writes, &guards).await;
            first.branch = "modified".into();
            let read = work.prepare_read(&item).await;
            let write = work.prepare_write(&item, &writes, &guards).await;
            let check = work
                .check_scope(&item, &read.path, &writes, &guards, &["outside".into()])
                .await;
            let done = work.integrate(&item, &writes, "retry", &guards).await;
            assert_ne!(first, write);
            actual.push(json!([
               {"path":read.path,"branch":read.branch},{"path":write.path,"branch":write.branch},
               {"ok":check.ok,"outside":check.outside,"changed":check.changed},
               {"integrated":done.integrated,"head":done.head}
            ]));
        }
    }
    assert_eq!(actual, expected);
}
