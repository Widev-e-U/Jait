use std::path::Path;

use jait_gateway::{
    db,
    services::session_search::{SessionSearchOptions, SessionSearchService},
};

#[test]
fn session_search_limits_tied_candidates_by_id_in_both_indexes() {
    for ids in [["z", "a"], ["a", "z"]] {
        let connection = db::open_database(Path::new(":memory:")).unwrap();
        db::migrate_database(&connection).unwrap();
        connection
            .execute_batch(
                "INSERT INTO sessions(id,user_id,created_at,last_active_at) VALUES
                   ('chat','owner','2026-01-01','2026-01-01'),
                   ('foreign','other','2026-01-01','2026-01-01');
                 INSERT INTO agent_threads(id,user_id,session_id,title,provider_id,created_at,updated_at) VALUES
                   ('thread','owner','chat','Fixture','fixture','2026-01-01','2026-01-01'),
                   ('foreign-thread','other','foreign','Fixture','fixture','2026-01-01','2026-01-01');
                 INSERT INTO messages(id,session_id,role,content,created_at) VALUES
                   ('0','foreign','user','stable marker','2026-01-02');
                 INSERT INTO agent_thread_activities(id,thread_id,kind,summary,created_at) VALUES
                   ('0','foreign-thread','message','stable marker','2026-01-02');",
            )
            .unwrap();
        for id in ids {
            connection
                .execute(
                    "INSERT INTO messages(id,session_id,role,content,created_at)
                     VALUES(?1,'chat','user','stable marker','2026-01-01')",
                    [id],
                )
                .unwrap();
            connection
                .execute(
                    "INSERT INTO agent_thread_activities(id,thread_id,kind,summary,created_at)
                     VALUES(?1,'thread','message','stable marker','2026-01-01')",
                    [id],
                )
                .unwrap();
        }

        let search = SessionSearchService::new(&connection);
        for (messages, activities, source) in [
            (true, false, "message"),
            (false, true, "thread_activity"),
            (true, true, "message"),
        ] {
            let results = search
                .search(&SessionSearchOptions {
                    query: "stable marker".into(),
                    user_id: Some("owner".into()),
                    limit: Some(1.0),
                    include_messages: Some(messages),
                    include_thread_activities: Some(activities),
                    ..Default::default()
                })
                .unwrap();
            assert_eq!(results.len(), 1);
            assert_eq!(results[0].source, source);
            assert_eq!(results[0].id, "a");
        }
    }
}

#[test]
fn personal_evidence_prefers_dated_corrections_without_crossing_scope() {
    let db = db::open_database(Path::new(":memory:")).unwrap();
    db::migrate_database(&db).unwrap();
    db.execute_batch(
        "INSERT INTO sessions(id,user_id,created_at,last_active_at,isolated_context) VALUES
          ('work','owner','2026-01-01','2026-01-01',0),
          ('hidden','owner','2026-01-01','2026-01-01',1),
          ('foreign','other','2026-01-01','2026-01-01',0);
         INSERT INTO messages(id,session_id,role,content,created_at) VALUES
          ('old','work','user','I prefer early flights to Berlin.','2026-03-01'),
          ('german','work','user','Ich möchte grüne Wände im Büro.','2026-12-02'),
          ('new','work','user','For Berlin, I now take trains instead of flights.','2026-12-01'),
          ('guess','work','assistant','I prefer flights to Berlin.','2026-12-03'),
          ('private','hidden','user','I prefer flights to Berlin.','2026-12-04'),
          ('other','foreign','user','I prefer flights to Berlin.','2026-12-05');",
    )
    .unwrap();
    let service = SessionSearchService::new(&db);
    let mut request = SessionSearchOptions {
        query: "What have I changed my mind about lately?".into(),
        user_evidence: true,
        user_id: Some("owner".into()),
        ..Default::default()
    };
    for query in [
        "What have I changed my mind about lately?",
        "Berlin flights",
        "Wie haben sich meine Ziele im letzten Jahr verändert?",
    ] {
        request.query = query.into();
        let hits = service.search(&request).unwrap();
        assert_eq!(
            hits.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
            ["new", "old"]
        );
        assert_eq!(hits[0].created_at, "2026-12-01");
        assert!(hits.iter().all(|r| r.role.as_deref() == Some("user")));
    }
    for query in ["What are my preferences?", "Was weißt du über mich?"] {
        request.query = query.into();
        let hits = service.search(&request).unwrap();
        assert_eq!(
            hits.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
            ["german", "new", "old"],
            "{query}"
        );
    }
    request.query = "grüne Wände Büro".into();
    let hits = service.search(&request).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].id, "german");
    request.query = "What am I allergic to?".into();
    assert!(service.search(&request).unwrap().is_empty());
    request.query = "Berlin flights".into();
    request.limit = Some(1.0);
    assert_eq!(service.search(&request).unwrap()[0].id, "new");
    request.session_id = Some("hidden".into());
    assert!(service.search(&request).unwrap().is_empty());
    request.session_id = None;
    request.thread_id = Some("thread".into());
    assert!(service.search(&request).unwrap().is_empty());
    request.thread_id = None;
    request.include_messages = Some(false);
    assert!(service.search(&request).unwrap().is_empty());
    request.include_messages = None;
    request.user_id = None;
    assert!(service.search(&request).unwrap().is_empty());
    assert_eq!(
        db.query_row("SELECT count(*) FROM messages", [], |row| row
            .get::<_, i64>(0))
            .unwrap(),
        6
    );
}

