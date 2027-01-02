//! Durable, room-scoped inputs to a decision. A signal never carries a tool
//! grant. Rebuild the reporting line and the work from the current room.
use super::*;
use crate::{
    runtime::team_chat_mount::with_service,
    services::team_chat::{PersonaAgentProfile, is_manager_above, team_reporting_chain},
};
use rusqlite::Result;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

pub(super) fn manager(agent: &str, members: &[PersonaAgentProfile]) -> Option<String> {
    team_reporting_chain(agent, members)
        .into_iter()
        .rev()
        .skip(1)
        .find(|p| !p.paused && !p.provider_id.is_empty() && p.provider_id != "auto")
        .map(|p| p.id)
}

pub(super) fn oversees(agent: &str, item: &Value, members: &[PersonaAgentProfile]) -> bool {
    item["ownerId"]
        .as_str()
        .is_some_and(|worker| is_manager_above(agent, worker, members))
}

pub(super) fn members(db: &Connection, user: &str, room: &str) -> Result<Vec<PersonaAgentProfile>> {
    with_service(db, |service| {
        service.room_members(user, room).unwrap_or_default()
    })
}

pub(super) fn stopped(
    db: &Connection,
    user: &str,
    agent: &str,
    room: &str,
    revision: u64,
) -> Result<bool> {
    db.prepare_cached(
        "SELECT 1 FROM agent_goal_signals
        WHERE user_id=?1 AND room_id=?2 AND goal_revision=?3 AND agent_id=?4 AND kind='stop'",
    )?
    .exists(params![user, room, reviews::sql_revision(revision)?, agent])
}

/// Called in the same savepoint as an explicit stop. Recovery after a crash
/// uses a different path. Do not stop a replacement goal or another agent.
pub(crate) fn stop_check(db: &Connection, user: &str, thread: &str, now: &str) -> Result<()> {
    let inserted = db.execute(
        "INSERT OR REPLACE INTO agent_goal_signals
          (user_id,room_id,goal_revision,agent_id,kind,source,version,created_ms)
         SELECT t.user_id,r.id,json_extract(r.data,'$.goal.revision'),t.persona_agent_id,'stop','check',t.id,?3
         FROM agent_threads t
         JOIN session_state b ON b.session_id=t.id AND b.key=?4
         JOIN team_rooms r ON r.user_id=t.user_id AND r.id=json_extract(b.value,'$[4][0]')
         JOIN persona_agents p ON p.user_id=t.user_id AND p.id=t.persona_agent_id
         WHERE t.id=?1 AND t.user_id=?2 AND t.kind='delivery' AND t.status='interrupted'
           AND json_valid(b.value) AND json_extract(b.value,'$[0]')=p.id
           AND json_extract(r.data,'$.projectId')=json_extract(b.value,'$[1]')
           AND json_extract(r.data,'$.goal.status')='active'
           AND json_extract(r.data,'$.goal.revision')=json_extract(b.value,'$[4][1]')
           AND EXISTS(SELECT 1 FROM session_state c WHERE c.session_id=t.id AND c.key=?5)",
        params![thread,user,parse_iso(now).unwrap_or_default(),project::BINDING,PERSONA_SELF_CHECK_SCOPE])?;
    if inserted != 0 {
        db.execute("DELETE FROM agent_project_reviews AS w WHERE user_id=?1 AND EXISTS(
            SELECT 1 FROM agent_goal_signals s WHERE s.user_id=w.user_id AND s.agent_id=w.agent_id
            AND s.room_id=w.room_id AND s.goal_revision=w.goal_revision AND s.kind='stop' AND s.version=?2)",
            params![user,thread])?;
    }
    Ok(())
}

pub(super) struct Goal<'a> {
    pub db: &'a Connection,
    pub user: &'a str,
    pub room: &'a str,
    pub revision: u64,
    pub now: i64,
}

