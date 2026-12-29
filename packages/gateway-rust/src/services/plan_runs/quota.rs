//! Budget ready tasks by the selected provider. A lookup is scoped to one
//! claim transaction, so an account update can take effect on the next wake.
use super::{NativeWorker, TextTask, VerificationCheck};
use crate::services::jait_models::{JaitBackend, decode_jait_model_id};
use crate::services::users::UserService;
use chrono::{DateTime, Utc};
use rusqlite::{Connection, params};
use std::collections::{HashMap, HashSet};

const PER_PROVIDER: usize = 2;
const CHECK: &str = "check";

#[derive(Default)]
pub(crate) struct DispatchBudget {
    active: Vec<(String, String)>,
    defaults: HashMap<String, (JaitBackend, JaitBackend)>,
    availability: HashMap<(String, String), bool>,
    pub(crate) waiting: bool,
}

impl DispatchBudget {
    pub(crate) fn new(active: Vec<(String, String)>) -> Self {
        Self {
            active,
            ..Self::default()
        }
    }

    // Match resolve_jait_llm_config without retaining credentials or model names.
    fn native_key(
        &mut self,
        db: &Connection,
        owner: &str,
        model: Option<&str>,
        backend: Option<JaitBackend>,
    ) -> rusqlite::Result<String> {
        let routed = |id: &str| decode_jait_model_id(crate::text::js_trim(id)).map(|r| r.backend);
        let selected = match model.and_then(routed).or(backend) {
            Some(b) => b,
            None => {
                if !self.defaults.contains_key(owner) {
                    let settings = UserService::new(db).get_settings(owner)?;
                    let default =
                        JaitBackend::parse(&settings.jait_backend).unwrap_or(JaitBackend::OpenAi);
                    let selected = settings
                        .selected_model
                        .as_deref()
                        .and_then(routed)
                        .unwrap_or(default);
                    self.defaults.insert(owner.to_owned(), (default, selected));
                }
                let (default, selected) = self.defaults[owner];
                if model.is_some() { default } else { selected }
            }
        };
        Ok(native_key(selected))
    }

    pub(super) fn admit_task(
        &mut self,
        db: &Connection,
        owner: &str,
        task: &TextTask,
    ) -> rusqlite::Result<Option<Vec<String>>> {
        let Some(worker) = self.admit(db, owner, &task.worker)? else {
            return Ok(None);
        };
        let mut keys = Vec::new();
        if worker != CHECK {
            keys.push(worker);
        }
        // Reviews run serially. Reserve a provider only once, even when it
        // also runs the worker. Optional reviews never put the task on hold.
        for gate in &task.verification {
            let VerificationCheck::Review { review } = &gate.check else {
                continue;
            };
            let key = self.native_key(db, owner, review.model.as_deref(), review.backend)?;
            if keys.contains(&key) {
                continue;
            }
            if self.permits(db, owner, &key, gate.required) {
                keys.push(key);
            } else if gate.required {
                return Ok(None);
            }
        }
        Ok(Some(keys))
    }

    pub(super) fn admit(
        &mut self,
        db: &Connection,
        owner: &str,
        worker: &NativeWorker,
    ) -> rusqlite::Result<Option<String>> {
        let key = match worker.selection() {
            NativeWorker::None => CHECK.into(),
            NativeWorker::Acp { provider_id, .. } => format!("acp:{provider_id}"),
            NativeWorker::Jait { model, backend } => {
                self.native_key(db, owner, model.as_deref(), *backend)?
            }
            NativeWorker::Agent { .. } => return Ok(None),
        };
        Ok(self.permits(db, owner, &key, true).then_some(key))
    }

