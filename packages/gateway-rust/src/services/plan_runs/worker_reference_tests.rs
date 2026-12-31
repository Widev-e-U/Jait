//! Public saved-agent snapshots and runner selection compared with the TypeScript service.
//! The adapter is only registered. No credentials or external process are needed.
use super::*;
use crate::providers::{
    acp_adapter::{AcpAdapter, AcpDefinition},
    acp_provider::AcpProviderConfig,
};
use std::sync::{Arc, OnceLock};

fn reference() -> &'static Value {
    static DATA: OnceLock<Value> = OnceLock::new();
    DATA.get_or_init(|| {
        let output = std::process::Command::new("node")
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .args(["--import", "tsx","--input-type=module", "-e",r###"
import {createAgentResolver} from "../gateway/src/services/orchestration/agent-resolver.ts";
import {routeWorkers} from "../gateway/src/services/orchestration/worker-router.ts";
const profile={
 id:'agent-1', name:' \uFEFFMira\u00a0', role:'\tAuthor\n', persona:'Use the draft.', avatar:'sun',
 providerId:'jait',model:' \uFEFFgemma4:e4b ',repositoryIds:[],skillIds:[],allowedTools:['file.read','file.list'],
 paused:false,schedule:{kind:'adaptive',rules:''},notificationChannels:[],notificationEvents:[]
};
const changes=[{}, {model:null,name:'  '}, {model:undefined,role:undefined}, {model:'\uFEFF '}, {model:'provider/name:free'},
 {role:'Edited'}, {persona:'Updated'}, {name:'Renamed'}, {allowedTools:[]}, {allowedTools:['file.read']},
 {requiresApproval:'legacy'}, {requiresApproval:true,skillIds:['old-skill'],usesAllSkills:true},
 {tasks:[{id:'one',name:'Review',prompt:'Check',cron:'',jobId:'job-1'}],reportsToId:null},
 {providerId:'claude-code',model:null}, {providerId:'claude-code',name:' \uFEFF',model:' sonnet '},
 {providerId:'unavailable'}, {paused:true}, {paused:null}, {name:42}, {allowedTools:[null]}, {model:false},
 {avatar:'a'.repeat(41)}, {role:'a'.repeat(201)}, {persona:'a'.repeat(10001)},
 {schedule:{kind:'cron',cron:''}}, {schedule:{kind:'cron',cron:'* * * * *'}},
 {notificationEvents:['other']}, {allowedTools:Array(101).fill('file.read')}, {tasks:[{}]},
 {repositoryIds:['x'.repeat(201)]}, {model:'x'.repeat(201)}, {requiresApproval:null,notificationEvents:['blocked','task_done']},
 {schedule:{kind:'last-year'}}, {role:'\u0085'}, {skillIds:'all'}, {providerId:''}];
const profiles=changes.map(change=>{
 const data={...profile,...change};
 const resolve=createAgentResolver({getPersonaAgent:(id,owner)=>id==='agent-1'&&owner==='owner'?data:null},
 {isAcpProvider:(id,user)=>user==='owner'&&id==='claude-code'});
 return {data,expected:resolve('owner','agent-1'),other:resolve('other','agent-1')};
});
const routes=[];
for(const bound of [true,false]){
 const trace=[];
 const adapter=kind=>({run:async request=>{trace.push(kind);return {text:request.taskId}}});
 const router=routeWorkers({jait:adapter('jait'),acp:bound?adapter('acp'):undefined});
 for(const kind of ['jait','acp','agent','none','unknown']){
  const request={taskId:'task-9',worker:{kind}};
  const result=await router.run(request).then(v=>v.text,()=>null);
  routes.push({bound,kind,result,ran:trace.splice(0)});
 }
}
console.log(JSON.stringify({profiles,routes}));
"###])
            .output().expect("TypeScript worker contract");
        assert!(output.status.success(),"{}",String::from_utf8_lossy(&output.stderr));
        serde_json::from_slice(&output.stdout).unwrap()
    })
}

fn registry(bound: bool) -> ProviderRegistry {
    let registry = ProviderRegistry::default();
    if bound {
        registry.register(Arc::new(AcpAdapter::new(AcpDefinition {
            config: AcpProviderConfig {
                id: "claude-code".into(),
                command: "admission-fixture-only".into(),
                args: vec![],
                provider_type: "claude-code".into(),
                execution_node_id: None,
            },
            modes: vec!["supervised".into()],
            env: vec![],
            name: "Local test provider".into(),
            description: String::new(),
            availability_command: None,
            auth_enabled: false,
            registry: Value::Null,
        })));
    }
    registry
}

fn task(worker: Value) -> TextTask {
    let raw = json!({
        "id":"verify","title":"Verify output","worker":worker,
        "resources":{"writes":["out/result"]},
        "verification":[{"id":"check","label":"Output","check":{"kind":"artifact","path":"out/result"}}],
    });
    let Ok((task, _)) = super::super::parse_task(&raw, 0) else {
        panic!("invalid test plan")
    };
    task
}

#[cfg_attr(
    not(feature = "reference-tests"),
    ignore = "manual TypeScript comparison"
)]
#[test]
fn current_legacy_and_invalid_saved_profiles_match_owner_scoped_resolution() {
    let db = Connection::open_in_memory().unwrap();
    crate::db::migrate_database(&db).unwrap();
    let registry = registry(true);
    let rows = reference()["profiles"].as_array().unwrap();
    assert_eq!(rows.len(), 36);
    for (i, row) in rows.iter().enumerate() {
        db.execute("INSERT OR REPLACE INTO persona_agents (id,user_id,data,updated_at) VALUES ('agent-1','owner',?1,'now')",[row["data"].to_string()]).unwrap();
        let other = saved(&db, "other", "agent-1").unwrap().err().unwrap();
        assert_eq!(other, row["other"], "case {i}");
        let mut current = task(json!({"kind":"agent","agentId":"agent-1"}));
        let result = current.resolve(&db, "owner", &registry).unwrap();
        if let Some(reason) = row["expected"].as_str() {
            let Err(CreateRun::Invalid(issues)) = result else {
                panic!("case {i} must be rejected")
            };
            assert_eq!(issues[0]["code"], "agent_unavailable");
            // Native dispatch gives one owner-neutral message for unavailable providers.
            if row["data"]["providerId"] == "unavailable" {
                assert!(reason.contains("cannot carry workflow tasks"));
                assert!(
                    issues[0]["message"]
                        .as_str()
                        .unwrap()
                        .contains("no supervised local ACP worker")
                );
            } else {
                assert_eq!(
                    issues[0]["message"],
                    format!("agent agent-1: {reason}"),
                    "case {i}"
                );
            }
            continue;
        }
        assert!(result.is_ok(), "accepted reference profile {i}");
        assert_eq!(json!(current.worker), row["expected"], "case {i}");
        assert!(current.worker.live(&db, "owner").unwrap());
        assert!(!current.worker.live(&db, "other").unwrap());
        let restored: TextTask = serde_json::from_value(json!(current)).unwrap();
        assert_eq!(json!(restored.worker.selection()), row["expected"]["base"]);
        assert!(restored.supported_by_queue());
        db.execute("UPDATE persona_agents SET data=json_set(data,'$.persona','different') WHERE id='agent-1'",[]).unwrap();
        assert!(!restored.worker.live(&db, "owner").unwrap());
    }
}

