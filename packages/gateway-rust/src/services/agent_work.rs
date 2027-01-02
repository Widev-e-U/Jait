//! Private, tool-free background turns. SQL and prompt are embedded from the same
//! reviewed source as the production gateway. Model calls never hold a DB lock.
use crate::{
    db::{identifiers::uuidv7, worker::DatabaseWorker},
    execution::process_runner::ProcessCancellation,
    services::{
        jait_llm::{
            JaitLlmConfig, ResolveJaitLlmOptions, ResolvedJaitLlmConfig,
            call_private_jait_llm_completion, resolve_jait_llm_config,
        },
        jait_models::JaitBackend,
        users::UserService,
    },
    text::{js_trim, js_unsigned_integer, utf16_truncate},
    time::{default_clock, iso},
};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::HashMap, sync::LazyLock, time::Duration};

pub(crate) mod sources;
use sources::Sources;
pub(crate) fn enabled() -> bool {
    std::env::var("JAIT_AGENT_AUTONOMY").as_deref() == Ok("1")
}
pub(crate) static SQL: LazyLock<HashMap<String, String>> = LazyLock::new(|| {
    serde_json::from_str::<HashMap<String, Vec<String>>>(include_str!(
        "../../../gateway/src/services/agent-work.json"
    ))
    .expect("embedded agent queries")
    .into_iter()
    .map(|(key, lines)| (key, lines.join("\n")))
    .collect()
});
pub(crate) const INTERNAL_SOURCES: &[&str] = &["manual", "webhook", "memory", "reminder", "job"];
pub(crate) const SOURCES: &[&str] = &[
    "manual",
    "webhook",
    "memory",
    "reminder",
    "job",
    "messenger",
    "email",
    "calendar",
];

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Work {
    id: String,
    user: String,
    agent: String,
    model: Option<String>,
    generation: i64,
    rule: Value,
    item: String,
    resource: String,
    thread: String,
    note_revision: i64,
    depth: i64,
    peers: Value,
    version: i64,
    profile_version: String,
    through: i64,
    persona: Option<String>,
    request: Option<String>,
    answers: Value,
    note: String,
    changes: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Outcome {
    result: String,
    note: String,
    #[serde(default, deserialize_with = "wait_minutes")]
    wait_minutes: Option<i64>,
    #[serde(default)]
    wait_for_event: bool,
    #[serde(default)]
    questions: Vec<Question>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Question {
    agent_id: String,
    question: String,
}

fn wait_minutes<'de, D: serde::Deserializer<'de>>(input: D) -> Result<Option<i64>, D::Error> {
    let n = Value::deserialize(input)?;
    js_unsigned_integer(&n)
        .filter(|v| (5..=1440).contains(v))
        .map(|v| Some(v as i64))
        .ok_or_else(|| serde::de::Error::custom("Expected a whole wait between 5 and 1440 minutes"))
}

fn load(db: &Connection, id: &str, now: i64) -> rusqlite::Result<Option<Work>> {
    db.query_row(&SQL["load"], params![id, now, now], |r| {
        r.get::<_, String>(0)
    })
    .optional()?
    .map(|s| serde_json::from_str(&s).map_err(|_| rusqlite::Error::InvalidQuery))
    .transpose()
}
fn current(db: &Connection, w: &Work, now: i64) -> rusqlite::Result<bool> {
    Ok(load(db, &w.id, now)?.is_some_and(|x| {
        x.generation == w.generation
            && x.version == w.version
            && x.profile_version == w.profile_version
            && x.note_revision == w.note_revision
            && x.peers == w.peers
    }))
}
#[cfg(test)]
fn claim(db: &mut Connection, now: i64) -> rusqlite::Result<Option<Work>> {
    claim_from(db, now, SOURCES)
}

#[cfg(test)]
fn claim_from(db: &mut Connection, now: i64, sources: &[&str]) -> rusqlite::Result<Option<Work>> {
    claim_with_budget(db, now, sources, super::agent_runtime::EXECUTIONS)
}

fn claim_with_budget(
    db: &mut Connection,
    now: i64,
    sources: &[&str],
    limit: usize,
) -> rusqlite::Result<Option<Work>> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.execute(&SQL["recover"], params![now, now, now])?;
    if !super::agent_runtime::execution_room(&tx, limit)? {
        tx.commit()?;
        return Ok(None);
    }
    let id = tx
        .query_row(
            &SQL["next"],
            params![json!(sources).to_string(), now, now, now, now, now],
            |r| r.get::<_, String>(0),
        )
        .optional()?;
    let work = if let Some(id) = id {
        tx.query_row(
            &SQL["claim"],
            params![now, now, uuidv7().to_string(), id],
            |_| Ok(()),
        )?;
        load(&tx, &id, now)?
    } else {
        None
    };
    tx.commit()?;
    Ok(work)
}
#[cfg(test)]
fn finish(db: &mut Connection, w: &Work, answer: &str, now: i64) -> rusqlite::Result<bool> {
    finish_checked(db, w, answer, now, |_| Ok(true))
}

fn finish_checked(
    db: &mut Connection,
    w: &Work,
    answer: &str,
    now: i64,
    allowed: impl Fn(&Connection) -> rusqlite::Result<bool>,
) -> rusqlite::Result<bool> {
    let Ok(out) = serde_json::from_str::<Outcome>(answer) else {
        return Ok(false);
    };
    // The outcome schema counts code points. The activity preview still uses UTF-16.
    let result = js_trim(&out.result);
    if result.is_empty()
        || result.contains('\0')
        || out.note.contains('\0')
        || result.chars().count() > 12000
        || out.note.chars().count() > 4000
        || out.questions.len() > 4
        || out.questions.iter().any(|q| q.question.contains('\0'))
    {
        return Ok(false);
    }
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if !current(&tx, w, now)? || !allowed(&tx)? {
        return Ok(false);
    }
    for q in &out.questions {
        let question = js_trim(&q.question);
        if q.agent_id == w.agent
            || !w.rule["peers"]
                .as_array()
                .is_some_and(|peers| peers.contains(&json!(q.agent_id)))
            || question.is_empty()
            || question.chars().count() > 1500
            || tx
                .query_row(
                    &SQL["ask"],
                    params![q.agent_id, question, now, now, w.id, q.agent_id],
                    |_| Ok(()),
                )
                .optional()?
                .is_none()
        {
            return Ok(false);
        }
    }
    let status = if !out.questions.is_empty() || out.wait_for_event || out.wait_minutes.is_some() {
        "waiting"
    } else {
        "done"
    };
    let due = out.wait_minutes.map(|m| now + m * 60000);
    tx.execute(
        &SQL["finish"],
        params![
            status,
            due,
            out.note,
            result,
            now,
            w.id,
            w.generation,
            w.note_revision,
            now
        ],
    )?;
    let date = iso(now).map_err(|_| rusqlite::Error::InvalidQuery)?;
    tx.execute(
        &SQL["record"],
        params![w.thread, w.user, w.agent, w.model, date, date, date],
    )?;
    tx.execute(
        &SQL["activity"],
        params![
            uuidv7().to_string(),
            w.thread,
            utf16_truncate(result, 500),
            json!({"role":"assistant","content":result,"workId":w.id,"through":w.through})
                .to_string(),
            date
        ],
    )?;
    if !allowed(&tx)? {
        return Ok(false);
    }
    tx.commit()?;
    Ok(true)
}
fn evidence(db: &Connection, w: &Work, now: i64) -> rusqlite::Result<Value> {
    let source = w.rule["source"].as_str().unwrap_or("");
    let read = |r: &rusqlite::Row<'_>| r.get::<_, String>(0);
    Ok(match source {
        "memory" => json!(db.query_row(
            &SQL[source],
            params![w.user, w.resource, w.item, iso(now).unwrap_or_default()],
            read
        )?),
        "reminder" => json!(db.query_row(&SQL[source], params![w.user, w.resource], read)?),
        "job" => json!(db.query_row(&SQL[source], params![w.user, w.resource, w.item], read)?),
        _ => Value::Null,
    })
}

pub(crate) async fn complete(
    worker: &DatabaseWorker,
    user: String,
    model: Option<String>,
    thread: &str,
    instruction: &str,
    prompt: &str,
    cancel: &ProcessCancellation,
) -> Result<String, String> {
    let llm = resolve_model(worker, user, model).await?;
    submit(&llm, thread, instruction, prompt, cancel).await
}

async fn resolve_model(
    worker: &DatabaseWorker,
    user: String,
    model: Option<String>,
) -> Result<ResolvedJaitLlmConfig, String> {
    let settings = worker
        .run(move |db| Ok(UserService::new(db).get_settings(&user)?))
        .await
        .map_err(|e| e.to_string())?;
    let keys = settings.api_keys.into_iter().collect();
    let config = JaitLlmConfig::from_environment();
    resolve_jait_llm_config(ResolveJaitLlmOptions {
        config: &config,
        api_keys: &keys,
        requested_model: model.as_deref(),
        jait_backend: JaitBackend::parse(&settings.jait_backend),
        strict_model: true,
    })
}

async fn submit(
    llm: &ResolvedJaitLlmConfig,
    thread: &str,
    instruction: &str,
    prompt: &str,
    cancel: &ProcessCancellation,
) -> Result<String, String> {
    tokio::time::timeout(
        Duration::from_secs(90),
        call_private_jait_llm_completion(
            llm,
            vec![
                json!({"role":"system","content":instruction}),
                json!({"role":"user","content":prompt}),
            ],
            Some(3000),
            Some(0.0),
            thread,
            cancel,
        ),
    )
    .await
    .map_err(|_| "Agent turn timed out".to_string())?
}
fn prompt(work: &Work, evidence: &Value) -> String {
    json!({"purpose":work.rule["purpose"],"persona":work.persona,"agentId":work.agent,
        "request":work.request,"peers":if work.depth<3 {work.peers.clone()} else {json!([])},
        "answers":work.answers,"checkpoint":work.note,"changes":work.changes,"source":work.rule["source"],
        "evidence":evidence}).to_string()
}

mod runner;
pub(crate) use runner::agent_responsibility_runner;

#[cfg(test)]
pub(crate) mod contract_tests;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn private_team_contract() {
        let f: Value =
            serde_json::from_str(include_str!("../../../../tests/contract/agent-work.json"))
                .unwrap();
        let now = f["now"].as_i64().unwrap();
        let mut db = Connection::open_in_memory().unwrap();
        crate::db::migrate_database(&db).unwrap();
        for agent in ["manager", "scheduler", "accounts"] {
            db.execute("INSERT INTO persona_agents VALUES(?,'owner',?,'v1')",params![agent,
              json!({"providerId":"jait","reportsToId":(agent!="manager").then_some("manager")}).to_string()]).unwrap();
        }
        db.execute_batch("INSERT INTO team_rooms VALUES('room','owner','manager','{}')")
            .unwrap();
        db.execute(
            &SQL["create"],
            params![
                "sub",
                "owner",
                "manager",
                "webhook",
                "sub",
                f["rule"].to_string(),
                now,
                None::<String>
            ],
        )
        .unwrap();
        for inserted in [true, false] {
            assert_eq!(
                db.query_row(
                    &SQL["event"],
                    params![
                        "owner",
                        "webhook",
                        "sub",
                        "meeting",
                        "first",
                        now,
                        None::<i64>,
                        0
                    ],
                    |_| Ok(())
                )
                .optional()
                .unwrap()
                .is_some(),
                inserted
            );
        }
        let first = claim(&mut db, now).unwrap().unwrap();
        let mut malformed = f["consult"].clone();
        malformed["questions"][1]["question"] = json!("Which decisions are open?\0hidden suffix");
        assert!(!finish(&mut db, &first, &malformed.to_string(), now).unwrap());
        let children: i64 = db
            .query_row(
                "SELECT count(*) FROM agent_work WHERE parent_id=?",
                [&first.id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(children, 0);
        let unchanged = load(&db, &first.id, now).unwrap().unwrap();
        assert_eq!(unchanged.note, first.note);
        assert_eq!(unchanged.note_revision, first.note_revision);
        assert!(finish(&mut db, &first, &f["consult"].to_string(), now).unwrap());
        let a = claim(&mut db, now).unwrap().unwrap();
        let b = claim(&mut db, now).unwrap().unwrap();
        assert_ne!(a.agent, b.agent);
        assert!(finish(&mut db, &a, &f["answer"].to_string(), now).unwrap());
        assert!(claim(&mut db, now).unwrap().is_none());
        assert!(finish(&mut db, &b, &f["answer"].to_string(), now).unwrap());
        let review = claim(&mut db, now).unwrap().unwrap();
        assert_eq!(review.thread, first.thread);
        assert_eq!(review.answers.as_array().unwrap().len(), 2);
        let later = now + 121000;
        let replacement = claim(&mut db, later).unwrap().unwrap();
        assert!(!finish(&mut db, &review, &f["answer"].to_string(), later).unwrap());
        assert!(finish(&mut db, &replacement, &f["wait"].to_string(), later).unwrap());
        db.execute_batch("UPDATE agent_usage SET runs=8").unwrap();
        assert!(claim(&mut db, later + 600000).unwrap().is_none());
    }
}