    fn permits(&mut self, db: &Connection, owner: &str, key: &str, required: bool) -> bool {
        if key == CHECK {
            return true;
        }
        if self
            .active
            .iter()
            .filter(|(who, k)| who == owner && k == key)
            .count()
            >= PER_PROVIDER
        {
            return false;
        }
        let Some(kind) = provider_type(key) else {
            return true;
        };
        let available = *self
            .availability
            .entry((owner.to_owned(), kind.to_owned()))
            .or_insert_with(|| available(db, owner, kind, Utc::now()).unwrap_or(true));
        self.waiting |= required && !available;
        available
    }
}

fn native_key(backend: JaitBackend) -> String {
    format!("jait:{}", backend.as_str())
}

pub(in crate::services) fn native_available(
    db: &Connection,
    owner: &str,
    keys: &[String],
    backend: JaitBackend,
) -> rusqlite::Result<bool> {
    if !keys.contains(&native_key(backend)) {
        return Ok(false);
    }
    available(db, owner, backend.as_str(), Utc::now())
}

fn provider_type(key: &str) -> Option<&str> {
    if let Some(id) = key.strip_prefix("acp:") {
        return (!id.is_empty()).then_some(id);
    }
    key.split(':')
        .nth(1)
        .filter(|v| !v.is_empty() && *v != "default")
}

fn exhausted(
    status: Option<&str>,
    utilization: Option<f64>,
    reset: Option<&str>,
    now: DateTime<Utc>,
) -> bool {
    (status == Some("rejected") || utilization.is_some_and(|v| v >= 1.0))
        && reset
            .and_then(|r| DateTime::parse_from_rfc3339(r).ok())
            .is_none_or(|t| t > now)
}

