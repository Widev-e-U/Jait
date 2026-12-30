use std::time::Duration;

use axum::{extract::Request, response::Response};
use rusqlite::Connection;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::time::{Instant, timeout_at};

use super::{AuthState, ProposalError, auth, proposal_error, response};
use crate::{
    execution::process_runner::ProcessCancellation,
    services::{
        jait_llm::call_skill_test_completion,
        project_skill_proposals::validation::{self, CaseResult, Outcome, PreparedRun},
    },
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    model: String,
}

const SYSTEM: &str = "Run a behavior test of a proposed project skill. Follow the skill in the next message and answer the test case. Return only the answer you would give in that scenario. This run has no tools or access to project files or conversation history.";
// Leave time to record a timeout before the project route's request deadline.
const RUN_BUDGET: Duration = Duration::from_secs(23);

pub(super) async fn dispatch(
    auth: &AuthState,
    request: Request,
    owner: String,
    project: String,
    id: String,
) -> Response {
    let headers = request.headers().clone();
    let body = match auth::parse_body(request.into_body(), &headers).await {
        Ok(body) => body,
        Err(error) => return *error,
    };
    let Ok(input) = serde_json::from_value::<Input>(body) else {
        return response(
            400,
            json!({"error":"Choose a model for the project skill test"}),
        );
    };
    match execute(auth, project, owner, id, input).await {
        Ok(detail) => response(200, detail),
        Err(error) => error,
    }
}

async fn execute(
    auth: &AuthState,
    project: String,
    owner: String,
    id: String,
    input: Input,
) -> Result<Value, Response> {
    let deadline = Instant::now() + RUN_BUDGET;
    let PreparedRun {
        run,
        candidate,
        model,
        cases,
    } = work(auth, move |db| {
        validation::begin(db, project, owner, id, input.model)
    })
    .await?;
    let cancel = ProcessCancellation::default();
    let mut results = Vec::with_capacity(cases.len());
    for case in cases {
        let current = run.clone();
        let config = model.clone();
        work(auth, move |db| current.verify(db, &config)).await?;
        let messages = vec![
            json!({"role":"system","content":SYSTEM}),
            json!({"role":"system","content":candidate}),
            json!({"role":"user","content":case.prompt}),
        ];
        let reply = timeout_at(
            deadline,
            call_skill_test_completion(&model, messages, &run.id, &cancel),
        )
        .await;
        let outcome = match reply {
            Ok(Ok(reply)) if reply.len() <= validation::MAX_OUTPUT_BYTES => {
                if reply.trim() == case.expected_output.trim() {
                    Outcome::Passed
                } else {
                    Outcome::Failed
                }
            }
            _ => Outcome::Unavailable,
        };
        results.push(CaseResult {
            name: case.name,
            outcome,
        });
        if Instant::now() >= deadline {
            break;
        }
    }
    work(auth, move |db| run.finish(db, &model, results)).await
}

async fn work<T: Send + 'static>(
    auth: &AuthState,
    operation: impl FnOnce(&Connection) -> Result<T, ProposalError> + Send + 'static,
) -> Result<T, Response> {
    auth.with_database(move |db| Ok(operation(db)))
        .await
        .map_err(|error| auth::database_failure(&error))?
        .map_err(proposal_error)
}
