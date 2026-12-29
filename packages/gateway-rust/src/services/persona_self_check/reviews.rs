//! A pending review only schedules a decision. It never grants a task, tools or a workspace.
use super::*;
use crate::services::team_chat::{TeamRoom, team_goal_milestones};

const MINUTE: i64 = 60_000;
pub(super) const TICK_MS: u64 = 5_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Review {
    pub room: String,
    pub revision: u64,
    pub token: String,
    pub reason: String,
    pub due: i64,
    pub attempts: u32,
}

impl ProjectCheck {
    pub(super) fn scope(&self) -> Option<(&str, u64)> {
        Some((
            self.evidence["roomId"].as_str()?,
            self.evidence["teamGoal"]["revision"].as_u64()?,
        ))
    }
}

// SQLite stores integers as signed 64-bit values. Never wrap a goal revision.
fn sql_revision(revision: u64) -> rusqlite::Result<i64> {
    i64::try_from(revision).map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))
}

impl Review {
    pub(super) fn read(
        db: &Connection,
        snapshot: &SelfCheckSnapshot,
    ) -> rusqlite::Result<Option<Self>> {
        let Some((room, rev)) = snapshot.project.as_ref().and_then(ProjectCheck::scope) else {
            return Ok(None);
        };
        db.query_row(
            "SELECT room_id,token,reason,due_ms,attempts FROM agent_project_reviews
            WHERE user_id=?1 AND agent_id=?2 AND room_id=?3 AND goal_revision=?4",
            params![
                snapshot.user_id,
                snapshot.agent_id,
                room,
                sql_revision(rev)?
            ],
            |r| {
                Ok(Self {
                    room: r.get(0)?,
                    revision: rev,
                    token: r.get(1)?,
                    reason: r.get(2)?,
                    due: r.get(3)?,
                    attempts: r.get(4)?,
                })
            },
        )
        .optional()
    }
}

// One row per owner, agent and room. Only executable inputs are fixed reason codes
// and times chosen by the gateway. The model cannot select an identity or a scope.
fn replace(
    db: &Connection,
    user: &str,
    agent: &str,
    room: &str,
    revision: u64,
    reason: &str,
    due: i64,
) -> rusqlite::Result<()> {
    db.execute("INSERT INTO agent_project_reviews(user_id,agent_id,room_id,goal_revision,token,reason,due_ms)
        SELECT p.user_id,p.id,r.id,?4,?5,?6,?7 FROM persona_agents p JOIN team_rooms r ON r.user_id=p.user_id
        WHERE p.user_id=?1 AND p.id=?2 AND r.id=?3
          AND json_extract(p.data,'$.paused') IS NOT 1
          AND json_extract(r.data,'$.goal.status')='active'
          AND json_extract(r.data,'$.goal.revision')=?4
          AND json_extract(r.data,'$.memberIds') IS NULL
          AND json_extract(r.data,'$.projectId') IS NOT NULL
          AND NOT EXISTS(SELECT 1 FROM agent_control WHERE user_id=?1 AND halted=1)
        ON CONFLICT(user_id,agent_id,room_id) DO UPDATE SET
          token=excluded.token, goal_revision=excluded.goal_revision, reason=excluded.reason,
          due_ms=excluded.due_ms, attempts=0",
        params![user,agent,room,sql_revision(revision)?,uuidv7().to_string(),reason,due])?;
    Ok(())
}

/// Called in the same transaction that relinquishes normal thread recovery.
/// Only the newest check of an active, owned milestone can advance its routine
/// timer. A handoff, explicit wait or already deferred event keeps its token.
pub(super) fn queue_restart(
    db: &Connection,
    owner: &str,
    agent: &str,
    thread: &str,
    now: i64,
) -> rusqlite::Result<()> {
    let Some(profile) = crate::services::persona_profiles::select(db, agent, owner)? else {
        return Ok(());
    };
    let Some(project) = project::project_check(db, owner, agent, &profile)? else {
        return Ok(());
    };
    let Some((room, revision)) = project.scope() else {
        return Ok(());
    };
    if project.interrupted_thread.as_deref() != Some(thread) {
        return Ok(());
    }
    let protected: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM agent_project_reviews
         WHERE user_id=?1 AND agent_id=?2 AND room_id=?3
           AND (goal_revision<>?4 OR reason<>'review' OR attempts<>0))",
        params![owner, agent, room, sql_revision(revision)?],
        |r| r.get(0),
    )?;
    if !protected {
        replace(db, owner, agent, room, revision, "restart", now)?;
    }
    Ok(())
}

