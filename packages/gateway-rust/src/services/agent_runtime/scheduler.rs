//! Select a small, indexed deadline window. Avoid sorting the entire overdue
//! backlog by priority. A minute of aging outranks even a fresh handoff.
use crate::db::identifiers::uuidv7;
use rusqlite::{Connection, OptionalExtension, params};
use std::{collections::HashMap, time::Duration};

pub(crate) const BATCH: usize = 16;
const WINDOW: usize = BATCH * 4;
// Covers both bounded decision providers plus admission. A new generation fences
// a late result. An abandoned claim needs no process-local cleanup to be retried.
pub(crate) const LEASE_MS: i64 = 180_000;
pub(crate) const RECONCILE: Duration = Duration::from_secs(5);

/// Deployment gate for autonomous project checks only. The optional JSON
/// array is bound as a parameter before the SQL limit, so an excluded team's
/// backlog cannot hide ready work. An empty selection observes without claims.
#[derive(Clone, Debug, Default)]
pub(crate) struct Rollout {
    rooms: Option<Vec<String>>,
}

impl Rollout {
    pub fn from_env() -> Self {
        Self::parse(std::env::var("JAIT_AGENT_REVIEW_ROOMS").ok().as_deref())
    }

    pub fn parse(raw:Option<&str>)->Self {
        let rooms=raw.map(|v|v.split(',').map(str::trim).filter(|id|!id.is_empty() && *id!="observe").map(str::to_owned).collect());
        Self{rooms}
    }

    pub fn active(&self,room:&str)->bool{
        self.rooms.as_ref().is_none_or(|v|v.iter().any(|id|id==room))
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Ticket {
    pub owner: String,
    pub agent: String,
    pub room: String,
    revision: i64,
    pub token: String,
    pub reason: String,
    pub due: i64,
    pub attempts: u32,
    pub lease: i64,
}

impl Ticket {
    pub fn ready_at(&self) -> i64 {
        self.due.max(self.lease)
    }

    pub fn startup_due(&self, now: i64) -> bool {
        self.lease <= now && (self.due <= now || (self.reason == "review" && self.attempts == 0))
    }

    fn priority(&self, now: i64) -> u8 {
        if self.due <= now.saturating_sub(60_000) {
            return 0;
        }
        match self.reason.as_str() {
            "restart" | "handoff" | "answer" | "dependency" => 1,
            "milestone" | "coordination" | "stall" | "evidence" => 2,
            "follow-up" => 3,
            _ => 4,
        }
    }

    fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            owner: r.get(0)?,
            agent: r.get(1)?,
            token: r.get(2)?,
            reason: r.get(3)?,
            due: r.get(4)?,
            attempts: r.get(5)?,
            lease: r.get(6)?,
            room:r.get(7)?,
            revision:r.get(8)?,
        })
    }
}

/// A profile sweep holds the token it originally saw. A concurrent deadline
/// dispatch cannot make the sweep reassess the replacement generation.
pub(crate) fn for_agent(
    db: &Connection,
    user: &str,
    agent: &str,
) -> rusqlite::Result<Option<Ticket>> {
    db.prepare_cached(
        "SELECT w.user_id,w.agent_id,w.token,w.reason,w.due_ms,w.attempts,w.lease_until_ms,w.room_id,w.goal_revision
         FROM agent_project_reviews w JOIN team_rooms r ON r.id=w.room_id AND r.user_id=w.user_id
         WHERE w.user_id=?1 AND w.agent_id=?2 AND json_valid(r.data)
           AND json_extract(r.data,'$.goal.status')='active'
           AND json_extract(r.data,'$.goal.revision')=w.goal_revision
         ORDER BY max(w.due_ms,w.lease_until_ms) LIMIT 1",
    )?
    .query_row(params![user, agent], Ticket::row)
    .optional()
}

#[cfg(test)]
pub(crate) fn window(db:&Connection,now:i64)->rusqlite::Result<(Vec<Ticket>,Duration)>{
    window_for(db,now,&Rollout::default())
}