impl Goal<'_> {
    /// The primary key is the causal relationship, not a notification id.
    /// Identical evidence cannot revoke an in-flight lease or cause ping-pong.
    pub fn signal(
        &self,
        agent: &str,
        kind: &str,
        source: &str,
        version: &str,
        message: Option<&str>,
    ) -> Result<bool> {
        let changed = self.db.prepare_cached(
            "INSERT INTO agent_goal_signals(user_id,room_id,goal_revision,agent_id,kind,source,version,message_id,created_ms)
             SELECT p.user_id,r.id,?3,p.id,?5,?6,?7,?8,?9 FROM persona_agents p
             JOIN team_rooms r ON r.user_id=p.user_id AND r.id=?2
             WHERE p.user_id=?1 AND p.id=?4 AND json_extract(p.data,'$.paused') IS NOT 1
               AND json_extract(r.data,'$.goal.status')='active'
               AND json_extract(r.data,'$.goal.revision')=?3 AND json_extract(r.data,'$.memberIds') IS NULL
               AND json_extract(r.data,'$.projectId') IS NOT NULL AND json_extract(r.data,'$.projectPath') IS NOT NULL
               AND NOT EXISTS (SELECT 1 FROM agent_control WHERE user_id=?1 AND halted=1)
               AND NOT EXISTS (SELECT 1 FROM agent_goal_signals WHERE user_id=?1 AND room_id=?2
                   AND goal_revision=?3 AND agent_id=?4 AND kind='stop')
             ON CONFLICT(user_id,room_id,goal_revision,agent_id,kind,source) DO UPDATE SET
               version=excluded.version,message_id=excluded.message_id,created_ms=excluded.created_ms
               WHERE version<>excluded.version")?.execute(
            params![self.user,self.room,reviews::sql_revision(self.revision)?,agent,kind,source,version,message,self.now])?;
        if changed == 0 {
            return Ok(false);
        }
        // Never undo provider backoff. Only a genuinely changed dependency or
        // a real answer may interrupt an explicit follow-up.
        let protected = self.db.prepare_cached(
            "SELECT 1 FROM agent_project_reviews WHERE user_id=?1 AND room_id=?2 AND goal_revision=?3 AND agent_id=?4
               AND due_ms>?5 AND (attempts>0 OR (reason='follow-up' AND ?6 NOT IN ('answer','dependency')))")?
            .exists(params![self.user,self.room,reviews::sql_revision(self.revision)?,agent,self.now,kind])?;
        if !protected {
            reviews::replace(
                self.db,
                self.user,
                agent,
                self.room,
                self.revision,
                kind,
                self.now,
            )?;
        }
        Ok(!protected)
    }
}

/// Both explicit team.chat replies and synthesized task results pass through
/// delivery settlement. Match the precise request, respondent, thread, owner
/// and goal anchor. Ordinary discussion and automatic reviews are not requests.
pub(crate) fn answer_received(db: &Connection, user: &str, delivery: &str) -> Result<bool> {
    let Some((room,rev,requester,responder,request,answer))=db.query_row(
        "SELECT r.id,json_extract(r.data,'$.goal.revision'),json_extract(q.data,'$.sender.id'),d.agent_id,q.id,a.id
         FROM team_room_deliveries d
         JOIN team_rooms r ON r.id=d.room_id AND r.user_id=?1
         JOIN agent_threads t ON t.id=d.session_id AND t.user_id=r.user_id AND t.persona_agent_id=d.agent_id AND t.kind='delivery'
         JOIN team_room_messages q ON q.id=d.message_id AND q.room_id=r.id
         JOIN team_room_messages a ON a.room_id=r.id AND a.rowid>q.rowid
         WHERE d.id=?2 AND d.status='completed' AND t.status='completed'
           AND json_valid(r.data) AND json_valid(q.data) AND json_valid(a.data)
           AND json_extract(r.data,'$.goal.status')='active' AND json_type(r.data,'$.goal.revision')='integer'
           AND json_extract(r.data,'$.memberIds') IS NULL AND json_extract(r.data,'$.projectId') IS NOT NULL
           AND (coalesce(json_extract(r.data,'$.goal.verificationAfterId'),'')='' OR q.rowid>(
                 SELECT rowid FROM team_room_messages WHERE room_id=r.id AND id=json_extract(r.data,'$.goal.verificationAfterId')))
           AND json_extract(q.data,'$.id')=q.id AND json_extract(q.data,'$.roomId')=r.id
           AND json_extract(q.data,'$.sender.kind')='agent' AND json_extract(q.data,'$.sender.id')<>d.agent_id
           AND json_extract(q.data,'$.kind') IN ('question','review') AND json_extract(q.data,'$.coordinationEvent') IS NULL
           AND json_type(q.data,'$.recipientIds')='array'
           AND d.agent_id IN (SELECT value FROM json_each(q.data,'$.recipientIds'))
           AND json_extract(a.data,'$.id')=a.id AND json_extract(a.data,'$.roomId')=r.id
           AND json_extract(a.data,'$.sender.kind')='agent' AND json_extract(a.data,'$.sender.id')=d.agent_id
           AND json_extract(a.data,'$.sender.sourceSessionId')=d.session_id
           AND json_extract(a.data,'$.parentMessageId')=q.id
           AND json_extract(a.data,'$.kind') IN ('result','verification','blocked')
           AND json_extract(a.data,'$.targetSessionId') IS NULL
         ORDER BY a.rowid DESC LIMIT 1",
        params![user,delivery],|r|Ok((r.get::<_,String>(0)?,r.get::<_,i64>(1)?,r.get::<_,String>(2)?,
            r.get::<_,String>(3)?,r.get::<_,String>(4)?,r.get::<_,String>(5)?))).optional()? else {return Ok(false)};
    let Ok(rev)=u64::try_from(rev) else {return Ok(false)};
    if !scheduler::Rollout::from_env().active(&room) {return Ok(false)}
    let members = members(db, user, &room)?;
    if ![&requester, &responder].iter().all(|id| {
        members
            .iter()
            .any(|m| m.id.as_str() == id.as_str() && !m.paused)
    }) {
        return Ok(false);
    }
    let Some(profile) = crate::services::persona_profiles::select(db, &requester, user)? else {
        return Ok(false);
    };
    if !project::project_check(db, user, &requester, &profile)?
        .is_some_and(|p| p.scope() == Some((room.as_str(), rev)))
    {
        return Ok(false);
    }
    let goal = Goal {
        db,
        user,
        room: &room,
        revision: rev,
        now: default_clock()(),
    };
    goal.signal(&requester, "answer", &request, &answer, Some(&answer))?;
    Ok(true)
}

