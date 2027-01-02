//! Owner-facing status is a projection of current assignments and timers.
//! Keep decision inputs, worktree paths, private results and tokens out of it.
use super::*;
use crate::{runtime::team_chat_mount::with_service,services::team_chat::{team_goal_milestones,team_root}};

fn description(reason:&str)->&'static str {
    match reason {
        "answer"=>"A teammate answered a request.",
        "dependency"=>"A prerequisite changed.",
        "stall"=>"A report needs help moving work forward.",
        "delivery"|"handoff"=>"A team assignment needs review.",
        "coordination"=>"A manager requested a progress check.",
        "milestone"=>"The milestone changed.",
        "restart"=>"Check progress saved before the restart.",
        "follow-up"=>"Waiting for a scheduled follow-up.",
        _=>"Check progress on the active goal.",
    }
}

/// Read the roster and goals once for a list response. No network reads, model
/// requests or writes. A caller inspecting one profile gets only its projection.
pub(crate) fn review_states(db:&Connection,user:&str,only:Option<&str>)->rusqlite::Result<HashMap<String,Value>> {
    let now=default_clock()();
    let control=AgentControlService::new(db,&String::new).is_halted(user)?;
    let rollout=scheduler::Rollout::from_env();
    let (people,rooms)=with_service(db,|s|(s.agents(user),s.list(user)))?;
    let mut plans=HashMap::new();
    for room in rooms {
        if room.member_ids.is_some() || room.project_id.is_none() || room.project_path.is_none() {continue;}
        let Some(goal)=room.goal.filter(|g|g["status"]=="active") else {continue};
        let Some(rev)=goal["revision"].as_u64() else {continue};
        let items=team_goal_milestones(&goal,&room.root_agent_id);
        plans.insert(room.root_agent_id,(room.id,rev,items));
    }
    let mut views=HashMap::new();
    let mut source_gaps=db.prepare_cached(
        "SELECT DISTINCT s.agent_id FROM agent_subscriptions s JOIN agent_source_cursors c
         ON c.user_id=s.user_id AND c.source=s.source AND c.resource=s.resource
         WHERE s.user_id=?1 AND s.paused=0 AND c.gap IS NOT NULL AND (?2 IS NULL OR s.agent_id=?2)")?;
    for row in source_gaps.query_map(params![user,only],|r|r.get::<_,String>(0))? {
        views.insert(row?,json!({"syncGap":true}));
    }
    for p in people.iter().filter(|p|only.is_none_or(|id|id==p.id)) {
        let Ok(root)=team_root(&p.id,&people) else {continue};
        let Some((room,rev,items))=plans.get(&root) else {continue};
        let personal:Vec<_>=items.iter().filter(|m|reviews::actionable_owner(m)==Some(p.id.as_str())).collect();
        let reports:Vec<_>=items.iter().filter(|m|coordination::oversees(&p.id,m,&people)).collect();
        let review=scheduler::for_agent(db,user,&p.id)?.filter(|t|t.room==*room);
        let stopped=coordination::stopped(db,user,&p.id,room,*rev)?;
        if personal.is_empty() && reports.is_empty() && review.is_none() && !stopped {continue;}
        let view=views.entry(p.id.clone()).or_insert_with(||json!({}));
        let primary=personal.iter().find(|m|m["status"]=="blocked").or_else(||personal.first());
        if let Some(item)=primary {
            view["responsibility"]=json!(evidence_excerpt(item["title"].as_str().unwrap_or_default(),220));
            view["additional"]=json!(personal.len()-1);
            if let Some(reason)=item["blockedReason"].as_str().filter(|v|!v.is_empty()) {
                view["blockedReason"]=json!(evidence_excerpt(reason,180));
            }
            view["waitingFor"]=json!(item["dependsOn"].as_array().into_iter().flatten()
                .filter_map(|index|items.get(usize::try_from(index.as_u64()?).ok()?))
                .filter(|m|m["status"]!="met")
                .filter_map(|m|m["title"].as_str().map(|title|evidence_excerpt(title,120))).take(3).collect::<Vec<_>>());
        }
        if !reports.is_empty() {
            view["delegated"]=json!(reports.iter().filter(|m|m["status"]!="met").count());
            view["blockedReports"]=json!(reports.iter().filter(|m|m["status"]=="blocked").count());
        }
        if let Some(manager)=p.reports_to_id.as_ref().and_then(|id|people.iter().find(|m|m.id==*id)) {
            view["manager"]=json!(evidence_excerpt(&manager.name,100));
        }
        if let Some(met)=items.iter().filter(|m|m["status"]=="met" && m["evidence"].as_array().is_some_and(|v|!v.is_empty())
                && (m["ownerId"]==p.id || coordination::oversees(&p.id,m,&people)))
            .max_by_key(|m|m["updatedAt"].as_str()) {
            view["lastVerified"]=json!(evidence_excerpt(met["title"].as_str().unwrap_or_default(),160));
        }
        let (state,reason)=if stopped {
            ("stopped","You stopped this project check.")
        } else if control || p.paused {
            ("paused",if control {"All agents are halted."}else{"Scheduled work is paused."})
        } else if !rollout.active(room) {
            ("observing","Automatic project reviews are in observation mode.")
        } else if let Some(ticket)=review {
            if ticket.lease>now {
                ("checking","Reviewing the current assignment.")
            } else {
                view["nextReviewAt"]=json!(ticket.due);
                if ticket.attempts>0 {
                    ("retrying","The last review failed. A retry is scheduled.")
                } else if ticket.due<=now {
                    ("due",description(&ticket.reason))
                } else if ticket.reason=="follow-up" || view.get("blockedReason").is_some() {
                    ("waiting",description(&ticket.reason))
                } else {
                    ("scheduled",description(&ticket.reason))
                }
            }
        } else {
            ("assigned","No project review is scheduled yet.")
        };
        view["state"]=json!(state);
        view["reason"]=json!(reason);
    }
    Ok(views)
}
