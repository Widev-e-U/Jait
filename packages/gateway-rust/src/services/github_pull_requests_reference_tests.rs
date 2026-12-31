//! Differential coverage for the service boundary. Both CLI adapters are fake.
use super::*;
use crate::{
    execution::process_runner::ProcessPool, routes::git::GitCommandAuthority,
    services::git_forge::ForgeRepository,
};
use std::{
    num::NonZeroU16,
    path::PathBuf,
    process::Command,
    sync::{Arc, Mutex, OnceLock},
};

fn reference() -> &'static Value {
    static DATA: OnceLock<Value> = OnceLock::new();
    DATA.get_or_init(|| {
        let script = r###"
import {GitHubPullRequestService} from "../gateway/src/services/github-pull-requests.ts";
const remote="https://github.com/owned/repo.git";
const requests=[];
const rows=[
 {number:7,title:"Issue",state:"merged",url:"https://github.com/owned/repo/pull/7",
  author:{login:"\ufeffalice ",name:"   "},baseRefName:"main",headRefName:"feature",isDraft:true,
  reviewDecision:"APPROVED",mergeStateStatus:"CLEAN",body:"sample",maintainerCanModify:true,mergeable:"MERGEABLE",
  additions:"3",deletions:2,changedFiles:1,labels:[{name:"bug",color:"ab0011"},{},null],
  statusCheckRollup:[{context:"CI",state:"SUCCESS",targetUrl:" \ufeffhttps://example.invalid/build  "},{name:"",status:"RUNNING"},{}],
  comments:[{id:"note",author:{login:"alice"},body:"body",url:"\ufeff "},{}],
  reviews:[{id:"r1",author:{login:"bob"},state:"APPROVED",submittedAt:"today"}],
  commits:[{oid:"abc",authors:[{},null,{login:"\u0085"}],committedDate:"today",messageHeadline:"message"}],
  files:[{},null,{path:"src/lib.rs",additions:"0x10",deletions:false}]},
 {number:8,url:"https://github.com/owned/repo/pull/8",state:"CLOSED",isDraft:"false",maintainerCanModify:1,
  author:{login:"\ufeff",name:"noname"},changedFiles:"\ufeff2e1",additions:true,deletions:"not numeric",
  comments:[null],reviews:[null],commits:[{},null],files:[{path:"a",additions:[],deletions:[3]}]},
 {number:9,url:"https://github.com/owned/repo/pull/9",state:null,
  additions:"",deletions:"0b110",changedFiles:"0o10",files:null}
];
const client=new GitHubPullRequestService(async(args,options)=>{
 requests.push({args,input:options?.input??null,max:options?.maxOutputBytes});
 const result=args[1]==="list"?rows:args[1]==="view"?rows[0]:null;
 return {stdout:args[1]==="diff"?"patch":JSON.stringify(result),stderr:""};
});
const list=await client.list(remote,"all",10);
const detail=await client.get(remote,7);
const diff=await client.diff(remote,7);
await client.comment(remote,7,"review\ncomment");
await client.review(remote,7,"approve","\ufeff");
await client.review(remote,7,"request_changes","please fix");
await client.review(remote,7,"comment","see note");
for(const method of ["merge","squash","rebase"])await client.merge(remote,7,method,method==="squash");
for(const state of ["open","closed"])await client.setState(remote,7,state);
await client.update(remote,7,{title:"--option",body:""});
const details=[];
for(const row of rows) {
 const read=new GitHubPullRequestService(async()=>({stdout:JSON.stringify(row),stderr:""}));
 details.push(await read.get(remote,row.number));
}
console.log(JSON.stringify({list,detail,diff,details,requests,rows}));
"###;
        let output = Command::new("node")
            .args(["--import", "tsx", "--input-type=module", "-e", script])
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .output()
            .expect("TypeScript reference");
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        serde_json::from_slice(&output.stdout).expect("reference JSON")
    })
}

#[cfg_attr(
    not(feature = "reference-tests"),
    ignore = "manual TypeScript comparison"
)]
#[test]
fn summaries_and_nested_details_match_typescript() {
    let data = reference();
    let rows = data["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(
        Value::Array(rows.iter().map(summary).collect()),
        data["list"]
    );
    assert_eq!(
        Value::Array(rows.iter().map(detail).collect()),
        data["details"]
    );
    assert_eq!(detail(&rows[0]), data["detail"]);
}

#[cfg_attr(
    not(feature = "reference-tests"),
    ignore = "manual TypeScript comparison"
)]
#[tokio::test]
async fn read_and_write_arguments_match_typescript_before_authorization() {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let captured = calls.clone();
    let authority: GitCommandAuthority = Arc::new(move |request, _| {
        captured.lock().unwrap().push(request);
        Box::pin(async { Err("denied".into()) })
    });
    let session = ForgeSession::new(
        "alice".into(),
        PathBuf::from("/owned"),
        ForgeRepository::new("github.com", "owned", "repo").unwrap(),
        "test-secret".into(),
        authority,
        ProcessPool::new(NonZeroU16::new(1).unwrap()),
    )
    .unwrap();
    let service = GitHubPullRequestService::new(session);
    let cancel = ProcessCancellation::default;
    assert_eq!(
        service.list(ListState::All, 10, cancel()).await,
        Err(ForgeError::Denied)
    );
    assert_eq!(service.get(7, cancel()).await, Err(ForgeError::Denied));
    assert_eq!(service.diff(7, cancel()).await, Err(ForgeError::Denied));
    assert_eq!(
        service.comment(7, "review\ncomment", cancel()).await,
        Err(ForgeError::Denied)
    );
    for (event, text) in [
        (ReviewEvent::Approve, "\u{feff}"),
        (ReviewEvent::RequestChanges, "please fix"),
        (ReviewEvent::Comment, "see note"),
    ] {
        assert_eq!(
            service.review(7, event, text, cancel()).await,
            Err(ForgeError::Denied)
        );
    }
    for method in [MergeMethod::Merge, MergeMethod::Squash, MergeMethod::Rebase] {
        assert_eq!(
            service
                .merge(7, method, matches!(method, MergeMethod::Squash), cancel())
                .await,
            Err(ForgeError::Denied)
        );
    }
    for state in [NextState::Open, NextState::Closed] {
        assert_eq!(
            service.set_state(7, state, cancel()).await,
            Err(ForgeError::Denied)
        );
    }
    assert_eq!(
        service
            .update(7, Some("--option"), Some(""), cancel())
            .await,
        Err(ForgeError::Denied)
    );
    let expected = reference()["requests"].as_array().unwrap();
    assert_eq!(expected.len(), 13);
    assert_eq!(expected[2]["max"], MAX_DIFF_OUTPUT_BYTES);
    let calls = calls.lock().unwrap();
    assert_eq!(calls.len(), expected.len());
    for (request, source) in calls.iter().zip(expected) {
        let mut args: Vec<String> = serde_json::from_value(source["args"].clone()).unwrap();
        // Pin the authority's hostname and keep option-like titles literal.
        let repo = args.iter().position(|v| v == "--repo").unwrap() + 1;
        assert_eq!(args[repo], "owned/repo");
        args[repo].insert_str(0, "github.com/");
        if let Some(flag) = args.iter().position(|v| v == "--title") {
            let value = args.remove(flag + 1);
            args[flag] = format!("--title={value}");
        }
        assert_eq!(request.owner, "alice");
        assert_eq!(request.arguments, args);
        assert_eq!(
            request.input.as_deref(),
            source["input"].as_str().map(str::as_bytes)
        );
    }
}