/// Read back only bounded, still-current team evidence. Never copy a private
/// thread result, permission record or an unrelated room message.
pub(super) fn evidence(
    db: &Connection,
    user: &str,
    agent: &str,
    room: &str,
    revision: u64,
    members: &[PersonaAgentProfile],
) -> Result<Vec<Value>> {
    let mut query=db.prepare_cached(
        "SELECT s.kind,s.source,s.created_ms,json_extract(m.data,'$.sender.id'),
            json_extract(m.data,'$.content'),json_extract(q.data,'$.content')
         FROM agent_goal_signals s
         LEFT JOIN team_room_messages m ON m.id=s.message_id AND m.room_id=s.room_id AND json_valid(m.data)
         LEFT JOIN team_room_messages q ON q.id=s.source AND q.room_id=s.room_id AND s.kind='answer' AND json_valid(q.data)
         WHERE s.user_id=?1 AND s.room_id=?2 AND s.goal_revision=?3 AND s.agent_id=?4
           AND s.kind<>'stop' ORDER BY s.created_ms DESC,s.rowid DESC LIMIT 6")?;
    let mut rows = query.query(params![user, room, reviews::sql_revision(revision)?, agent])?;
    let mut signals = Vec::new();
    while let Some(row) = rows.next()? {
        let kind: String = row.get(0)?;
        let source: String = row.get(1)?;
        let mut item = json!({"kind":kind,"at":row.get::<_,i64>(2)?});
        match kind.as_str() {
            "answer" => {
                let Some(sender) = row.get::<_, Option<String>>(3)? else {
                    continue;
                };
                if !members.iter().any(|m| m.id == sender && !m.paused) {
                    continue;
                }
                let (Some(answer), Some(question)) = (
                    row.get::<_, Option<String>>(4)?,
                    row.get::<_, Option<String>>(5)?,
                ) else {
                    continue;
                };
                item["from"] = json!(sender);
                item["question"] = json!(evidence_excerpt(&question, 180));
                item["answer"] = json!(evidence_excerpt(&answer, 420));
            }
            "stall" if is_manager_above(agent, &source, members) => item["report"] = json!(source),
            "coordination" if is_manager_above(&source, agent, members) => {
                item["manager"] = json!(source)
            }
            "dependency" => item["criterion"] = json!(source),
            _ => continue,
        }
        signals.push(item);
    }
    Ok(signals)
}

/// Use meaningful progress, not review timestamps or the review id, as the
/// generation. A fresh note or a changed blocker can warrant a new review.
pub(super) fn version(items: &[&Value]) -> String {
    let state: Vec<_> = items
        .iter()
        .map(|m| {
            json!([
                m["criterion"],
                m["ownerId"],
                m["status"],
                m["blockedReason"],
                m["evidence"],
                m["latestEvidence"]
            ])
        })
        .collect();
    format!("{:x}", Sha256::digest(json!(state).to_string().as_bytes()))
}

pub(super) fn has_open(project: &ProjectCheck) -> bool {
    project.evidence["ownOpenMilestones"]
        .as_array()
        .is_some_and(|items| !items.is_empty())
        || project.evidence["delegatedMilestones"]
            .as_array()
            .is_some_and(|items| !items.is_empty())
}

pub(super) fn escalate(db: &Connection, snapshot: &SelfCheckSnapshot, now: i64) -> Result<bool> {
    let Some(project) = &snapshot.project else {
        return Ok(false);
    };
    let Some((room, revision)) = project.scope() else {
        return Ok(false);
    };
    let Some(lead) = project.evidence["managerId"].as_str() else {
        return Ok(false);
    };
    let mut unresolved: Vec<&Value> = project.evidence["ownOpenMilestones"]
        .as_array()
        .into_iter()
        .flatten()
        .collect();
    if project.evidence["teamSignals"]
        .as_array()
        .is_some_and(|events| events.iter().any(|s| s["kind"] == "stall"))
    {
        unresolved.extend(
            project.evidence["delegatedMilestones"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|m| m["status"] != "met"),
        );
    }
    if unresolved.is_empty() {
        return Ok(false);
    }
    let goal = Goal {
        db,
        user: &snapshot.user_id,
        room,
        revision,
        now,
    };
    goal.signal(
        lead,
        "stall",
        &snapshot.agent_id,
        &version(&unresolved),
        None,
    )
}

/// Managers with no personal milestone have a bounded action: recheck the
/// existing coordinator grant, or ask the nearest eligible owners to review
/// their own work. They never inherit a report's workspace or tools.
pub(super) fn coordinate(db: &Connection, snapshot: &SelfCheckSnapshot, now: i64) -> Result<bool> {
    let Some(project) = &snapshot.project else {
        return Ok(false);
    };
    let Some((room, revision)) = project.scope() else {
        return Ok(false);
    };
    let user = &snapshot.user_id;
    let agent = &snapshot.agent_id;
    let goal = Goal {
        db,
        user,
        room,
        revision,
        now,
    };
    if project.evidence["coordinator"] == true {
        crate::routes::chat::team_execution::coordination::queue_goal_follow_up(db, user, room)?;
        if db.prepare_cached("SELECT 1 FROM team_room_deliveries WHERE room_id=?1 AND agent_id=?2 AND status IN ('queued','running')")?
            .exists(params![room,agent])? {return Ok(true);}
    }
    let members = members(db, user, room)?;
    let Some(items) = project.evidence["delegatedMilestones"].as_array() else {
        return Ok(false);
    };
    let targets: BTreeSet<_> = items
        .iter()
        .filter(|m| matches!(m["status"].as_str(), Some("pending" | "active")))
        .filter_map(|m| m["ownerId"].as_str())
        .filter(|id| manager(id, &members).as_ref() == Some(agent))
        .collect();
    let mut requested = false;
    for target in targets {
        if db.prepare_cached("SELECT 1 FROM agent_threads t WHERE t.user_id=?1 AND t.persona_agent_id=?2 AND
            (t.status IN ('running','blocked') OR EXISTS(SELECT 1 FROM thread_recovery q WHERE q.thread_id=t.id) OR
             EXISTS(SELECT 1 FROM team_room_deliveries d WHERE d.session_id=t.id AND d.status IN ('queued','running')))")?
            .exists(params![user,target])? {continue;}
        let work: Vec<_> = items.iter().filter(|m| m["ownerId"] == target).collect();
        requested |= goal.signal(target, "coordination", agent, &version(&work), None)?;
    }
    Ok(requested)
}