pub(crate) fn window_for(db: &Connection, now: i64, rollout:&Rollout) -> rusqlite::Result<(Vec<Ticket>, Duration)> {
    if rollout.rooms.as_ref().is_some_and(Vec::is_empty) {return Ok((Vec::new(),RECONCILE));}
    let rooms=rollout.rooms.as_ref().map(|ids|serde_json::json!(ids).to_string());
    let mut stmt = db.prepare_cached(
        "SELECT w.user_id,w.agent_id,w.token,w.reason,w.due_ms,w.attempts,w.lease_until_ms,w.room_id,w.goal_revision
         FROM agent_project_reviews w INDEXED BY agent_review_ready
         CROSS JOIN persona_agents p ON p.id=w.agent_id AND p.user_id=w.user_id
         CROSS JOIN team_rooms r ON r.id=w.room_id AND r.user_id=w.user_id
         WHERE (?2 IS NULL OR w.room_id IN (SELECT value FROM json_each(?2)))
           AND json_valid(p.data) AND json_valid(r.data)
           AND json_extract(p.data,'$.paused') IS NOT 1
           AND json_extract(r.data,'$.goal.status')='active'
           AND json_extract(r.data,'$.goal.revision')=w.goal_revision
           AND NOT EXISTS(SELECT 1 FROM agent_control WHERE user_id=w.user_id AND halted=1)
         ORDER BY max(w.due_ms,w.lease_until_ms) LIMIT ?1",
    )?;
    let mut ready = Vec::new();
    let mut delay = RECONCILE;
    let mut owners = HashMap::new();
    for row in stmt.query_map(params![WINDOW as i64, rooms], Ticket::row)? {
        let ticket = row?;
        if ticket.ready_at() > now {
            delay = delay.min(Duration::from_millis(
                ticket.ready_at().saturating_sub(now) as u64
            ));
            break;
        }
        ready.push(ticket);
    }
    ready.sort_by_key(|t|(t.priority(now),t.due));
    // Interleave rooms after ranking their tickets. A high-priority item
    // must not lose to its own team's earlier routine deadline.
    let mut ranked=Vec::with_capacity(ready.len());
    for ticket in ready {
        let count=owners.entry((ticket.owner.clone(),ticket.room.clone())).or_insert(0usize);
        ranked.push((*count,ticket));
        *count+=1;
    }
    ranked.sort_by_key(|(rank,_)|*rank);
    Ok((ranked.into_iter().take(BATCH).map(|(_, t)|t).collect(),delay))
}

/// Single-statement compare-and-swap on the writer. Two workers reading the
/// same window cannot own the same decision. Replacement also revokes a lease.
pub(crate) fn claim(
    db: &Connection,
    ticket: &Ticket,
    now: i64,
    startup: bool,
) -> rusqlite::Result<Option<String>> {
    let token = uuidv7().to_string();
    let n = db.execute(
        "UPDATE agent_project_reviews SET token=?4,lease_until_ms=?5
         WHERE user_id=?1 AND agent_id=?2 AND token=?3 AND lease_until_ms<=?6
           AND room_id=?8 AND goal_revision=?9
           AND EXISTS(SELECT 1 FROM team_rooms r WHERE r.user_id=?1 AND r.id=?8
                AND json_extract(r.data,'$.goal.status')='active' AND json_extract(r.data,'$.goal.revision')=?9)
           AND (due_ms<=?6 OR (?7 AND reason='review' AND attempts=0))
           AND EXISTS(SELECT 1 FROM persona_agents p WHERE p.user_id=?1 AND p.id=?2
                      AND json_extract(p.data,'$.paused') IS NOT 1)
           AND NOT EXISTS(SELECT 1 FROM agent_control WHERE user_id=?1 AND halted=1)",
        params![
            ticket.owner,
            ticket.agent,
            ticket.token,
            token,
            now.saturating_add(LEASE_MS),
            now,
            startup,
            ticket.room,
            ticket.revision
        ],
    )?;
    Ok((n == 1).then_some(token))
}
