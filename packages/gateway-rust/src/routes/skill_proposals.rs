//! Project-owner skill proposal review API. Skill changes use the same
//! authenticated project collection dispatcher as the rest of the project.
use std::io::ErrorKind;

use axum::{extract::Request, http::Method, response::Response};
use serde::Deserialize;
use serde_json::{Value, json};

use super::auth::{self, AuthState, response};
use crate::services::project_skill_proposals::{self as proposals, ProposalAuthor, ProposalError};

mod test_run;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RevertInput {
    source_session_id: String,
}

pub(crate) async fn dispatch(
    auth: &AuthState,
    request: Request,
    owner: String,
    project: String,
    rest: &[String],
) -> Response {
    enum Operation {
        List,
        Skill(String),
        Get(String),
        Create(proposals::CreateProposal),
        Revert(String, RevertInput),
        Decide(String, bool),
    }
    let operation = match (request.method(), rest) {
        (&Method::GET, []) => Operation::List,
        (&Method::GET, [segment, skill]) if segment == "skills" => Operation::Skill(skill.clone()),
        (&Method::GET, [id]) => Operation::Get(id.clone()),
        (&Method::POST, []) => {
            let headers = request.headers().clone();
            let body = match auth::parse_body(request.into_body(), &headers).await {
                Ok(body) => body,
                Err(error) => return *error,
            };
            match serde_json::from_value(body) {
                Ok(input) => Operation::Create(input),
                Err(_) => return response(400, json!({"error":"Invalid skill proposal"})),
            }
        }
        (&Method::POST, [id, action]) if action == "revert" => {
            let headers = request.headers().clone();
            let body = match auth::parse_body(request.into_body(), &headers).await {
                Ok(body) => body,
                Err(error) => return *error,
            };
            match serde_json::from_value(body) {
                Ok(input) => Operation::Revert(id.clone(), input),
                Err(_) => return response(400, json!({"error":"Invalid skill reversal"})),
            }
        }
        (&Method::POST, [id, action]) if action == "test" => {
            return test_run::dispatch(auth, request, owner, project, id.clone()).await;
        }
        (&Method::POST, [id, decision]) if matches!(decision.as_str(), "apply" | "reject") => {
            Operation::Decide(id.clone(), decision == "apply")
        }
        _ => return response(404, json!({"error":"Skill proposal route not found"})),
    };
    let status = if matches!(&operation, Operation::Create(_) | Operation::Revert(_, _)) {
        201
    } else {
        200
    };
    let result = auth
        .with_database(move |db| {
            Ok::<Result<Value, ProposalError>, _>(match operation {
                Operation::List => proposals::list(db, &project, &owner),
                Operation::Skill(skill) => proposals::load_skill(db, &project, &owner, &skill),
                Operation::Get(id) => proposals::get(db, &project, &owner, &id),
                Operation::Create(input) => {
                    proposals::create(db, &project, &owner, input, ProposalAuthor::Owner)
                }
                Operation::Revert(id, input) => {
                    proposals::prepare_revert(db, &project, &owner, &id, input.source_session_id)
                }
                Operation::Decide(id, apply) => proposals::decide(db, &project, &owner, &id, apply),
            })
        })
        .await;
    match result {
        Ok(Ok(value)) => response(status, value),
        Ok(Err(error)) => proposal_error(error),
        Err(error) => auth::database_failure(&error),
    }
}

fn proposal_error(error: ProposalError) -> Response {
    let (status, message) = match error {
        ProposalError::Missing => (404, "Project or proposal not found"),
        ProposalError::Invalid(message) => (400, message),
        ProposalError::Conflict(message) => (409, message),
        ProposalError::Storage(error) if error.kind() == ErrorKind::NotFound => {
            (404, "Project skill not found")
        }
        ProposalError::Storage(_) => (409, "The project skill could not be accessed safely"),
        ProposalError::Database(error) => {
            return auth::database_failure(&(Box::new(error) as crate::routes::auth::Error));
        }
    };
    response(status, json!({"error":message}))
}

#[cfg(all(test, unix))]
mod tests {
    mod validation;

