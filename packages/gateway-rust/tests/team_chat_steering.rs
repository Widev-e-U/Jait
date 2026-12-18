//! Integration coverage for Track 7 Team Chat thread reuse when steering active
//! workers. These tests exercise the public `TeamChatService` against the
//! in-memory store hooks, mirroring the TypeScript manager-thread reuse rules.

use jait_gateway::services::team_chat::{
    CreateRoomInput, InMemoryDirectory, InMemorySessions, InMemoryTeamChatStore,
    PersonaAgentProfile, PostInput, TeamChatService, TeamSender,
};

fn profile(id: &str, reports_to: Option<&str>) -> PersonaAgentProfile {
    PersonaAgentProfile {
        id: id.to_string(),
        name: id.to_string(),
        role: None,
        skill_ids: Vec::new(),
        paused: false,
        avatar: None,
        reports_to_id: reports_to.map(str::to_owned),
        provider_id: "jait".to_string(),
        model: None,
        uses_all_skills: true,
    }
}

fn agent_sender(id: &str, source_session_id: Option<&str>) -> TeamSender {
    TeamSender {
        kind: "agent".to_string(),
        id: id.to_string(),
        name: id.to_string(),
        avatar: None,
        source_session_id: source_session_id.map(str::to_owned),
        source_thread_id: None,
    }
}

fn setup() -> (
    InMemoryTeamChatStore,
    InMemorySessions,
    InMemoryDirectory,
    InMemoryDirectory,
) {
    let profiles = InMemoryDirectory {
        agents: vec![
            profile("root", None),
            profile("developer", Some("root")),
            profile("qa", Some("root")),
        ],
        ..Default::default()
    };
    let threads = InMemoryDirectory {
        agents: profiles.agents.clone(),
        ..Default::default()
    };
    (
        InMemoryTeamChatStore::default(),
        InMemorySessions::default(),
        profiles,
        threads,
    )
}

fn create_room(
    store: &mut InMemoryTeamChatStore,
    sessions: &InMemorySessions,
    profiles: &InMemoryDirectory,
    threads: &mut InMemoryDirectory,
) -> String {
    let mut service = TeamChatService::new(store, sessions, profiles, threads);
    let room = service
        .create_room(
            "user-1",
            CreateRoomInput {
                name: "Delivery".to_string(),
                member_ids: vec![
                    "root".to_string(),
                    "developer".to_string(),
                    "qa".to_string(),
                ],
                source_session_id: None,
            },
        )
        .expect("room");
    room.id
}

fn post_input(sender: TeamSender, kind: &str) -> PostInput {
    PostInput {
        content: "Please check this work".to_string(),
        attachments: None,
        sender,
        kind: Some(kind.to_string()),
        recipient_ids: Some(vec!["developer".to_string()]),
        routing_decision: None,
        client_key: format!("key-{}", uuid::Uuid::new_v4()),
        parent_message_id: None,
        work_session_id: None,
        work_thread_id: None,
        target_session_id: None,
    }
}

#[test]
fn question_from_agent_reporting_to_another_manager_reuses_running_thread() {
    let (mut store, sessions, profiles, mut threads) = setup();
    let room_id = create_room(&mut store, &sessions, &profiles, &mut threads);
    store.reuse_target = Some("reused-running".to_string());
    let deliveries = {
        let mut service = TeamChatService::new(&mut store, &sessions, &profiles, &mut threads);
        service
            .post(
                "user-1",
                &room_id,
                post_input(agent_sender("qa", Some("qa-source")), "question"),
            )
            .expect("post");
        service.deliveries("user-1", &room_id).expect("deliveries")
    };
    assert_eq!(deliveries.len(), 1);
    assert_eq!(deliveries[0].agent_id, "developer");
    assert_eq!(deliveries[0].session_id, "reused-running");
    assert_eq!(
        store.reuse_calls.borrow().as_slice(),
        &[(Some("qa-source".to_string()), true)]
    );
}

#[test]
fn review_from_managerless_agent_requires_running_thread() {
    let (mut store, sessions, profiles, mut threads) = setup();
    let room_id = create_room(&mut store, &sessions, &profiles, &mut threads);
    store.reuse_target = Some("reused-running".to_string());
    let mut input = post_input(agent_sender("root", None), "review");
    input.recipient_ids = Some(vec!["developer".to_string()]);
    let deliveries = {
        let mut service = TeamChatService::new(&mut store, &sessions, &profiles, &mut threads);
        service.post("user-1", &room_id, input).expect("post");
        service.deliveries("user-1", &room_id).expect("deliveries")
    };
    assert_eq!(deliveries[0].session_id, "reused-running");
    assert_eq!(store.reuse_calls.borrow().as_slice(), &[(None, true)]);
}

#[test]
fn review_for_senders_manager_reuses_with_running_only_false() {
    let (mut store, sessions, profiles, mut threads) = setup();
    let room_id = create_room(&mut store, &sessions, &profiles, &mut threads);
    store.reuse_target = Some("reused-idle".to_string());
    let mut input = post_input(agent_sender("developer", None), "review");
    input.recipient_ids = Some(vec!["root".to_string()]);
    let deliveries = {
        let mut service = TeamChatService::new(&mut store, &sessions, &profiles, &mut threads);
        service.post("user-1", &room_id, input).expect("post");
        service.deliveries("user-1", &room_id).expect("deliveries")
    };
    assert_eq!(deliveries[0].session_id, "reused-idle");
    assert_eq!(store.reuse_calls.borrow().as_slice(), &[(None, false)]);
}

#[test]
fn user_sender_and_non_reusable_agent_kinds_never_invoke_reuse() {
    for sender in [
        TeamSender {
            kind: "user".to_string(),
            id: "user-1".to_string(),
            name: "User".to_string(),
            avatar: None,
            source_session_id: None,
            source_thread_id: None,
        },
        agent_sender("qa", Some("qa-source")),
    ] {
        let kind = if sender.kind == "user" {
            "question"
        } else {
            "assignment"
        };
        let (mut store, sessions, profiles, mut threads) = setup();
        let room_id = create_room(&mut store, &sessions, &profiles, &mut threads);
        store.reuse_target = Some("must-not-be-used".to_string());
        {
            let mut service = TeamChatService::new(&mut store, &sessions, &profiles, &mut threads);
            service
                .post("user-1", &room_id, post_input(sender, kind))
                .expect("post");
            let deliveries = service.deliveries("user-1", &room_id).expect("deliveries");
            assert_eq!(deliveries.len(), 1);
            assert_ne!(deliveries[0].session_id, "must-not-be-used");
        }
        assert!(store.reuse_calls.borrow().is_empty());
    }
}
