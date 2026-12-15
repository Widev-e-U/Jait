//! Share the Node tables. Store the reviewed template and its cursor, never
//! resolved arguments, error strings or page contents.
use super::definition;
use crate::db::identifiers::uuidv7;
use rusqlite::{Connection, OptionalExtension, Result, Row, params};
use serde::Serialize;
use serde_json::{Value, json};

#[derive(Clone, Debug)]
pub(super) struct Scope {
    pub user: String,
    pub root: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Workflow {
    pub id: String,
    pub revision: i64,
    pub definition: Value,
    created_at: String,
    updated_at: String,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Run {
    pub id: String,
    workflow_id: String,
    session_id: String,
    revision: i64,
    pub status: String,
    pub next_step: usize,
    pub steps: Vec<Value>,
    created_at: String,
    pub updated_at: String,
}

pub(super) fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

fn workflow(row: &Row<'_>) -> Result<Workflow> {
    let raw: String = row.get(2)?;
    let definition = serde_json::from_str(&raw)
        .ok()
        .and_then(|v| definition::parse(v).ok())
        .ok_or(rusqlite::Error::InvalidQuery)?;
    Ok(Workflow {
        id: row.get(0)?,
        revision: row.get(1)?,
        definition,
        created_at: row.get(3)?,
        updated_at: row.get(4)?,
    })
}

fn progress(raw: &str) -> Result<Vec<Value>> {
    let steps: Vec<Value> = serde_json::from_str(raw).map_err(|_| rusqlite::Error::InvalidQuery)?;
    if steps.iter().any(|s| {
        !definition::shape(s, &["label", "status"])
            || !s["label"].is_string()
            || !s["status"].is_string()
    }) {
        return Err(rusqlite::Error::InvalidQuery);
    }
    Ok(steps)
}

impl Scope {
    pub fn workflows(&self, db: &Connection, id: Option<&str>) -> Result<Vec<Workflow>> {
        db.prepare("SELECT id,revision,definition,created_at,updated_at FROM browser_workflows
            WHERE user_id=?1 AND project_root=?2 AND (?3 IS NULL OR id=?3) ORDER BY updated_at DESC,id DESC LIMIT 50")?
            .query_map(params![self.user,self.root,id],workflow)?.collect()
    }

    pub fn runs(&self, db: &Connection, id: Option<&str>) -> Result<Vec<Run>> {
        db.prepare("SELECT id,workflow_id,session_id,revision,status,next_step,progress,created_at,updated_at FROM browser_workflow_runs
            WHERE user_id=?1 AND project_root=?2 AND (?3 IS NULL OR id=?3) ORDER BY created_at DESC,id DESC LIMIT 50")?
            .query_map(params![self.user,self.root,id],|row| Ok(Run {
                id:row.get(0)?,workflow_id:row.get(1)?,session_id:row.get(2)?,revision:row.get(3)?,status:row.get(4)?,
                next_step:row.get::<_,u16>(5)? as usize,steps:progress(&row.get::<_,String>(6)?)?,created_at:row.get(7)?,updated_at:row.get(8)?,
            }))?.collect()
    }

    pub fn save(
        &self,
        db: &Connection,
        id: Option<&str>,
        revision: Option<i64>,
        def: &Value,
    ) -> Result<Option<Workflow>> {
        let at = now();
        let raw = def.to_string();
        if let Some(id) = id {
            // Single compare-and-swap. Another writer cannot change the reviewed
            // revision between validation and the update.
            db.query_row(
                "UPDATE browser_workflows SET revision=revision+1,definition=?5,updated_at=?6
                WHERE id=?1 AND user_id=?2 AND project_root=?3 AND revision=?4
                RETURNING id,revision,definition,created_at,updated_at",
                params![id, self.user, self.root, revision, raw, at],
                workflow,
            )
            .optional()
        } else {
            db.query_row("INSERT INTO browser_workflows(id,user_id,project_root,revision,definition,created_at,updated_at)
                VALUES(?1,?2,?3,1,?4,?5,?5) RETURNING id,revision,definition,created_at,updated_at",
                params![uuidv7().to_string(),self.user,self.root,raw,at],workflow).map(Some)
        }
    }

    pub fn start(&self, db: &Connection, run: &Run) -> Result<bool> {
        Ok(db.execute("INSERT INTO browser_workflow_runs(id,workflow_id,user_id,project_root,session_id,revision,definition,status,next_step,progress,created_at,updated_at)
            SELECT ?1,id,user_id,project_root,?2,revision,definition,'running',0,?3,?4,?4 FROM browser_workflows
            WHERE id=?5 AND user_id=?6 AND project_root=?7 AND revision=?8",
            params![run.id,run.session_id,json!(run.steps).to_string(),run.created_at,run.workflow_id,self.user,self.root,run.revision])?==1)
    }

    pub fn persist(&self, db: &Connection, run: &Run) -> Result<bool> {
        Ok(db.execute("UPDATE browser_workflow_runs SET status=?1,next_step=?2,progress=?3,updated_at=?4
            WHERE id=?5 AND user_id=?6 AND project_root=?7 AND status IN ('running','waiting_for_user')",
            params![run.status,run.next_step as i64,json!(run.steps).to_string(),run.updated_at,run.id,self.user,self.root])?==1)
    }
}

impl Run {
    pub fn new(workflow: &Workflow, session_id: &str) -> Self {
        let at = now();
        let steps = workflow.definition["steps"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| json!({"label":s["label"],"status":"pending"}))
            .collect();
        Self {
            id: uuidv7().to_string(),
            workflow_id: workflow.id.clone(),
            session_id: session_id.to_string(),
            revision: workflow.revision,
            status: "running".to_owned(),
            next_step: 0,
            steps,
            created_at: at.clone(),
            updated_at: at,
        }
    }
}

/// The process may have exited after an effect but before its acknowledgement.
/// Preserve its cursor and revision and never issue the action again on boot.
pub(crate) fn recover(db: &mut Connection, at: &str) -> Result<()> {
    let tx = db.transaction()?;
    let pending=tx.prepare("SELECT id,progress FROM browser_workflow_runs WHERE status IN ('running','waiting_for_user')")?
        .query_map([],|row|Ok((row.get::<_,String>(0)?,row.get::<_,String>(1)?)))?.collect::<Result<Vec<_>>>()?;
    for (id, raw) in pending {
        let mut steps = progress(&raw)?;
        for step in &mut steps {
            if matches!(
                step["status"].as_str(),
                Some("running" | "waiting_for_user")
            ) {
                step["status"] = json!("interrupted");
            }
        }
        tx.execute("UPDATE browser_workflow_runs SET status='interrupted',progress=?1,updated_at=?2 WHERE id=?3",params![json!(steps).to_string(),at,id])?;
    }
    tx.commit()
}
