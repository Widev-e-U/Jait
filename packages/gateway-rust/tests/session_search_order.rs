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
