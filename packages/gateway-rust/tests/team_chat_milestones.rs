//! Milestone updates mirrored from `packages/gateway/src/services/team-chat.ts`.
//!
//! Each case pins one reference rule: who may assign, who may report, who may
//! mark a criterion met, the evidence/blocker requirements and the revision
//! guard that stops a stale client from overwriting newer progress.

use jait_gateway::services::team_chat::{
    AgentDirectory, CreateRoomInput, InMemoryDirectory, InMemoryTeamChatStore, MilestoneUpdate,
    NewThread, PersonaAgentProfile, SessionLookup, SessionRef, TeamChatError, TeamChatService,
    TeamChatStore, TeamDelivery, TeamRoom, TeamSender, ThreadRef, ThreadWriter,
};
use serde_json::Value;

struct NoSessions;

impl SessionLookup for NoSessions {
    fn get_by_id(&self, _user_id: &str, _session_id: &str) -> Option<SessionRef> {
        None
    }
}

struct Directory {
    agents: Vec<PersonaAgentProfile>,
}

impl AgentDirectory for Directory {
    fn list_persona_agents(&self, _user_id: &str) -> Vec<PersonaAgentProfile> {
        self.agents.clone()
    }

    fn thread_by_id(&self, _thread_id: &str) -> Option<ThreadRef> {
        None
    }
}

struct NoThreads;

impl ThreadWriter for NoThreads {
    fn create(&mut self, thread: NewThread) -> ThreadRef {
        ThreadRef {
            id: format!("thread-{}", thread.persona_agent_id),
            status: "running".to_string(),
        }
    }

    fn mark_error(&mut self, _thread_id: &str, _message: &str) {}
}

fn agent(id: &str, name: &str, reports_to: Option<&str>) -> PersonaAgentProfile {
    PersonaAgentProfile {
        id: id.to_string(),
        name: name.to_string(),
        role: None,
        skill_ids: Vec::new(),
        paused: false,
        avatar: None,
        reports_to_id: reports_to.map(str::to_string),
        provider_id: "provider".to_string(),
        model: None,
        uses_all_skills: false,
    }
}

fn coordinator() -> TeamSender {
    TeamSender {
        kind: "user".to_string(),
        id: "user-1".to_string(),
        name: "Jakob".to_string(),
        avatar: None,
        source_session_id: None,
        source_thread_id: None,
    }
}

fn worker_sender() -> TeamSender {
    TeamSender {
        kind: "agent".to_string(),
        id: "dev".to_string(),
        name: "Dev".to_string(),
        avatar: None,
        source_session_id: None,
        source_thread_id: None,
    }
}

type Fixture = (InMemoryTeamChatStore, Directory, NoThreads, NoSessions);

fn fixture() -> Fixture {
    (
        InMemoryTeamChatStore::default(),
        Directory {
            agents: vec![
                agent("coord", "Coordinator", None),
                agent("dev", "Dev", Some("coord")),
            ],
        },
        NoThreads,
        NoSessions,
    )
}

fn seeded_room<'a>(
    store: &'a mut InMemoryTeamChatStore,
    directory: &'a Directory,
    threads: &'a mut NoThreads,
    sessions: &'a NoSessions,
) -> (TeamChatService<'a>, TeamRoom) {
    let mut service = TeamChatService::new(store, sessions, directory, threads);
    let room = service
        .create_room(
            "user-1",
            CreateRoomInput {
                name: "Launch".to_string(),
                member_ids: vec!["coord".to_string(), "dev".to_string()],
                source_session_id: None,
            },
        )
        .expect("room");
    let room = service
        .set_goal(
            "user-1",
            &room.id,
            "Ship the release",
            vec!["Build passes".to_string(), "Docs updated".to_string()],
            &coordinator(),
        )
        .expect("goal");
    (service, room)
}

