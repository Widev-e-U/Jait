//! Validate the same raw replies on both sides, without running a model.
use super::*;

#[cfg_attr(
    not(feature = "reference-tests"),
    ignore = "manual TypeScript comparison"
)]
#[test]
fn report_shapes_identity_bounds_and_masking_match_the_live_validator() {
    let output=std::process::Command::new("node")
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args(["--import","tsx","--input-type=module","-e",r###"
import {parseAgentTaskReport} from "../gateway/src/services/orchestration/agent-report.ts";
import {extractReport} from "../gateway/src/services/orchestration/executor.ts";
const ids={taskId:'task',attemptId:'current'};
const base={...ids,status:'completed',summary:' Done '};
const sample=[
 {}, {status:'failed',error:' Failed '},{status:'blocked',error:' Missing '},
 {summary:'\uFEFF∆\u00a0',followUps:[' ', ' ok ', '\u0085']},
 {artifacts:[{path:'./out/file',kind:' report '},{path:'out/other',kind:false},{path:'out//third',unused:1}]},
 {summary:'X'.repeat(4001),followUps:['a'.repeat(501)]},
 {summary:'x'.repeat(3997)+'🦀XX',artifacts:[{path:'out/a',kind:'a'.repeat(63)+'XX'}]},
 {status:'failed',error:'e'.repeat(2001)},
 {summary:'password=fixture passwd:abc api_key: abc key=ordinary secret: sample token = test api-key=foo'},
 {summary:'ghp_'+'a'.repeat(21)+' github_pat_'+'y'.repeat(24)+' sk-'+'b'.repeat(22)+' AKIA'+'B'.repeat(16)},
 {summary:'-----BEGIN TEST PRIVATE KEY-----\nplaceholder\n-----END TEST PRIVATE KEY-----'},
 {summary:'bearer '+'b'.repeat(15),followUps:['SECRET: value'],artifacts:[{path:'ok',kind:'password=example'}]},
 {summary:'bearer\uFEFF'+'b'.repeat(18),followUps:['token\uFEFF=sample']},
 {status:'failed',error:' '},{status:'failed'}, {status:'blocked',error:1},
 {summary:null}, {summary:'\uFEFF '}, {error:null},{error:'bad'}, {status:'passed'}, {taskId:'other'}, {attemptId:'old'},
 {changedFiles:null},{changedFiles:Array(501).fill('out/a')}, {changedFiles:[]}, {artifacts:[]},
 {artifacts:[null]}, {artifacts:[['out/a','file']]}, {artifacts:[{}]}, {artifacts:[{path:3}]}, {artifacts:null},
 {artifacts:Array(51).fill({path:'out/b'})}, {artifacts:Array(50).fill({path:'out/c'})},
 {followUps:Array(20).fill('check')},{followUps:Array(21).fill('check')},{followUps:[4]}, {followUps:null},
 ...['verified','verification','verifiedBy','passed','success','state','gates','commands','command','approved','other'].map(k=>({[k]:true})),
 ...['.', '..','..//out','/root','a\\b','D:/secret','name:resource','out/\nfile','x'.repeat(241),'out/gho_'+'x'.repeat(26)].map(path=>({artifacts:[{path}]}))
].map(item=>JSON.stringify({...base,...item}));
sample.push('not a report', '42','null','"text"',JSON.stringify(['task','current','completed','Done',[],[],[]]),
 'result:\n'+JSON.stringify(base)+'\nend', JSON.stringify([base]),JSON.stringify(base)+JSON.stringify(base));
const results=sample.map(text=>{
 const got=parseAgentTaskReport(extractReport(text),ids);
 return {text,expected:got.ok?got.report:null};
});
console.log(JSON.stringify(results));
"###])
        .output().expect("TypeScript report contract");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let samples: Vec<Value> = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(samples.len(), 67);
    let attempt = report_tests::attempt();
    for (index, row) in samples.iter().enumerate() {
        let actual = match report(&attempt, row["text"].as_str().unwrap(), "") {
            TextOutcome::Passed {
                report,
                verification,
            } => {
                assert!(verification.is_empty());
                assert_eq!(report["status"], "completed");
                report
            }
            TextOutcome::Failed {
                report: Some(value),
                error,
                retryable,
                ..
            } => {
                assert_eq!(value["error"], error);
                assert_eq!(retryable, value["status"] == "failed");
                value
            }
            TextOutcome::Failed { report: None, .. } => Value::Null,
            _ => panic!("unexpected outcome at {index}"),
        };
        assert_eq!(actual, row["expected"], "case {index}");
    }
}

#[test]
fn no_write_claim_or_secret_can_be_added_by_a_report() {
    let attempt = report_tests::attempt();
    let base = json!({"taskId":"task","attemptId":"current","status":"completed","summary":"OK"});
    for extra in [
        json!({"changedFiles":["out/allowed-by-name-only"]}),
        json!({"artifacts":[{"path":"out/.env.local"}]}),
        json!({"artifacts":[{"path":"out/fixture-provider-key"}]}),
        json!({"artifacts":[{"path":"out/.git/config"}]}),
    ] {
        let mut value = base.clone();
        value
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        assert!(matches!(
            report(&attempt, &value.to_string(), "fixture-provider-key"),
            TextOutcome::Failed { report: None, .. }
        ));
    }
    let repeated = r#"{"taskId":"other","taskId":"task","attemptId":"current","status":"completed","summary":"OK"}"#;
    assert!(matches!(
        report(&attempt, repeated, ""),
        TextOutcome::Failed { report: None, .. }
    ));
}
