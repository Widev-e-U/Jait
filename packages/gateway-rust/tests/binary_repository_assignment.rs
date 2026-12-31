use axum::{
    body::Body,
    http::{Method, Request, header::CACHE_CONTROL},
};
use jait_gateway::{
    db::migrate_database,
    routes::{auth::AuthState, repositories::RepositoryRoutes},
    security::http_auth::{AuthUser, sign_auth_token},
    services::users::UserService,
};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use tower::ServiceExt;

#[tokio::test]
async fn repository_assignment_only_runs_on_authenticated_get() {
    let db = rusqlite::Connection::open_in_memory().unwrap();
    migrate_database(&db).unwrap();
    let user = UserService::new(&db)
        .create_user("assignment-owner", "fixture-password")
        .unwrap();
    let secret = "assignment-test-secret-at-least-thirty-two-bytes";
    let token = sign_auth_token(
        &AuthUser {
            id: user.id.clone(),
            username: user.username,
        },
        secret,
    )
    .unwrap();
    let auth = AuthState::new(db, secret.into()).unwrap();
    let mut routes = RepositoryRoutes::new(auth.clone());
    let calls = Arc::new(AtomicUsize::new(0));
    let observed = calls.clone();
    routes.auto_assign = Some(Arc::new(move |owner, _| {
        assert_eq!(owner, user.id);
        observed.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { Ok(()) })
    }));
    let app = routes.router();
    for (method, authenticated, expected) in [
        (Method::GET, false, 0),
        (Method::HEAD, false, 0),
        (Method::HEAD, true, 0),
        (Method::GET, true, 1),
        (Method::HEAD, true, 1),
    ] {
        let mut req = Request::builder().method(method).uri("/api/repos");
        if authenticated {
            req = req.header("authorization", format!("Bearer {token}"));
        }
        let response = app
            .clone()
            .oneshot(req.body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), if authenticated { 200 } else { 401 });
        assert_eq!(response.headers()[CACHE_CONTROL], "no-store");
        assert_eq!(calls.load(Ordering::SeqCst), expected);
    }
    drop(app);
    auth.shutdown().await.unwrap();
}
