//! Candidate-bound tests for pending Jait skill proposals.
use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use super::{
    Connection, Directory, OptionalExtension, Proposal, ProposalError, Transaction,
    TransactionBehavior, Value, check_base, check_source, digest, json, params, proposal_directory,
    record, root, snapshot, uuidv7,
};
use crate::{
    services::{
        jait_llm::{
            JaitLlmConfig, ResolveJaitLlmOptions, ResolvedJaitLlmConfig, resolve_jait_llm_config,
        },
        jait_models::JaitBackend,
        projects::local_execution_allowed,
        users::{UserService, UserSettings},
    },
    tools::{project_skill_proposals, tool_names::is_tool_disabled},
};

const FIXTURE_FILE: &str = "tests.json";
const MAX_FIXTURE_BYTES: usize = 16 * 1024;
const MAX_CASES: usize = 4;
pub(crate) const MAX_OUTPUT_BYTES: usize = 2 * 1024;
const TEST_REQUIRED: ProposalError = ProposalError::Conflict(
    "Run passing project skill tests on this exact revision before applying",
);
const STALE_RUN: ProposalError = ProposalError::Conflict("The skill test inputs or run changed");

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Suite {
    cases: Vec<Case>,
}

#[derive(Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
    Fix,
    Regression,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Case {
    pub(crate) name: String,
    kind: Kind,
    pub(crate) prompt: String,
    pub(crate) expected_output: String,
}

#[derive(Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Outcome {
    Passed,
    Failed,
    Unavailable,
}

#[derive(Serialize)]
pub(crate) struct CaseResult {
    pub(crate) name: String,
    pub(crate) outcome: Outcome,
}

#[derive(Clone)]
pub(crate) struct TestRun {
    owner: String,
    project: String,
    proposal: String,
    pub(crate) id: String,
    candidate_digest: String,
    fixture_digest: String,
    requested_model: String,
    case_count: usize,
}

pub(crate) struct PreparedRun {
    pub(crate) run: TestRun,
    pub(crate) candidate: String,
    pub(crate) model: ResolvedJaitLlmConfig,
    pub(crate) cases: Vec<Case>,
}

fn read_fixture(directory: &Directory) -> Result<Vec<u8>, ProposalError> {
    directory
        .read_single_link(FIXTURE_FILE, MAX_FIXTURE_BYTES)
        .map_err(|_| ProposalError::Conflict("The skill needs a safe project tests.json file"))
}

fn cases(bytes: &[u8]) -> Result<Vec<Case>, ProposalError> {
    let invalid = || {
        ProposalError::Invalid(
            "Skill tests need fix and regression cases with distinct names and prompts and an expected output for each",
        )
    };
    let Suite { cases } = serde_json::from_slice(bytes).map_err(|_| invalid())?;
    if cases.len() > MAX_CASES
        || !cases.iter().any(|case| case.kind == Kind::Fix)
        || !cases.iter().any(|case| case.kind == Kind::Regression)
    {
        return Err(invalid());
    }
    let mut names = HashSet::new();
    let mut prompts = HashSet::new();
    for case in &cases {
        if case.name.trim().is_empty()
            || case.name.len() > 100
            || !names.insert(case.name.trim())
            || case.prompt.trim().is_empty()
            || case.prompt.len() > 3 * 1024
            || !prompts.insert(case.prompt.trim())
            || case.expected_output.trim().is_empty()
            || case.expected_output.len() > MAX_OUTPUT_BYTES
        {
            return Err(invalid());
        }
    }
    Ok(cases)
}

fn inputs(
    db: &Connection,
    project: &str,
    owner: &str,
    id: &str,
) -> Result<(Proposal, Vec<u8>, UserSettings), ProposalError> {
    let root = root(db, project, owner)?;
    let proposal = record(db, project, id)?;
    if !proposal.requires_test() || proposal.summary["status"] != "pending" {
        return Err(ProposalError::Conflict(
            "Select a pending skill proposal that requires a test",
        ));
    }
    check_source(
        db,
        project,
        owner,
        proposal.summary["sourceSessionId"]
            .as_str()
            .unwrap_or_default(),
    )?;
    let settings = UserService::new(db).get_settings(owner)?;
    if !local_execution_allowed(db, owner, Some(project))?
        || is_tool_disabled(
            project_skill_proposals::NAME,
            &settings.disabled_tools.iter().cloned().collect(),
        )
    {
        return Err(ProposalError::Conflict(
            "Skill tests require enabled skill proposals in an owned local project",
        ));
    }
    let directory = proposal_directory(&root, &proposal)?;
    check_base(
        &snapshot(&directory)?.0,
        proposal.summary["baseDigest"].as_str().unwrap_or_default(),
    )?;
    Ok((proposal, read_fixture(&directory)?, settings))
}

fn resolve_model(
    settings: UserSettings,
    requested: &str,
) -> Result<ResolvedJaitLlmConfig, ProposalError> {
    resolve_jait_llm_config(ResolveJaitLlmOptions {
        config: &JaitLlmConfig::from_environment(),
        api_keys: &settings.api_keys.into_iter().collect(),
        requested_model: Some(requested),
        jait_backend: JaitBackend::parse(&settings.jait_backend),
        strict_model: true,
    })
    .map_err(|_| ProposalError::Invalid("Choose a model configured on your Jait backend"))
}