pub(crate) fn queue_project_review(
    db: &Connection,
    user: &str,
    agent: &str,
    room: &str,
    revision: u64,
    reason: &str,
) -> rusqlite::Result<()> {
    replace(
        db,
        user,
        agent,
        room,
        revision,
        reason,
        (default_clock())().saturating_add(2_000),
    )
}

pub(super) fn actionable_owner(item: &Value) -> Option<&str> {
    if matches!(item["status"].as_str(), Some("pending" | "active"))
        && item["blockedReason"]
            .as_str()
            .is_none_or(|s| s.trim().is_empty())
    {
        item["ownerId"].as_str()
    } else {
        None
    }
}

/// Called inside the same transaction that writes the room. Ignore note-only
/// changes, including an agent recording its own evidence on an existing task.
pub(crate) fn milestones_changed(
    db: &Connection,
    user: &str,
    previous: &TeamRoom,
    room: &TeamRoom,
) -> rusqlite::Result<()> {
    let old = previous.goal.as_ref().unwrap_or(&Value::Null);
    let goal = room.goal.as_ref().unwrap_or(&Value::Null);
    let same = old["revision"] == goal["revision"]
        && old["status"] == goal["status"]
        && previous.project_id == room.project_id
        && previous.project_path == room.project_path
        && previous.root_agent_id == room.root_agent_id
        && previous.member_ids == room.member_ids;
    if !same {
        db.execute(
            "DELETE FROM agent_project_reviews WHERE user_id=?1 AND room_id=?2",
            params![user, room.id],
        )?;
    }
    let Some(rev) = goal["revision"].as_u64() else {
        return Ok(());
    };
    if room.member_ids.is_some()
        || room.project_id.is_none()
        || room.project_path.is_none()
        || goal["status"] != "active"
    {
        return Ok(());
    }
    let old_items = team_goal_milestones(old, &previous.root_agent_id);
    let items = team_goal_milestones(goal, &room.root_agent_id);
    if same {
        // A reminder for a former owner must not keep retrying every minute.
        // Another open milestone still needs the agent's room-level timer.
        let previous_owners: std::collections::BTreeSet<_> =
            old_items.iter().filter_map(actionable_owner).collect();
        let owners: std::collections::BTreeSet<_> =
            items.iter().filter_map(actionable_owner).collect();
        for &former in previous_owners.difference(&owners) {
            db.execute(
                "DELETE FROM agent_project_reviews
                 WHERE user_id=?1 AND room_id=?2 AND agent_id=?3 AND goal_revision=?4",
                params![user, room.id, former, sql_revision(rev)?],
            )?;
        }
    }
    let mut recipients = std::collections::BTreeSet::new();
    for (i, item) in items.iter().enumerate() {
        let Some(agent) = item["ownerId"].as_str() else {
            continue;
        };
        if same
            && old_items.get(i).is_some_and(|prev| {
                prev["ownerId"] == item["ownerId"]
                    && prev["status"] == item["status"]
                    && prev["blockedReason"] == item["blockedReason"]
            })
        {
            continue;
        }
        if actionable_owner(item).is_some() {
            recipients.insert(agent.to_owned());
        } else if agent != room.root_agent_id
            && matches!(item["status"].as_str(), Some("met" | "blocked"))
        {
            recipients.insert(room.root_agent_id.clone());
        }
    }
    for agent in recipients {
        queue_project_review(db, user, &agent, &room.id, rev, "milestone")?;
    }
    Ok(())
}

