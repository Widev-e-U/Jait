use super::super::*;
use crate::{execution::process_runner::ProcessCancellation, services::calendar::Response};
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::sync::Notify;

fn service(http: Transport) -> (Arc<CalendarService>, String) {
    let db = Connection::open_in_memory().unwrap();
    crate::db::migrate_database(&db).unwrap();
    let user = crate::services::users::UserService::new(&db)
        .create_user_with_hash("alice", "hash")
        .unwrap()
        .id;
    let secrets = UserSecretService::new("calendar-test");
    for key in ["outlook-client-id", "outlook-client-secret"] {
        secrets
            .save(
                &db,
                SaveSecretParams {
                    user_id: Some(user.clone()),
                    r#type: "email-oauth-app".into(),
                    key: key.into(),
                    label: key.into(),
                    value: key.into(),
                },
            )
            .unwrap();
    }
    let db = DatabaseWorker::new(db, std::num::NonZeroU16::new(8).unwrap()).unwrap();
    (Arc::new(CalendarService::new(db, secrets, http)), user)
}
fn expired() -> Value {
    json!({"accessToken":"expired","refreshToken":"refresh","expiresAt":0})
}
fn refresh(http_hits: Arc<AtomicUsize>, block: Option<Arc<Notify>>) -> Transport {
    Arc::new(move |req| {
        let hits = http_hits.clone();
        let block = block.clone();
        Box::pin(async move {
            assert_eq!(
                req.url,
                "https://login.microsoftonline.com/common/oauth2/v2.0/token"
            );
            hits.fetch_add(1, Ordering::SeqCst);
            if let Some(wait) = block {
                wait.notified().await
            }
            Ok(Response {
                status: 200,
                data: Ok(json!({"access_token":"new","refresh_token":"rotated","expires_in":3600})),
            })
        })
    })
}

#[tokio::test]
async fn oauth_failure_leaves_no_account_or_partial_app_credentials() {
    let (api, user) = service(Arc::new(|_| panic!("No HTTP request expected")));
    let invalid = CalendarOAuthCredentials {
        client_id: "first".into(),
        client_secret: String::new(),
    };
    assert!(
        api.save_app_credentials(Some(&user), invalid)
            .await
            .is_err()
    );
    let owner = user.clone();
    api.run(move|db|{
        let count:i64=db.query_row("SELECT COUNT(*) FROM user_secrets WHERE type='calendar-oauth-app' AND user_id=?",[owner],|r|r.get(0))?;
        assert_eq!(count,0);
        db.execute_batch("CREATE TRIGGER reject_calendar_save BEFORE INSERT ON user_secrets WHEN new.type='calendar-account' BEGIN SELECT RAISE(ABORT,'simulated credential store failure'); END;")?;
        Ok(())
    }).await.unwrap();
    for provider in ["google", "microsoft"] {
        assert!(
            api.save_connection(
                Some(user.clone()),
                provider,
                "sample@example.test".into(),
                expired(),
                None
            )
            .await
            .is_err()
        );
    }
    assert!(api.list_accounts(Some(&user)).await.unwrap().is_empty());
    api.shutdown().await.unwrap()
}

#[tokio::test]
async fn calendar_refresh_is_shared_for_one_account() {
    let hits = Arc::new(AtomicUsize::new(0));
    let (api, user) = service(refresh(hits.clone(), None));
    let row = api
        .save_connection(
            Some(user),
            "microsoft",
            "sample@example.test".into(),
            expired(),
            None,
        )
        .await
        .unwrap();
    let (a, b) = tokio::join!(api.valid_access_token(&row), api.valid_access_token(&row));
    assert_eq!(a.unwrap(), "new");
    assert_eq!(b.unwrap(), "new");
    assert_eq!(hits.load(Ordering::SeqCst), 1);
    api.shutdown().await.unwrap()
}

#[tokio::test]
async fn late_refresh_cannot_restore_revoked_or_replaced_credentials() {
    for disconnect in [true, false] {
        let hits = Arc::new(AtomicUsize::new(0));
        let blocked = Arc::new(Notify::new());
        let (api, user) = service(refresh(hits.clone(), Some(blocked.clone())));
        let row = api
            .save_connection(
                Some(user.clone()),
                "microsoft",
                "one@example.test".into(),
                expired(),
                None,
            )
            .await
            .unwrap();
        let id = row["id"].as_str().unwrap().to_owned();
        let work = api.clone();
        let pending = tokio::spawn(async move { work.valid_access_token(&row).await });
        tokio::time::timeout(std::time::Duration::from_secs(3), async {
            while hits.load(Ordering::SeqCst) == 0 {
                tokio::task::yield_now().await
            }
        })
        .await
        .unwrap();
        if disconnect {
            assert!(api.disconnect(Some(&user), &id).await.unwrap());
        } else {
            api.save_connection(
                Some(user.clone()),
                "microsoft",
                "one@example.test".into(),
                json!({"accessToken":"new-login","expiresAt":9000000000000u64}),
                None,
            )
            .await
            .unwrap();
        }
        blocked.notify_one();
        assert!(pending.await.unwrap().is_err());
        let secrets = api.secrets.clone();
        let current = api
            .run(move |db| Ok(secrets.get_value(db, Some(&user), "calendar-account", &id)?))
            .await
            .unwrap();
        if disconnect {
            assert!(current.is_none())
        } else {
            assert_eq!(
                serde_json::from_str::<Value>(&current.unwrap()).unwrap()["accessToken"],
                "new-login"
            )
        }
        api.shutdown().await.unwrap();
    }
}

#[tokio::test]
async fn cancelling_teams_while_the_exchange_is_in_flight_discards_the_callback() {
    let hits = Arc::new(AtomicUsize::new(0));
    let (api, user) = service(refresh(hits.clone(), Some(Arc::new(Notify::new()))));
    let cancel = ProcessCancellation::default();
    let flow = api
        .start_teams_calendar_authorization(
            &user,
            "http://localhost/api/email/oauth/callback",
            cancel.clone(),
        )
        .await
        .unwrap()
        .unwrap();
    let work = api.clone();
    let pending = tokio::spawn(async move {
        work.complete_teams_calendar_authorization(&flow.state, Some("code"))
            .await
    });
    tokio::time::timeout(std::time::Duration::from_secs(3), async {
        while hits.load(Ordering::SeqCst) == 0 {
            tokio::task::yield_now().await
        }
        cancel.cancel();
        assert!(!pending.await.unwrap());
        assert!(!flow.result.await.unwrap());
    })
    .await
    .unwrap();
    assert!(api.list_accounts(Some(&user)).await.unwrap().is_empty());
    api.shutdown().await.unwrap();
}