pub(crate) fn begin(
    db: &Connection,
    project: String,
    owner: String,
    proposal: String,
    requested_model: String,
) -> Result<PreparedRun, ProposalError> {
    if requested_model.trim().is_empty() || requested_model.len() > 256 {
        return Err(ProposalError::Invalid(
            "Choose a model configured on your Jait backend",
        ));
    }
    let transaction = Transaction::new_unchecked(db, TransactionBehavior::Immediate)?;
    let (candidate, fixture, settings) = inputs(&transaction, &project, &owner, &proposal)?;
    let cases = cases(&fixture)?;
    let model = resolve_model(settings, &requested_model)?;
    let run = TestRun {
        owner,
        project,
        proposal,
        id: uuidv7().to_string(),
        candidate_digest: digest(candidate.after_content.as_bytes()),
        fixture_digest: digest(&fixture),
        requested_model,
        case_count: cases.len(),
    };
    transaction.execute(
        "INSERT INTO project_skill_proposal_tests
           (proposal_id, run_id, candidate_digest, fixture_digest, model, started_at)
         VALUES (?, ?, ?, ?, ?, strftime('%Y-%m-%dT%H:%M:%fZ','now'))
         ON CONFLICT(proposal_id) DO UPDATE SET
           run_id=excluded.run_id, candidate_digest=excluded.candidate_digest,
           fixture_digest=excluded.fixture_digest, model=excluded.model,
           started_at=excluded.started_at, completed_at=NULL, passed=NULL, cases=NULL",
        params![
            run.proposal,
            run.id,
            run.candidate_digest,
            run.fixture_digest,
            run.requested_model
        ],
    )?;
    transaction.commit()?;
    Ok(PreparedRun {
        run,
        candidate: candidate.after_content,
        model,
        cases,
    })
}

impl TestRun {
    pub(crate) fn verify(
        &self,
        db: &Connection,
        model: &ResolvedJaitLlmConfig,
    ) -> Result<(), ProposalError> {
        let pending: bool = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM project_skill_proposal_tests
                           WHERE proposal_id=? AND run_id=? AND completed_at IS NULL)",
            params![self.proposal, self.id],
            |row| row.get(0),
        )?;
        if !pending {
            return Err(STALE_RUN);
        }
        let (candidate, fixture, settings) =
            inputs(db, &self.project, &self.owner, &self.proposal)?;
        let current_model = resolve_model(settings, &self.requested_model)?;
        if self.candidate_digest != digest(candidate.after_content.as_bytes())
            || self.fixture_digest != digest(&fixture)
            || current_model.backend != model.backend
            || current_model.openai_model != model.openai_model
            || current_model.openai_base_url != model.openai_base_url
            || current_model.openai_api_key != model.openai_api_key
        {
            return Err(STALE_RUN);
        }
        Ok(())
    }

    pub(crate) fn finish(
        &self,
        db: &Connection,
        model: &ResolvedJaitLlmConfig,
        cases: Vec<CaseResult>,
    ) -> Result<Value, ProposalError> {
        let transaction = Transaction::new_unchecked(db, TransactionBehavior::Immediate)?;
        self.verify(&transaction, model)?;
        let passed = cases.len() == self.case_count
            && cases.iter().all(|case| case.outcome == Outcome::Passed);
        transaction.execute(
            "UPDATE project_skill_proposal_tests
             SET completed_at=strftime('%Y-%m-%dT%H:%M:%fZ','now'), passed=?, cases=?
             WHERE proposal_id=? AND run_id=?",
            params![passed, json!(cases).to_string(), self.proposal, self.id],
        )?;
        let detail = record(&transaction, &self.project, &self.proposal)?.into_json();
        transaction.commit()?;
        Ok(detail)
    }
}

pub(super) fn require_passed(
    db: &Connection,
    project: &str,
    owner: &str,
    proposal: &Proposal,
    directory: &Directory,
) -> Result<(), ProposalError> {
    if !proposal.requires_test() {
        return Ok(());
    }
    check_source(
        db,
        project,
        owner,
        proposal.summary["sourceSessionId"]
            .as_str()
            .unwrap_or_default(),
    )?;
    if !local_execution_allowed(db, owner, Some(project))? {
        return Err(ProposalError::Conflict(
            "The skill project can no longer publish locally",
        ));
    }
    let fixture = read_fixture(directory).map_err(|_| TEST_REQUIRED)?;
    let passed: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM project_skill_proposal_tests
                       WHERE proposal_id=? AND passed=1 AND candidate_digest=? AND fixture_digest=?)",
        params![proposal.summary["id"].as_str(), digest(proposal.after_content.as_bytes()), digest(&fixture)],
        |row| row.get(0),
    )?;
    if !passed {
        return Err(TEST_REQUIRED);
    }
    Ok(())
}

pub(super) fn review(db: &Connection, id: &str) -> rusqlite::Result<Option<Value>> {
    db.query_row(
        "SELECT candidate_digest, fixture_digest, model, started_at, completed_at, passed, cases
         FROM project_skill_proposal_tests WHERE proposal_id=?",
        [id],
        |row| {
            let status = match row.get::<_, Option<bool>>(5)? {
                None => "unverified",
                Some(false) => "failed",
                Some(true) => "passed",
            };
            let cases = row.get::<_, Option<String>>(6)?;
            Ok(json!({
                "status": status,
                "candidateDigest": row.get::<_, String>(0)?,
                "fixtureDigest": row.get::<_, String>(1)?,
                "model": row.get::<_, String>(2)?,
                "startedAt": row.get::<_, String>(3)?,
                "completedAt": row.get::<_, Option<String>>(4)?,
                "cases": cases.as_deref().and_then(|value| serde_json::from_str::<Value>(value).ok()),
            }))
        },
    ).optional()
}