fn milestones(room: &TeamRoom) -> Vec<Value> {
    room.goal
        .as_ref()
        .and_then(|goal| goal.get("milestones"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

#[test]
fn coordinator_marks_a_criterion_met_with_evidence() {
    let (mut store, directory, mut threads, sessions) = fixture();
    let (mut service, room) = seeded_room(&mut store, &directory, &mut threads, &sessions);

    let updated = service
        .update_milestone(
            "user-1",
            &room.id,
            &MilestoneUpdate {
                criterion: Some(0),
                status: Some("met".to_string()),
                evidence: vec!["cargo test: 271 passed".to_string()],
                ..MilestoneUpdate::default()
            },
            &coordinator(),
        )
        .expect("met");

    let milestones = milestones(&updated);
    assert_eq!(milestones[0]["status"], "met");
    assert_eq!(milestones[0]["evidence"][0], "cargo test: 271 passed");
    assert_eq!(milestones[1]["status"], "pending");
    assert_eq!(updated.goal.as_ref().unwrap()["revision"], 1);
}

#[test]
fn owner_must_report_evidence_before_verification() {
    let (mut store, directory, mut threads, sessions) = fixture();
    let (mut service, room) = seeded_room(&mut store, &directory, &mut threads, &sessions);

    service
        .update_milestone(
            "user-1",
            &room.id,
            &MilestoneUpdate {
                criterion: Some(0),
                status: Some("pending".to_string()),
                owner_id: Some("dev".to_string()),
                ..MilestoneUpdate::default()
            },
            &coordinator(),
        )
        .expect("assign");

    // A worker may report progress on its own criterion.
    let active = service
        .update_milestone(
            "user-1",
            &room.id,
            &MilestoneUpdate {
                criterion: Some(0),
                status: Some("active".to_string()),
                ..MilestoneUpdate::default()
            },
            &worker_sender(),
        )
        .expect("active");
    assert_eq!(milestones(&active)[0]["status"], "active");

    // ... but not mark it met; the coordinator verifies.
    let denied = service
        .update_milestone(
            "user-1",
            &room.id,
            &MilestoneUpdate {
                criterion: Some(0),
                status: Some("met".to_string()),
                evidence: vec!["looks good".to_string()],
                ..MilestoneUpdate::default()
            },
            &worker_sender(),
        )
        .expect_err("met requires verification");
    assert!(matches!(denied, TeamChatError::MilestoneMetDenied));
}

#[test]
fn met_needs_evidence_and_blocked_needs_a_reason() {
    let (mut store, directory, mut threads, sessions) = fixture();
    let (mut service, room) = seeded_room(&mut store, &directory, &mut threads, &sessions);

    let missing_evidence = service
        .update_milestone(
            "user-1",
            &room.id,
            &MilestoneUpdate {
                criterion: Some(0),
                status: Some("met".to_string()),
                ..MilestoneUpdate::default()
            },
            &coordinator(),
        )
        .expect_err("evidence required");
    assert!(matches!(
        missing_evidence,
        TeamChatError::MilestoneEvidenceRequired
    ));

    let missing_reason = service
        .update_milestone(
            "user-1",
            &room.id,
            &MilestoneUpdate {
                criterion: Some(1),
                status: Some("blocked".to_string()),
                ..MilestoneUpdate::default()
            },
            &coordinator(),
        )
        .expect_err("blocker required");
    assert!(matches!(
        missing_reason,
        TeamChatError::MilestoneBlockedNeedsReason
    ));

    let blocked = service
        .update_milestone(
            "user-1",
            &room.id,
            &MilestoneUpdate {
                criterion: Some(1),
                status: Some("blocked".to_string()),
                blocked_reason: Some("waiting on legal review".to_string()),
                ..MilestoneUpdate::default()
            },
            &coordinator(),
        )
        .expect("blocked with reason");
    assert_eq!(milestones(&blocked)[1]["status"], "blocked");
    assert_eq!(
        milestones(&blocked)[1]["blockedReason"],
        "waiting on legal review"
    );
}

#[test]
fn stale_revision_and_bad_inputs_are_rejected() {
    let (mut store, directory, mut threads, sessions) = fixture();
    let (mut service, room) = seeded_room(&mut store, &directory, &mut threads, &sessions);

    let stale = service
        .update_milestone(
            "user-1",
            &room.id,
            &MilestoneUpdate {
                criterion: Some(0),
                status: Some("active".to_string()),
                expected_revision: Some(9),
                ..MilestoneUpdate::default()
            },
            &coordinator(),
        )
        .expect_err("stale revision");
    assert!(matches!(stale, TeamChatError::StaleGoalRevision));

    let bad_criterion = service
        .update_milestone(
            "user-1",
            &room.id,
            &MilestoneUpdate {
                criterion: Some(7),
                status: Some("active".to_string()),
                ..MilestoneUpdate::default()
            },
            &coordinator(),
        )
        .expect_err("criterion bounds");
    assert!(matches!(bad_criterion, TeamChatError::InvalidCriterion));

    let bad_status = service
        .update_milestone(
            "user-1",
            &room.id,
            &MilestoneUpdate {
                criterion: Some(0),
                status: Some("done".to_string()),
                ..MilestoneUpdate::default()
            },
            &coordinator(),
        )
        .expect_err("status enum");
    assert!(matches!(bad_status, TeamChatError::InvalidMilestoneStatus));
}

#[test]
fn unrelated_agent_cannot_update_a_criterion() {
    let (mut store, directory, mut threads, sessions) = fixture();
    let (mut service, room) = seeded_room(&mut store, &directory, &mut threads, &sessions);

    let outsider = TeamSender {
        kind: "agent".to_string(),
        id: "outsider".to_string(),
        ..worker_sender()
    };
    let denied = service
        .update_milestone(
            "user-1",
            &room.id,
            &MilestoneUpdate {
                criterion: Some(0),
                status: Some("active".to_string()),
                ..MilestoneUpdate::default()
            },
            &outsider,
        )
        .expect_err("not a member");
    assert!(matches!(
        denied,
        TeamChatError::MilestoneUnknownMember | TeamChatError::SenderNotMember
    ));
}

#[test]
fn delivery_thread_details_and_sender_require_thread_ownership() {
    let (mut store, directory, mut writer, sessions) = fixture();
    let (_, room) = seeded_room(&mut store, &directory, &mut writer, &sessions);
    let mut profiles = InMemoryDirectory {
        agents: directory.agents,
        ..InMemoryDirectory::default()
    };
    for (id, owner) in [("owned", "user-1"), ("other", "user-2")] {
        profiles.threads.push(ThreadRef {
            id: id.into(),
            status: "running".into(),
        });
        profiles.thread_owners.insert(id.into(), owner.into());
        store.insert_delivery(&TeamDelivery {
            id: id.into(),
            room_id: room.id.clone(),
            message_id: "message".into(),
            agent_id: "dev".into(),
            session_id: id.into(),
            status: "queued".into(),
            error: None,
            thread_id: None,
            thread_status: None,
        });
    }
    let service = TeamChatService::new(&mut store, &sessions, &profiles, &mut writer);
    let deliveries = service.deliveries("user-1", &room.id).unwrap();
    assert_eq!(deliveries[0].thread_id.as_deref(), Some("owned"));
    assert_eq!(deliveries[0].thread_status.as_deref(), Some("running"));
    assert_eq!(deliveries[1].thread_id, None);
    assert_eq!(deliveries[1].thread_status, None);

    let member = profiles
        .agents
        .iter()
        .find(|agent| agent.id == "dev")
        .unwrap();
    let sender = service
        .sender("user-1", "owned", &room.id, None, None, Some(member))
        .unwrap();
    assert_eq!(sender.source_thread_id.as_deref(), Some("owned"));
    assert!(matches!(
        service.sender("user-1", "other", &room.id, None, None, Some(member)),
        Err(TeamChatError::SourceChatNotFound)
    ));
}
