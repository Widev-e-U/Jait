//! Differential checks use one disposable account and a separate reference tree.
use super::{
    tests::{Fixture, SESSION, line},
    *,
};
use serde_json::json;
use std::{fs, io::Write as _, os::unix::fs::symlink, process::Command};

fn append(path: &Path, text: &str) {
    let mut f = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .unwrap();
    f.write_all(text.as_bytes()).unwrap();
}

fn child(unified: &Path, letter: &str, session: &str, fields: (&str, &str), text: &str) -> PathBuf {
    let dir = unified.join(format!("child-{}", letter.repeat(24)));
    fs::create_dir_all(dir.join("journal")).unwrap();
    fs::write(
        dir.join("listing-summary.json"),
        json!({"entry":{(fields.0):{(fields.1):session}}}).to_string(),
    )
    .unwrap();
    append(&dir.join("journal/1.jsonl"), text);
    dir
}

#[cfg_attr(
    not(feature = "reference-tests"),
    ignore = "manual TypeScript comparison"
)]
#[test]
fn scoped_custom_home_and_linked_turns_match_typescript() {
    let f = Fixture::new();
    let result=Command::new("node").current_dir(env!("CARGO_MANIFEST_DIR"))
        .args(["--import","tsx","--input-type=module","-e",r###"import fs from "node:fs";
import {join} from "node:path";
import {openVibeUsageJournal} from "../gateway/src/providers/vibe-usage.ts";
const [home, id] = process.argv.slice(1);
const base = join(home, "custom");
const unified = join(base, "logs/session/unified");
const root = join(unified, id, "journal");
const line = (action,input) => JSON.stringify({type:"action_result",payload:{action_id:action,
    result:{result:{usage:{input_tokens:input,output_tokens:2}}}}})+"\n";
const add = (name, value) => fs.appendFileSync(join(root, name + ".jsonl"), value);
function child(key,parent,path,record) {
    const dir=join(unified,"child-"+key.repeat(24));
    fs.mkdirSync(join(dir,"journal"),{recursive:true});
    const [side, field]=path.split(".");
    fs.writeFileSync(join(dir,"listing-summary.json"), JSON.stringify({entry:{[side]:{[field]:parent}}}));
    fs.appendFileSync(join(dir,"journal","1.jsonl"),record);
}
fs.mkdirSync(root,{recursive:true});
add("1",line("history",500));
child("a",id,"identity.root_session_id",line("old-child",100));
const journal=openVibeUsageJournal(home,id,base);
if (!journal) throw new Error("Missing journal");
const results=[];
function finish() {
  const calls=journal.readTurnUsage();
  const sum=k=>calls.reduce((n,v)=>n+v[k],0);
  results.push(!calls.length ? null : {prompt_tokens:sum("inputTokens"), completion_tokens:sum("outputTokens"),
    total_tokens:sum("inputTokens")+sum("outputTokens")});
}
journal.beginTurn();
const partial=line("split",7);
add("1",line("first",10)+partial.slice(0,20));
child("a",id,"identity.root_session_id",line("other",11));
child("b",id,"session.rootSessionId",line("first",14)+line("linked",20));
child("c","foreign","identity.rootSessionId",line("wrong",300));
child("d",id,"session.root_session_id",line("nested",3));
finish();
journal.beginTurn();
add("1",partial.slice(20)+line("first",10));
add("2",line("rotation",9));
child("e",id,"identity.rootSessionId",line("next",3));
finish();
journal.beginTurn();
fs.writeFileSync(join(root,"1.jsonl"),line("truncated",4));
finish();
journal.beginTurn();
finish();
console.log(JSON.stringify(results));"###])
        .arg(f.home.join("reference")).arg(SESSION).output().unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let expected: Value = serde_json::from_slice(&result.stdout).unwrap();
    fs::rename(f.home.join(".vibe"), f.home.join("custom")).unwrap();
    let path = unified_path(&[("VIBE_HOME".into(), "/home/agent/custom".into())]).unwrap();
    let unified = f.home.join(&path);
    let root = unified.join(SESSION).join("journal");
    let file = root.join("1.jsonl");
    append(&file, &line("history", 500));
    let linked = ("identity", "root_session_id");
    child(&unified, "a", SESSION, linked, &line("old-child", 100));
    let mut state = None;
    let mut actual = vec![];
    let partial = line("split", 7);
    for step in 0..4 {
        let baseline = Baseline::begin(&f.scope, path.clone(), SESSION, state.take()).unwrap();
        match step {
            0 => {
                append(&file, &format!("{}{}", line("first", 10), &partial[..20]));
                child(&unified, "a", SESSION, linked, &line("other", 11));
                child(
                    &unified,
                    "b",
                    SESSION,
                    ("session", "rootSessionId"),
                    &(line("first", 14) + &line("linked", 20)),
                );
                child(
                    &unified,
                    "c",
                    "foreign",
                    ("identity", "rootSessionId"),
                    &line("wrong", 300),
                );
                child(
                    &unified,
                    "d",
                    SESSION,
                    ("session", "root_session_id"),
                    &line("nested", 3),
                );
            }
            1 => {
                append(&file, &format!("{}{}", &partial[20..], line("first", 10)));
                append(&root.join("2.jsonl"), &line("rotation", 9));
                child(
                    &unified,
                    "e",
                    SESSION,
                    ("identity", "rootSessionId"),
                    &line("next", 3),
                );
            }
            2 => fs::write(&file, line("truncated", 4)).unwrap(),
            _ => {}
        }
        let (usage, next) = baseline.finish(&f.scope, SESSION).unwrap();
        actual.push(usage);
        state = Some(next);
    }
    assert_eq!(json!(actual), expected);
    assert_eq!(expected[0]["prompt_tokens"], 44);
    assert_eq!(expected[1]["prompt_tokens"], 19);
    assert_eq!(expected[2]["prompt_tokens"], 4);
    assert!(expected[3].is_null());
}

#[test]
fn only_linked_bounded_child_files_under_the_live_account_can_contribute() {
    let f = Fixture::new();
    let normal = unified_path(&[]).unwrap();
    assert_eq!(
        unified_path(&[("VIBE_HOME".into(), " \u{feff} ".into())]).unwrap(),
        normal
    );
    for p in [
        "/tmp/test",
        "relative",
        "/home/agent2/private",
        "/home/agent/../other",
        "/home/agent/allowed/../../other",
    ] {
        assert!(unified_path(&[("VIBE_HOME".into(), p.into())]).is_none());
    }
    symlink(f.home.join(".vibe"), f.home.join("alias")).unwrap();
    let alias = unified_path(&[("VIBE_HOME".into(), "/home/agent/alias".into())]).unwrap();
    assert!(Baseline::begin(&f.scope, alias, SESSION, None).is_none());
    let unified = f.home.join(&normal);
    let relation = ("session", "rootSessionId");
    let before = child(&unified, "a", "foreign", relation, &line("before", 100));
    let replaced = child(&unified, "b", SESSION, relation, &line("old", 100));
    let baseline = Baseline::begin(&f.scope, normal, SESSION, None).unwrap();
    fs::rename(replaced.join("journal"), replaced.join("original")).unwrap();
    child(&unified, "b", SESSION, relation, &line("new", 100));
    fs::write(
        before.join("listing-summary.json"),
        json!({"entry":{"identity":{"rootSessionId":SESSION}}}).to_string(),
    )
    .unwrap();
    let large = child(&unified, "c", SESSION, relation, &line("oversize", 100));
    let summary = large.join("listing-summary.json");
    append(&summary, &" ".repeat(MAX_SUMMARY_BYTES as usize));
    let linked = child(&unified, "d", SESSION, relation, &line("safe", 2));
    let soft = child(
        &unified,
        "e",
        SESSION,
        relation,
        &line("linked-summary", 100),
    );
    fs::remove_file(soft.join("listing-summary.json")).unwrap();
    symlink(
        linked.join("listing-summary.json"),
        soft.join("listing-summary.json"),
    )
    .unwrap();
    let shared = child(
        &unified,
        "f",
        SESSION,
        relation,
        &line("shared-summary", 100),
    );
    fs::hard_link(shared.join("listing-summary.json"), f.home.join("shared")).unwrap();
    let malformed = child(&unified, "g", SESSION, relation, &line("invalid-name", 100));
    assert!(malformed.is_dir());
    symlink(&linked, unified.join("child-0123456789abcdef")).unwrap();
    let (usage, _) = baseline.finish(&f.scope, SESSION).unwrap();
    assert_eq!(
        usage,
        Some(json!({"prompt_tokens":2,"completion_tokens":2,"total_tokens":4}))
    );
}