#[test]
fn personal_evidence_keeps_the_topic_when_recent_chats_use_the_question_words() {
    let db = db::open_database(Path::new(":memory:")).unwrap();
    db::migrate_database(&db).unwrap();
    db.execute_batch(
        "INSERT INTO sessions(id,user_id,created_at,last_active_at)
         VALUES('chat','owner','2026-01-01','2026-01-01');
         INSERT INTO messages(id,session_id,role,content,created_at) VALUES
          ('answer','chat','user','My editor is Vim.','2026-01-02'),
          ('question','chat','user','Tell me what you know about Cargo.','2026-02-01'),
          ('frage','chat','user','Was habe ich dir über Cargo erzählt?','2026-02-02'),
          ('role','chat','user','I am a Rust programmer. Ich bin Programmierer.','2026-02-03'),
          ('other','chat','user','What kind of charts did I first mention? Was für ein Buch war das?','2026-02-04'),
          ('recent','chat','user','What did I say about Cargo?','2026-02-05');",
    )
    .unwrap();
    let service = SessionSearchService::new(&db);
    for (query, expected) in [
        ("What did I tell you about my editor?", "answer"),
        ("Was habe ich dir über meinen Editor erzählt?", "answer"),
        ("What did I say about my editor?", "answer"),
        ("When did I first mention my editor?", "answer"),
        ("What kind of programmer am I?", "role"),
        ("Was für ein Programmierer bin ich?", "role"),
        ("Was bin ich für ein Programmierer?", "role"),
    ] {
        let hits = service
            .search(&SessionSearchOptions {
                query: query.into(),
                user_evidence: true,
                user_id: Some("owner".into()),
                limit: Some(1.0),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, expected, "{query}");
    }
}

#[test]
fn personal_evidence_uses_only_the_matching_excerpt_and_preserves_originals() {
    let db = db::open_database(Path::new(":memory:")).unwrap();
    db::migrate_database(&db).unwrap();
    db.execute_batch(
        "INSERT INTO sessions(id,user_id,name,created_at,last_active_at)
         VALUES('chat','owner','private title','2026-01-01','2026-01-01');",
    )
    .unwrap();
    let original = format!(
        "unrelated prefix {} I prefer bluejay for this project. {} unrelated suffix",
        "ü".repeat(2200),
        "🦀".repeat(1200)
    );
    db.execute(
        "INSERT INTO messages(id,session_id,role,content,created_at)
        VALUES('decision','chat','user',?1,'2026-01-02')",
        [&original],
    )
    .unwrap();
    let service = SessionSearchService::new(&db);
    let mut request = SessionSearchOptions {
        query: "bluejay".into(),
        user_evidence: true,
        user_id: Some("owner".into()),
        ..Default::default()
    };
    let hits = service.search(&request).unwrap();
    assert_eq!(hits.len(), 1);
    let result = serde_json::to_value(&hits[0]).unwrap();
    assert_eq!(result["sessionId"], "chat");
    assert_eq!(result["id"], "decision");
    assert_eq!(result["createdAt"], "2026-01-02");
    let excerpt = result["snippet"].as_str().unwrap();
    assert!(excerpt.contains("I prefer bluejay for this project."));
    assert!(excerpt.chars().count() <= 320);
    assert!(!result.to_string().contains("unrelated"));
    assert!(result.get("content").is_none() && result.get("sessionName").is_none());

    request.user_evidence = false;
    let normal = serde_json::to_value(&service.search(&request).unwrap()[0]).unwrap();
    assert!(
        normal["content"]
            .as_str()
            .unwrap()
            .starts_with("unrelated prefix")
    );
    assert_eq!(normal["sessionName"], "private title");
    assert!(normal["snippet"].as_str().unwrap().contains("[bluejay]"));
    assert_eq!(
        db.query_row(
            "SELECT content FROM messages WHERE id='decision'",
            [],
            |row| row.get::<_, String>(0)
        )
        .unwrap(),
        original
    );
}