/// Write the next review only after checking the exact snapshot and token under
/// the write lock. A later event must survive a slow decision or failed launch.
pub(super) fn finish(
    db: &Connection,
    snapshot: &SelfCheckSnapshot,
    now: i64,
    choice: SelfCheckChoice,
) -> rusqlite::Result<()> {
    let Some(project) = &snapshot.project else {
        return Ok(());
    };
    let Some((room, revision)) = project.scope() else {
        return Ok(());
    };
    let (reason, minutes) = match choice {
        SelfCheckChoice::Wait15 => ("follow-up", 15),
        SelfCheckChoice::WaitHour => ("follow-up", 60),
        SelfCheckChoice::WaitDay => ("follow-up", 1440),
        SelfCheckChoice::Idle
            if project.evidence["adaptiveRules"]
                .as_str()
                .is_none_or(str::is_empty) =>
        {
            ("review", 360)
        }
        _ => ("review", 30),
    };
    replace(
        db,
        &snapshot.user_id,
        &snapshot.agent_id,
        room,
        revision,
        reason,
        now.saturating_add(minutes * MINUTE),
    )
}

fn defer(
    db: &Connection,
    user: &str,
    agent: &str,
    token: &str,
    failed: bool,
    now: i64,
) -> rusqlite::Result<()> {
    // A busy agent keeps its place. Decision failures back off, then return
    // to ordinary reconciliation. Never consume a newer signal.
    db.execute(
        "UPDATE agent_project_reviews SET
        due_ms=?4 + CASE WHEN NOT ?5 THEN 60000 WHEN attempts=0 THEN 120000
            WHEN attempts=1 THEN 600000 ELSE 1800000 END,
        reason=CASE WHEN ?5 AND attempts>=2 THEN 'review' ELSE reason END,
        attempts=CASE WHEN ?5 THEN min(attempts+1,3) ELSE attempts END
        WHERE user_id=?1 AND agent_id=?2 AND token=?3 AND due_ms<=?4",
        params![user, agent, token, now, failed],
    )?;
    Ok(())
}