    use super::*;
    use axum::{
        Router,
        body::{Body, to_bytes},
    };
    use std::{fs, os::unix::fs::PermissionsExt, path::PathBuf};
    use tower::ServiceExt;

    use crate::{
        db::{identifiers::uuidv7, migrate_database},
        routes::projects::ProjectCollectionRoutes,
        security::http_auth::{AuthUser, sign_auth_token},
        services::{
            projects::{CreateProject, ProjectService},
            sessions::{CreateSession, SessionService},
            users::UserService,
        },
    };

    const ORIGINAL: &str = "---\nname: Fixture\ndescription: Check proposals\n---\nBefore\n";
    const PROPOSED: &str = "---\nname: Fixture\ndescription: Check proposals\n---\nAfter\n";

    struct FixtureDirectory(PathBuf);
    impl Drop for FixtureDirectory {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    async fn request(
        router: &Router,
        token: &str,
        method: Method,
        path: &str,
        body: Value,
    ) -> (u16, Value) {
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri(path)
                    .header("authorization", format!("Bearer {token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = response.status().as_u16();
        let bytes = to_bytes(response.into_body(), 512 * 1024).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap())
    }

    #[tokio::test]
    async fn project_skill_proposals_are_owner_reviewed_and_apply_only_to_their_base() {
        let fixture = FixtureDirectory(
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../..")
                .canonicalize()
                .unwrap()
                .join(".jait/artifacts/disposable")
                .join(format!("project-skill-proposals-{}", uuidv7())),
        );
        let skill = fixture.0.join(".jait/skills/fixture/SKILL.md");
        fs::create_dir_all(skill.parent().unwrap()).unwrap();
        fs::set_permissions(skill.parent().unwrap(), fs::Permissions::from_mode(0o775)).unwrap();
        fs::write(&skill, ORIGINAL).unwrap();
        fs::set_permissions(&skill, fs::Permissions::from_mode(0o640)).unwrap();
        let db = rusqlite::Connection::open_in_memory().unwrap();
        migrate_database(&db).unwrap();
        let users = UserService::new(&db);
        let owner = users
            .create_user_with_hash("skill-owner", "test-hash")
            .unwrap();
        let other = users
            .create_user_with_hash("skill-other", "test-hash")
            .unwrap();
        let projects = ProjectService::new(&db);
        let project = projects
            .create(CreateProject {
                user_id: Some(owner.id.clone()),
                root_path: Some(fixture.0.to_string_lossy().into_owned()),
                ..Default::default()
            })
            .unwrap();
        let second = projects
            .create(CreateProject {
                user_id: Some(owner.id.clone()),
                root_path: Some(fixture.0.join("secondary").to_string_lossy().into_owned()),
                ..Default::default()
            })
            .unwrap();
        let session = SessionService::new(&db)
            .create(CreateSession {
                user_id: Some(owner.id.clone()),
                project_id: Some(project.id.clone()),
                name: None,
                project_path: project.root_path,
                metadata: None,
            })
            .unwrap();
        let secret = "project-skill-proposals-test-secret-long-enough";
        let owner_token = sign_auth_token(
            &AuthUser {
                id: owner.id,
                username: owner.username,
            },
            secret,
        )
        .unwrap();
        let other_token = sign_auth_token(
            &AuthUser {
                id: other.id,
                username: other.username,
            },
            secret,
        )
        .unwrap();
        let auth = AuthState::new(db, secret.into()).unwrap();
        let router = ProjectCollectionRoutes::new(auth.clone()).router();
        let base = format!("/api/projects/{}/skill-proposals", project.id);
        let skill_url = format!("{base}/skills/fixture");
        assert_eq!(
            request(&router, &other_token, Method::GET, &base, Value::Null)
                .await
                .0,
            404
        );
        assert_eq!(
            request(&router, "invalid", Method::GET, &base, Value::Null)
                .await
                .0,
            401
        );
        let (status, snapshot) =
            request(&router, &owner_token, Method::GET, &skill_url, Value::Null).await;
        assert_eq!(status, 200);
        assert_eq!(snapshot["content"], ORIGINAL);
        let input = |source: &str| {
            json!({
                "sourceSessionId":source,
                "skillId":"fixture",
                "baseDigest":snapshot["digest"],
                "afterContent":PROPOSED,
            })
        };
        assert_eq!(
            request(&router, &owner_token, Method::POST, &base, input("unknown"))
                .await
                .0,
            400
        );
        assert_eq!(
            request(
                &router,
                &owner_token,
                Method::POST,
                &format!("/api/projects/{}/skill-proposals", second.id),
                input(&session.id)
            )
            .await
            .0,
            400
        );
        let propose = || {
            request(
                &router,
                &owner_token,
                Method::POST,
                &base,
                input(&session.id),
            )
        };
        let (status, rejected) = propose().await;
        assert_eq!(status, 201);
        assert_eq!(rejected["testRequired"], false);
        assert_eq!(rejected["beforeContent"], ORIGINAL);
        assert_eq!(rejected["afterContent"], PROPOSED);
        let rejected_path = format!("{base}/{}", rejected["id"].as_str().unwrap());
        let (_, outcome) = request(
            &router,
            &owner_token,
            Method::POST,
            &format!("{rejected_path}/reject"),
            Value::Null,
        )
        .await;
        assert_eq!(outcome["status"], "rejected");
        assert_eq!(fs::read_to_string(&skill).unwrap(), ORIGINAL);
        assert_eq!(
            request(
                &router,
                &owner_token,
                Method::POST,
                &format!("{rejected_path}/apply"),
                Value::Null
            )
            .await
            .0,
            409
        );

        let (_, accepted) = propose().await;
        let (_, repeated) = propose().await;
        assert_eq!(accepted["id"], repeated["id"]);
        let mut alternative = input(&session.id);
        alternative["afterContent"] = json!(format!("{PROPOSED}Alternative\n"));
        let (_, stale) = request(&router, &owner_token, Method::POST, &base, alternative).await;
        let stale_path = format!("{base}/{}/apply", stale["id"].as_str().unwrap());
        let accepted_id = accepted["id"].as_str().unwrap().to_string();
        let accepted_path = format!("{base}/{accepted_id}");
        assert_eq!(
            request(
                &router,
                &owner_token,
                Method::GET,
                &accepted_path,
                Value::Null
            )
            .await
            .1["status"],
            "pending"
        );
        let (_, listing) = request(&router, &owner_token, Method::GET, &base, Value::Null).await;
        assert_eq!(listing["proposals"].as_array().unwrap().len(), 3);
        assert!(listing["proposals"][0].get("beforeContent").is_none());

        // Simulate the process stopping after atomic publication but before the
        // decision could be persisted as applied. The same approval is retryable.
        auth.with_database(move |db| {
            db.execute(
                "UPDATE project_skill_proposals SET status='applying' WHERE id=?",
                [accepted_id],
            )?;
            Ok(())
        })
        .await
        .unwrap();
        fs::write(&skill, PROPOSED).unwrap();
        let (_, outcome) = request(
            &router,
            &owner_token,
            Method::POST,
            &format!("{accepted_path}/apply"),
            Value::Null,
        )
        .await;
        assert_eq!(outcome["status"], "applied");
        assert_eq!(
            request(
                &router,
                &owner_token,
                Method::POST,
                &stale_path,
                Value::Null
            )
            .await
            .0,
            409
        );
        assert_eq!(fs::read_to_string(&skill).unwrap(), PROPOSED);

        let revert_path = format!("{accepted_path}/revert");
        let revert_input = json!({"sourceSessionId":session.id});
        let prepare_revert = || {
            request(
                &router,
                &owner_token,
                Method::POST,
                &revert_path,
                revert_input.clone(),
            )
        };
        assert_eq!(
            request(
                &router,
                &other_token,
                Method::POST,
                &revert_path,
                revert_input.clone()
            )
            .await
            .0,
            404
        );
        assert_eq!(
            request(
                &router,
                &owner_token,
                Method::POST,
                &revert_path,
                json!({"sourceSessionId":"missing"}),
            )
            .await
            .0,
            400
        );
        assert_eq!(
            request(
                &router,
                &owner_token,
                Method::POST,
                &format!("{rejected_path}/revert"),
                revert_input.clone(),
            )
            .await
            .0,
            409
        );
        let external_edit = format!("{PROPOSED}An independent edit\n");
        fs::write(&skill, &external_edit).unwrap();
        assert_eq!(prepare_revert().await.0, 409);
        assert_eq!(fs::read_to_string(&skill).unwrap(), external_edit);
        fs::write(&skill, PROPOSED).unwrap();

        // A proposal applied by a pre-upgrade gateway has only resolved_at.
        let legacy_id = accepted["id"].as_str().unwrap().to_owned();
        auth.with_database(move |db| {
            assert_eq!(
                db.execute(
                    "DELETE FROM project_skill_proposal_revisions WHERE proposal_id=?",
                    [&legacy_id],
                )?,
                1
            );
            Ok(())
        })
        .await
        .unwrap();
        let (status, reversal) = prepare_revert().await;
        assert_eq!(status, 201);
        assert_eq!(reversal["status"], "pending");
        assert_eq!(reversal["beforeContent"], PROPOSED);
        assert_eq!(reversal["afterContent"], ORIGINAL);
        assert_eq!(reversal["revertsProposalId"], accepted["id"]);
        assert_eq!(prepare_revert().await.1["id"], reversal["id"]);
        let project_id = project.id.clone();
        let fallback_owner = session.user_id.clone();
        let second_source = auth
            .with_database(move |db| {
                Ok(SessionService::new(db)
                    .create(CreateSession {
                        user_id: fallback_owner,
                        project_id: Some(project_id),
                        ..Default::default()
                    })?
                    .id)
            })
            .await
            .unwrap();
        let (status, stale_reversal) = request(
            &router,
            &owner_token,
            Method::POST,
            &revert_path,
            json!({"sourceSessionId":second_source}),
        )
        .await;
        assert_eq!(status, 201);
        assert_ne!(stale_reversal["id"], reversal["id"]);
        assert_eq!(fs::read_to_string(&skill).unwrap(), PROPOSED);
        let reversal_id = reversal["id"].as_str().unwrap();
        let reversal_path = format!("{base}/{reversal_id}");
        let reversal_apply = format!("{reversal_path}/apply");
        assert_eq!(
            request(
                &router,
                &other_token,
                Method::POST,
                &reversal_apply,
                Value::Null
            )
            .await
            .0,
            404
        );
        let session_id = session.id.clone();
        let other_project = second.id.clone();
        auth.with_database(move |db| {
            db.execute(
                "UPDATE sessions SET project_id=? WHERE id=?",
                [other_project, session_id],
            )?;
            Ok(())
        })
        .await
        .unwrap();
        assert_eq!(
            request(
                &router,
                &owner_token,
                Method::POST,
                &reversal_apply,
                Value::Null
            )
            .await
            .0,
            400
        );
        assert_eq!(fs::read_to_string(&skill).unwrap(), PROPOSED);
        let session_id = session.id.clone();
        let own_project = project.id.clone();
        auth.with_database(move |db| {
            db.execute(
                "UPDATE sessions SET project_id=? WHERE id=?",
                [own_project, session_id],
            )?;
            Ok(())
        })
        .await
        .unwrap();

        fs::write(&skill, &external_edit).unwrap();
        assert_eq!(
            request(
                &router,
                &owner_token,
                Method::POST,
                &reversal_apply,
                Value::Null
            )
            .await
            .0,
            409
        );
        assert_eq!(fs::read_to_string(&skill).unwrap(), external_edit);
        fs::write(&skill, PROPOSED).unwrap();

        // Simulate interrupted publication after the owner approved the reversal.
        let interrupted_id = reversal_id.to_owned();
        auth.with_database(move |db| {
            db.execute(
                "UPDATE project_skill_proposals SET status='applying' WHERE id=?",
                [interrupted_id],
            )?;
            Ok(())
        })
        .await
        .unwrap();
        let unrelated = skill.with_file_name("notes.txt");
        fs::write(&unrelated, "keep independent work").unwrap();
        fs::write(&skill, ORIGINAL).unwrap();
        let (status, restored) = request(
            &router,
            &owner_token,
            Method::POST,
            &reversal_apply,
            Value::Null,
        )
        .await;
        assert_eq!(status, 200);
        assert_eq!(restored["status"], "applied");
        assert_eq!(restored["revertsProposalId"], accepted["id"]);
        assert_eq!(
            request(
                &router,
                &owner_token,
                Method::GET,
                &reversal_path,
                Value::Null
            )
            .await
            .1,
            restored
        );
        assert_eq!(
            request(
                &router,
                &owner_token,
                Method::POST,
                &reversal_apply,
                Value::Null
            )
            .await
            .1,
            restored
        );
        assert_eq!(fs::read_to_string(&skill).unwrap(), ORIGINAL);
        assert_eq!(
            fs::read_to_string(&unrelated).unwrap(),
            "keep independent work"
        );
        fs::remove_file(unrelated).unwrap();

        let (_, accepted) = propose().await;
        let apply_url = format!("{base}/{}/apply", accepted["id"].as_str().unwrap());
        let (_, outcome) =
            request(&router, &owner_token, Method::POST, &apply_url, Value::Null).await;
        assert_eq!(outcome["status"], "applied");
        assert_eq!(fs::read_to_string(&skill).unwrap(), PROPOSED);
        assert_eq!(prepare_revert().await.0, 409);
        let stale_reversal_apply =
            format!("{base}/{}/apply", stale_reversal["id"].as_str().unwrap());
        assert_eq!(
            request(
                &router,
                &owner_token,
                Method::POST,
                &stale_reversal_apply,
                Value::Null
            )
            .await
            .0,
            409
        );
        assert_eq!(fs::read_to_string(&skill).unwrap(), PROPOSED);
        let newer_revert = format!("{base}/{}/revert", accepted["id"].as_str().unwrap());
        let (status, next_reversal) = request(
            &router,
            &owner_token,
            Method::POST,
            &newer_revert,
            revert_input.clone(),
        )
        .await;
        assert_eq!(status, 201);
        let newer_reversal_path = format!("{base}/{}", next_reversal["id"].as_str().unwrap());
        let (_, rejected) = request(
            &router,
            &owner_token,
            Method::POST,
            &format!("{newer_reversal_path}/reject"),
            Value::Null,
        )
        .await;
        assert_eq!(rejected["status"], "rejected");
        assert_eq!(
            request(
                &router,
                &owner_token,
                Method::POST,
                &format!("{newer_reversal_path}/apply"),
                Value::Null,
            )
            .await
            .0,
            409
        );
        assert_eq!(fs::read_to_string(&skill).unwrap(), PROPOSED);
        let (status, next_reversal) = request(
            &router,
            &owner_token,
            Method::POST,
            &newer_revert,
            revert_input.clone(),
        )
        .await;
        assert_eq!(status, 201);
        let (status, applied) = request(
            &router,
            &owner_token,
            Method::POST,
            &format!("{base}/{}/apply", next_reversal["id"].as_str().unwrap()),
            Value::Null,
        )
        .await;
        assert_eq!(status, 200);
        assert_eq!(applied["status"], "applied");
        assert_eq!(applied["revertsProposalId"], accepted["id"]);
        assert_eq!(fs::read_to_string(&skill).unwrap(), ORIGINAL);
        assert_eq!(fs::read_dir(skill.parent().unwrap()).unwrap().count(), 1);
        assert_eq!(
            fs::metadata(&skill).unwrap().permissions().mode() & 0o777,
            0o640
        );
        fs::write(&skill, ORIGINAL).unwrap();
        let (_, symlink_proposal) = propose().await;
        let symlink_apply_url =
            format!("{base}/{}/apply", symlink_proposal["id"].as_str().unwrap());
        let outside = fixture.0.join("outside.md");
        fs::write(&outside, ORIGINAL).unwrap();
        fs::remove_file(&skill).unwrap();
        std::os::unix::fs::symlink(&outside, &skill).unwrap();
        assert_eq!(
            request(&router, &owner_token, Method::GET, &skill_url, Value::Null)
                .await
                .0,
            409
        );
        assert_eq!(
            request(
                &router,
                &owner_token,
                Method::POST,
                &symlink_apply_url,
                Value::Null
            )
            .await
            .0,
            409
        );
        assert_eq!(fs::read_to_string(&outside).unwrap(), ORIGINAL);
        auth.shutdown().await.unwrap();
    }
}