#[cfg_attr(
    not(feature = "reference-tests"),
    ignore = "manual TypeScript comparison"
)]
#[test]
fn only_resolved_and_bound_runner_kinds_survive_queue_admission_and_restart() {
    let db = Connection::open_in_memory().unwrap();
    crate::db::migrate_database(&db).unwrap();
    let routes = reference()["routes"].as_array().unwrap();
    assert_eq!(routes.len(), 10);
    for row in routes {
        let kind = row["kind"].as_str().unwrap();
        let registry = registry(row["bound"].as_bool().unwrap());
        let input = match kind {
            "acp" => json!({"kind":kind,"providerId":"claude-code"}),
            "agent" => json!({"kind":kind,"agentId":"unresolved"}),
            _ => json!({"kind":kind}),
        };
        let mut admitted = Vec::new();
        if kind == "unknown" {
            assert!(serde_json::from_value::<NativeWorker>(input).is_err());
        } else if kind == "none" {
            // The check-only path can run verification, never an agent.
            let check: NativeWorker = serde_json::from_value(input).unwrap();
            assert!(matches!(check.selection(), NativeWorker::None));
        } else {
            let mut current = task(input);
            if current.resolve(&db, "owner", &registry).unwrap().is_ok() {
                let restored: TextTask = serde_json::from_value(json!(current)).unwrap();
                assert!(restored.supported_by_queue());
                let selected = restored.worker.selection();
                if let NativeWorker::Acp { provider_id, .. } = selected {
                    let launch = launch(&registry, "owner", provider_id).unwrap();
                    assert_eq!(restored.provider_stamp, Some(launch.stamp));
                }
                admitted.push(json!(selected)["kind"].clone());
            }
        }
        assert_eq!(Value::Array(admitted), row["ran"], "route {row}");
    }
}