impl PersonaSelfCheck {
    pub(crate) async fn drain_reviews(&self) {
        let now = (self.clock)();
        let pending = self
            .db
            .run(move |db| {
                let mut rows = db.prepare(
                    "SELECT w.user_id,w.agent_id,w.token FROM agent_project_reviews w
                JOIN persona_agents p ON p.id=w.agent_id AND p.user_id=w.user_id
                JOIN team_rooms r ON r.id=w.room_id AND r.user_id=w.user_id
                WHERE w.due_ms<=?1 AND w.reason!='review'
                  AND json_extract(p.data,'$.paused') IS NOT 1
                  AND json_extract(r.data,'$.goal.status')='active'
                  AND json_extract(r.data,'$.goal.revision')=w.goal_revision
                  AND NOT EXISTS(SELECT 1 FROM agent_control WHERE user_id=w.user_id AND halted=1)
                ORDER BY w.due_ms LIMIT 16",
                )?;
                Ok(rows
                    .query_map([now], |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, String>(2)?,
                        ))
                    })?
                    .collect::<rusqlite::Result<Vec<_>>>()?)
            })
            .await;
        let Ok(rows) = pending else {
            eprintln!("Project review queue unavailable");
            return;
        };
        for (user, agent, token) in rows {
            if self.closed.load(Ordering::SeqCst) {
                break;
            }
            let Some(guard) = self.reserve(&user, &agent) else {
                continue;
            };
            let result = self
                .assess(
                    &user,
                    &agent,
                    guard.cancel.clone(),
                    CheckTrigger::ProjectReview(&token),
                )
                .await;
            let failed = result.is_err();
            if failed || result.as_ref().is_ok_and(|v| v["status"] == "skipped") {
                let now = (self.clock)();
                if self
                    .db
                    .run(move |db| Ok(defer(db, &user, &agent, &token, failed, now)?))
                    .await
                    .is_err()
                {
                    eprintln!("Could not defer pending project review");
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::project::tests::fixture;
    use super::*;
    use std::{num::NonZeroU16, sync::atomic::AtomicUsize};
    const NOW: i64 = 1_800_000_000_000;

    fn room(db: &Connection) -> TeamRoom {
        let data: String = db
            .query_row("SELECT data FROM team_rooms WHERE id='room'", [], |r| {
                r.get(0)
            })
            .unwrap();
        serde_json::from_str(&data).unwrap()
    }

    fn ticket(db: &Connection) -> Review {
        let check = build_snapshot(db, "u", "a", NOW, 0).unwrap().unwrap();
        Review::read(db, &check).unwrap().unwrap()
    }

    #[test]
    fn only_assignment_changes_replace_a_pending_review() {
        let db = fixture();
        let current = room(&db);
        let mut previous = current.clone();
        previous.goal.as_mut().unwrap()["milestones"][0]["ownerId"] = json!("lead");
        milestones_changed(&db, "u", &previous, &current).unwrap();
        let first = ticket(&db);
        assert_eq!(first.reason, "milestone");
        let mut edited = current.clone();
        edited.goal.as_mut().unwrap()["milestones"][0]["evidence"] = json!(["one more note"]);
        milestones_changed(&db, "u", &current, &edited).unwrap();
        assert_eq!(ticket(&db), first);
        replace(&db, "other", "a", "room", 2, "handoff", 0).unwrap();
        replace(&db, "u", "a", "room", 1, "handoff", 0).unwrap();
        assert_eq!(ticket(&db), first);
        replace(&db, "u", "a", "room", 2, "handoff", 0).unwrap();
        defer(&db, "u", "a", &first.token, true, NOW).unwrap();
        let latest = ticket(&db);
        assert_ne!(latest.token, first.token);
        assert_eq!(
            (latest.reason.as_str(), latest.due, latest.attempts),
            ("handoff", 0, 0)
        );
        assert_eq!(
            db.query_row("SELECT count(*) FROM agent_project_reviews", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            1
        );
        let mut done = current.clone();
        done.goal.as_mut().unwrap()["status"] = json!("completed");
        milestones_changed(&db, "u", &current, &done).unwrap();
        assert_eq!(
            db.query_row("SELECT count(*) FROM agent_project_reviews", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            0
        );
    }

    #[test]
    fn reassigning_the_last_milestone_moves_the_review_with_the_room_write() {
        use crate::runtime::team_chat_mount::with_service;
        use crate::services::team_chat::{MilestoneUpdate, TeamSender};

        let mut db = fixture();
        replace(&db, "u", "a", "room", 2, "follow-up", NOW).unwrap();
        let original = ticket(&db);
        let tx = db.transaction().unwrap();
        let sender: TeamSender = serde_json::from_value(json!({
            "kind":"user", "id":"u", "name":"Owner"
        }))
        .unwrap();
        let assign = |owner: &str| {
            let input = MilestoneUpdate {
                criterion: Some(0),
                status: Some("active".into()),
                expected_revision: Some(2),
                owner_id: Some(owner.into()),
                ..Default::default()
            };
            with_service(&tx, |service| {
                service.update_milestone("u", "room", &input, &sender)
            })
            .unwrap()
            .unwrap();
        };
        let pending = |agent: &str| {
            tx.query_row(
                "SELECT token,reason FROM agent_project_reviews
                WHERE user_id='u' AND room_id='room' AND agent_id=?1",
                [agent],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
            )
            .optional()
            .unwrap()
        };
        assign("lead");
        assert!(pending("a").is_none());
        let first = pending("lead").unwrap();
        assert_eq!(first.1, "milestone");
        assign("lead");
        assert_eq!(pending("lead").as_ref(), Some(&first));
        assign("a");
        // The lead still owns criterion 1.
        assert_eq!(pending("lead"), Some(first));
        assert_eq!(pending("a").unwrap().1, "milestone");
        tx.rollback().unwrap();
        assert_eq!(ticket(&db), original);
    }

    fn runner(
        db: DatabaseWorker,
        now: i64,
        calls: Arc<AtomicUsize>,
        choice: SelfCheckChoice,
    ) -> PersonaSelfCheck {
        let mut service = PersonaSelfCheck::new(db).with_decider(Arc::new(move |_, state, _| {
            assert!(state.contains("Ship the fix"));
            calls.fetch_add(1, Ordering::SeqCst);
            Box::pin(async move { choice })
        }));
        service.clock = Arc::new(move || now);
        service
    }

    #[tokio::test]
    async fn due_review_survives_runner_recreation_and_coalesces_with_sweep() {
        let db = fixture();
        replace(&db, "u", "a", "room", 2, "milestone", NOW).unwrap();
        db.execute(
            "UPDATE persona_agents SET data=json_set(data,'$.paused',json('true')) WHERE id='lead'",
            [],
        )
        .unwrap();
        let worker = DatabaseWorker::new(db, NonZeroU16::new(4).unwrap()).unwrap();
        let calls = Arc::new(AtomicUsize::new(0));
        let initial = runner(worker.clone(), NOW, calls.clone(), SelfCheckChoice::Wait15);
        initial.drain_reviews().await;
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        drop(initial);
        let early = runner(
            worker.clone(),
            NOW + 14 * MINUTE,
            calls.clone(),
            SelfCheckChoice::Idle,
        );
        early.drain_reviews().await;
        early.sweep().await;
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        worker
            .run(|db| {
                let recent = history(db, "u", "a")?;
                assert_eq!(recent[0]["trigger"], "gateway startup");
                assert_eq!(recent[0]["status"], "waiting");
                assert_eq!(recent[0]["reviewAt"], NOW + 15 * MINUTE);
                Ok(())
            })
            .await
            .unwrap();
        let due = runner(
            worker.clone(),
            NOW + 15 * MINUTE,
            calls.clone(),
            SelfCheckChoice::Idle,
        );
        tokio::join!(due.drain_reviews(), due.sweep());
        due.drain_reviews().await;
        due.sweep().await;
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        worker
            .run(|db| {
                assert_eq!(ticket(db).reason, "review");
                assert_eq!(
                    db.query_row("SELECT count(*) FROM agent_threads", [], |r| r
                        .get::<_, i64>(0))?,
                    1
                );
                Ok(())
            })
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn newer_event_during_decision_survives_old_wait() {
        let db = fixture();
        replace(&db, "u", "a", "room", 2, "milestone", NOW).unwrap();
        let worker = DatabaseWorker::new(db, NonZeroU16::new(4).unwrap()).unwrap();
        let other = worker.clone();
        let mut service =
            PersonaSelfCheck::new(worker.clone()).with_decider(Arc::new(move |_, _, _| {
                let other = other.clone();
                Box::pin(async move {
                    other
                        .run(|db| Ok(replace(db, "u", "a", "room", 2, "handoff", NOW)?))
                        .await
                        .unwrap();
                    SelfCheckChoice::WaitDay
                })
            }));
        service.clock = Arc::new(|| NOW);
        service.drain_reviews().await;
        let next = worker.run(|db| Ok(ticket(db))).await.unwrap();
        assert_eq!(next.reason, "handoff");
        assert_eq!(next.due, NOW);
    }

    #[test]
    fn decision_backoff_preserves_busy_work_and_bounds_retries() {
        let db = fixture();
        replace(&db, "u", "a", "room", 2, "milestone", NOW).unwrap();
        let id = ticket(&db).token;
        defer(&db, "u", "a", &id, false, NOW).unwrap();
        assert_eq!(ticket(&db).attempts, 0);
        for n in 1..=3 {
            let when = ticket(&db).due;
            defer(&db, "u", "a", &id, true, when).unwrap();
            assert!(ticket(&db).due > when);
            assert_eq!(ticket(&db).attempts, n);
        }
        assert_eq!(ticket(&db).reason, "review");
    }
}