// Only the owner's accounts participate. Missing snapshots mean unknown
// capacity. One exhausted window blocks that account until its reset.
fn available(
    db: &Connection,
    owner: &str,
    kind: &str,
    now: DateTime<Utc>,
) -> rusqlite::Result<bool> {
    let mut query = db.prepare_cached(
        "SELECT a.id,u.status,u.utilization,u.resets_at
           FROM provider_accounts a LEFT JOIN provider_usage u ON u.account_id=a.id
           WHERE a.user_id=?1 AND a.provider_type=?2",
    )?;
    let mut rows = query.query(params![owner, kind])?;
    let mut accounts = HashSet::new();
    let mut blocked = HashSet::new();
    while let Some(row) = rows.next()? {
        let id: String = row.get(0)?;
        let status: Option<String> = row.get(1)?;
        let reset: Option<String> = row.get(3)?;
        if exhausted(status.as_deref(), row.get(2)?, reset.as_deref(), now) {
            blocked.insert(id.clone());
        }
        accounts.insert(id);
    }
    Ok(accounts.is_empty() || blocked.len() < accounts.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plan_review_reserves_each_provider_once_and_keeps_optional_work_nonblocking() {
        use crate::services::jait_models::encode_jait_model_id;
        use serde_json::json;
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE provider_accounts(id TEXT,user_id TEXT,provider_type TEXT);
            CREATE TABLE provider_usage(account_id TEXT,status TEXT,utilization REAL,resets_at TEXT);
            INSERT INTO provider_accounts VALUES ('a','u','ollama');").unwrap();
        let same = json!({"label":"same","review":{"criteria":"verify","model":"test","backend":"openai"}});
        let routed = encode_jait_model_id(JaitBackend::Ollama, "node", "judge");
        let mut task: TextTask = serde_json::from_value(json!({
            "id":"task","title":"Review","worker":{"kind":"jait","model":"test","backend":"openai"},
            "verification":[same,same,{"label":"other","review":{"criteria":"verify","model":routed}}]
        })).unwrap();
        let claim = |budget: &mut DispatchBudget, task: &TextTask| {
            budget.admit_task(&db, "u", task).unwrap()
        };
        let keys = claim(&mut DispatchBudget::default(), &task).unwrap();
        assert_eq!(keys, ["jait:openai", "jait:ollama"]);
        let full = || DispatchBudget::new(vec![("u".into(), "jait:ollama".into()); PER_PROVIDER]);
        assert!(claim(&mut full(), &task).is_none());
        assert_eq!(
            full().admit_task(&db, "other", &task).unwrap().unwrap(),
            keys
        );
        task.verification[2].required = false;
        assert_eq!(claim(&mut full(), &task).unwrap(), ["jait:openai"]);
        db.execute(
            "INSERT INTO provider_usage VALUES('a','rejected',NULL,NULL)",
            [],
        )
        .unwrap();
        let mut budget = DispatchBudget::default();
        assert_eq!(claim(&mut budget, &task).unwrap(), ["jait:openai"]);
        assert!(!budget.waiting);
        task.verification[2].required = true;
        assert!(claim(&mut budget, &task).is_none());
        assert!(budget.waiting);
        db.execute(
            "UPDATE provider_usage SET resets_at='2001-01-01T00:00:00Z'",
            [],
        )
        .unwrap();
        assert_eq!(claim(&mut DispatchBudget::default(), &task).unwrap(), keys);
    }

    #[test]
    fn plan_tools_quota_only_waits_for_current_exhausted_windows() {
        let at = DateTime::parse_from_rfc3339("2026-10-13T00:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        for (status, util, reset, blocked) in [
            (None, None, None, false),
            (Some("allowed"), Some(0.99), None, false),
            (
                Some("allowed"),
                Some(1.0),
                Some("2026-10-13T00:00:01Z"),
                true,
            ),
            (None, Some(1.5), Some("2026-10-13T00:00:00Z"), false),
            (
                Some("rejected"),
                None,
                Some("2026-10-13T01:00:00+02:00"),
                false,
            ),
            (Some("rejected"), Some(0.1), None, true),
            (Some("rejected"), None, Some("invalid"), true),
        ] {
            assert_eq!(exhausted(status, util, reset, at), blocked);
        }
        for (key, t) in [
            ("acp:a:b", Some("a:b")),
            ("acp:", None),
            ("jait:ollama", Some("ollama")),
            ("other:default", None),
            ("check", None),
        ] {
            assert_eq!(provider_type(key), t);
        }
    }
    #[test]
    fn plan_tools_quota_is_owned_per_provider_and_check_only_tasks_bypass_it() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE provider_accounts(id TEXT,user_id TEXT,provider_type TEXT);
          CREATE TABLE provider_usage(account_id TEXT,status TEXT,utilization REAL,resets_at TEXT);
          INSERT INTO provider_accounts VALUES ('a','u','ollama'),('b','u','ollama'),('c','other','ollama');
          INSERT INTO provider_usage VALUES('a','allowed',0.1,NULL),('a','rejected',NULL,NULL);").unwrap();
        let choice = NativeWorker::Jait {
            model: Some("saved".into()),
            backend: Some(JaitBackend::Ollama),
        };
        let acp = NativeWorker::Acp {
            provider_id: "test".into(),
            model: None,
        };
        let mut budget = DispatchBudget::new(vec![("u".into(), "acp:test".into()); 2]);
        assert!(budget.admit(&db, "u", &acp).unwrap().is_none());
        assert_eq!(
            budget.admit(&db, "other", &acp).unwrap().as_deref(),
            Some("acp:test")
        );
        assert_eq!(
            budget.admit(&db, "u", &choice).unwrap().as_deref(),
            Some("jait:ollama")
        );
        assert!(!budget.waiting);
        db.execute(
            "INSERT INTO provider_usage VALUES('b','allowed',1.0,NULL)",
            [],
        )
        .unwrap();
        let mut next = DispatchBudget::default();
        assert!(next.admit(&db, "u", &choice).unwrap().is_none());
        assert!(next.waiting);
        assert!(next.admit(&db, "other", &choice).unwrap().is_some());
        assert!(next.admit(&db, "nobody", &choice).unwrap().is_some());
        assert_eq!(
            next.admit(&db, "u", &NativeWorker::None)
                .unwrap()
                .as_deref(),
            Some(CHECK)
        );
    }
}
