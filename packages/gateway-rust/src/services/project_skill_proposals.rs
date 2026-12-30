//! Explicit owner review of changes to existing project-local skills.
pub(crate) mod validation;

use std::{io, path::Path};

use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::{projects::ProjectService, sessions::SessionService};
use crate::{
    db::identifiers::uuidv7,
    integrations::skills::{filesystem::Directory, parse_frontmatter},
    security::path_guard::PathGuard,
};

const MAX_BYTES: usize = 24 * 1024;
const SKILL_FILE: &str = "SKILL.md";
const SUMMARY: &str =
    "id, skill_id, source_session_id, base_digest, status, created_at, resolved_at, requires_test";
const PUBLIC_SOURCE: &str =
    "NOT EXISTS (SELECT 1 FROM sessions s WHERE s.id=source_session_id AND s.isolated_context=1)";

#[derive(Debug)]
pub enum ProposalError {
    Missing,
    Invalid(&'static str),
    Conflict(&'static str),
    Database(rusqlite::Error),
    Storage(io::Error),
}

impl From<rusqlite::Error> for ProposalError {
    fn from(error: rusqlite::Error) -> Self {
        Self::Database(error)
    }
}
impl From<io::Error> for ProposalError {
    fn from(error: io::Error) -> Self {
        Self::Storage(error)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateProposal {
    pub(crate) skill_id: String,
    pub(crate) source_session_id: String,
    pub(crate) base_digest: String,
    pub(crate) after_content: String,
}

#[derive(Clone, Copy)]
pub(crate) enum ProposalAuthor {
    Owner,
    Jait,
}

struct Proposal {
    summary: Value,
    reverts_proposal_id: Option<String>,
    publication_order: Option<i64>,
    before_content: String,
    after_content: String,
    project_root: String,
}

impl Proposal {
    fn requires_test(&self) -> bool {
        self.summary["testRequired"] == true
    }

    fn into_json(self) -> Value {
        let mut result = self.summary;
        result["beforeContent"] = json!(self.before_content);
        result["afterContent"] = json!(self.after_content);
        if let Some(id) = self.reverts_proposal_id {
            result["revertsProposalId"] = json!(id);
        }
        result
    }
}

fn summary(row: &rusqlite::Row<'_>) -> rusqlite::Result<Value> {
    Ok(json!({
        "id": row.get::<_, String>(0)?,
        "skillId": row.get::<_, String>(1)?,
        "sourceSessionId": row.get::<_, String>(2)?,
        "baseDigest": row.get::<_, String>(3)?,
        "status": row.get::<_, String>(4)?,
        "createdAt": row.get::<_, String>(5)?,
        "resolvedAt": row.get::<_, Option<String>>(6)?,
        "testRequired": row.get::<_, bool>(7)?,
    }))
}

fn record(db: &Connection, project: &str, id: &str) -> Result<Proposal, ProposalError> {
    let mut proposal = db
        .query_row(
            &format!(
                "SELECT {SUMMARY}, before_content, after_content, project_root,
             reverts_proposal_id, publication_order
             FROM project_skill_proposals
             LEFT JOIN project_skill_proposal_revisions ON proposal_id=id
             WHERE project_id=? AND id=? AND {PUBLIC_SOURCE}"
            ),
            params![project, id],
            |row| {
                Ok(Proposal {
                    summary: summary(row)?,
                    before_content: row.get(8)?,
                    after_content: row.get(9)?,
                    project_root: row.get(10)?,
                    reverts_proposal_id: row.get(11)?,
                    publication_order: row.get(12)?,
                })
            },
        )
        .optional()?
        .ok_or(ProposalError::Missing)?;
    if proposal.requires_test()
        && let Some(result) = validation::review(db, id)?
    {
        proposal.summary["test"] = result;
    }
    Ok(proposal)
}

fn root(db: &Connection, project: &str, owner: &str) -> Result<String, ProposalError> {
    let project = ProjectService::new(db)
        .get(project, Some(owner))?
        .ok_or(ProposalError::Missing)?;
    if project.status.as_deref() != Some("active")
        || !matches!(project.node_id.as_deref(), None | Some("gateway"))
    {
        return Err(ProposalError::Invalid(
            "Skill proposals require an active local project",
        ));
    }
    project
        .root_path
        .filter(|root| Path::new(root).is_absolute())
        .ok_or(ProposalError::Invalid(
            "The project needs its own local directory",
        ))
}

fn directory(root: &str, skill: &str) -> Result<Directory, ProposalError> {
    if skill.is_empty()
        || skill.len() > 128
        || !skill
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        return Err(ProposalError::Invalid("Invalid skill ID"));
    }
    let root = Path::new(root);
    PathGuard::new(root, &[], true)?
        .validate_with_symlink_check(&format!(".jait/skills/{skill}/{SKILL_FILE}"))
        .map_err(|_| ProposalError::Invalid("The skill path is outside the project boundary"))?;
    Ok(Directory::open(root)?
        .child(".jait", false)?
        .child("skills", false)?
        .child(skill, false)?)
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn snapshot(directory: &Directory) -> Result<(String, String), ProposalError> {
    let bytes = directory.read_single_link(SKILL_FILE, MAX_BYTES)?;
    let digest = digest(&bytes);
    let content = String::from_utf8(bytes)
        .map_err(|_| ProposalError::Invalid("The skill file must be UTF-8"))?;
    Ok((digest, content))
}

pub fn load_skill(
    db: &Connection,
    project: &str,
    owner: &str,
    skill: &str,
) -> Result<Value, ProposalError> {
    let (digest, content) = snapshot(&directory(&root(db, project, owner)?, skill)?)?;
    Ok(json!({"digest":digest,"content":content}))
}

pub fn list(db: &Connection, project: &str, owner: &str) -> Result<Value, ProposalError> {
    root(db, project, owner)?;
    let proposals = db.prepare(&format!("SELECT {SUMMARY} FROM project_skill_proposals WHERE project_id=? AND {PUBLIC_SOURCE} ORDER BY status IN ('pending', 'applying') DESC, id DESC LIMIT 100"))?
        .query_map([project], summary)?.collect::<Result<Vec<_>, _>>()?;
    Ok(json!({"proposals":proposals}))
}

pub fn get(db: &Connection, project: &str, owner: &str, id: &str) -> Result<Value, ProposalError> {
    root(db, project, owner)?;
    Ok(record(db, project, id)?.into_json())
}

pub(crate) fn create(
    db: &Connection,
    project: &str,
    owner: &str,
    input: CreateProposal,
    author: ProposalAuthor,
) -> Result<Value, ProposalError> {
    let transaction = Transaction::new_unchecked(db, TransactionBehavior::Immediate)?;
    create_in_transaction(transaction, project, owner, input, author)
}

pub(crate) fn create_in_transaction(
    transaction: Transaction<'_>,
    project: &str,
    owner: &str,
    input: CreateProposal,
    author: ProposalAuthor,
) -> Result<Value, ProposalError> {
    check_content(&input.after_content)?;
    let root = root(&transaction, project, owner)?;
    check_source(&transaction, project, owner, &input.source_session_id)?;
    let (digest, content) = snapshot(&directory(&root, &input.skill_id)?)?;
    check_base(&digest, &input.base_digest)?;
    insert_proposal(
        transaction,
        project,
        &root,
        input,
        content,
        None,
        matches!(author, ProposalAuthor::Jait),
    )
}

pub fn prepare_revert(
    db: &Connection,
    project: &str,
    owner: &str,
    original_id: &str,
    source_session_id: String,
) -> Result<Value, ProposalError> {
    let transaction = Transaction::new_unchecked(db, TransactionBehavior::Immediate)?;
    let root = root(&transaction, project, owner)?;
    check_source(&transaction, project, owner, &source_session_id)?;
    let original = record(&transaction, project, original_id)?;
    check_current_revision(&transaction, project, &original, None)?;
    let directory = proposal_directory(&root, &original)?;
    let (digest, content) = snapshot(&directory)?;
    if content != original.after_content {
        return Err(revert_conflict());
    }
    check_content(&original.before_content)?;
    let input = CreateProposal {
        skill_id: original.summary["skillId"]
            .as_str()
            .unwrap_or_default()
            .into(),
        source_session_id,
        base_digest: digest,
        after_content: original.before_content,
    };
    insert_proposal(
        transaction,
        project,
        &root,
        input,
        content,
        Some(original_id),
        false,
    )
}

fn check_content(content: &str) -> Result<(), ProposalError> {
    if content.len() > MAX_BYTES || content.contains('\0') {
        return Err(ProposalError::Invalid(
            "The proposed skill must be valid text, up to 24 KiB",
        ));
    }
    let frontmatter = parse_frontmatter(content)
        .map_err(|_| ProposalError::Invalid("The skill needs valid frontmatter"))?;
    if [frontmatter.name, frontmatter.description]
        .iter()
        .any(|field| field.as_ref().is_none_or(|value| value.trim().is_empty()))
    {
        return Err(ProposalError::Invalid(
            "The skill needs a name and a description",
        ));
    }
    Ok(())
}

fn check_source(
    db: &Connection,
    project: &str,
    owner: &str,
    source: &str,
) -> Result<(), ProposalError> {
    let sessions = SessionService::new(db);
    if sessions
        .get(source, Some(owner))?
        .is_none_or(|session| session.project_id.as_deref() != Some(project))
        || sessions.isolated_context(source)?
    {
        return Err(ProposalError::Invalid(
            "Select a source chat from this project",
        ));
    }
    Ok(())
}

fn insert_proposal(
    transaction: Transaction<'_>,
    project: &str,
    root: &str,
    input: CreateProposal,
    content: String,
    reverts: Option<&str>,
    requires_test: bool,
) -> Result<Value, ProposalError> {
    if content == input.after_content {
        return Err(ProposalError::Invalid("The proposed skill is unchanged"));
    }
    let existing: Option<String> = transaction
        .query_row(
            "SELECT id FROM project_skill_proposals
         LEFT JOIN project_skill_proposal_revisions ON proposal_id=id
         WHERE project_id=? AND skill_id=? AND source_session_id=? AND base_digest=?
           AND after_content=? AND status IN ('pending', 'applying') AND reverts_proposal_id IS ?
           AND requires_test>=?
         ORDER BY requires_test DESC LIMIT 1",
            params![
                project,
                input.skill_id,
                input.source_session_id,
                input.base_digest,
                input.after_content,
                reverts,
                requires_test,
            ],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(id) = existing {
        return Ok(record(&transaction, project, &id)?.into_json());
    }
    let pending: u32 = transaction.query_row(
        "SELECT COUNT(*) FROM project_skill_proposals WHERE project_id=? AND status IN ('pending', 'applying')",
        [project], |row| row.get(0),
    )?;
    if pending >= 40 {
        return Err(ProposalError::Conflict(
            "Review an existing skill proposal before creating more",
        ));
    }
    let id = uuidv7().to_string();
    transaction.execute(
        "INSERT INTO project_skill_proposals (id, project_id, project_root, skill_id, source_session_id, base_digest, before_content, after_content, status, created_at, requires_test) VALUES (?, ?, ?, ?, ?, ?, ?, ?, 'pending', strftime('%Y-%m-%dT%H:%M:%fZ','now'), ?)",
        params![id, project, root, input.skill_id, input.source_session_id, input.base_digest, content, input.after_content, requires_test],
    )?;
    if let Some(original) = reverts {
        transaction.execute(
            "INSERT INTO project_skill_proposal_revisions (proposal_id, reverts_proposal_id) VALUES (?, ?)",
            params![id, original],
        )?;
    }
    let proposal = record(&transaction, project, &id)?;
    transaction.commit()?;
    Ok(proposal.into_json())
}

pub fn decide(
    db: &Connection,
    project: &str,
    owner: &str,
    id: &str,
    apply: bool,
) -> Result<Value, ProposalError> {
    let transaction = Transaction::new_unchecked(db, TransactionBehavior::Immediate)?;
    let root = root(&transaction, project, owner)?;
    let proposal = record(&transaction, project, id)?;
    let status = if apply { "applied" } else { "rejected" };
    if proposal.summary["status"] == status {
        return Ok(proposal.into_json());
    }
    match (apply, proposal.summary["status"].as_str()) {
        (false, Some("pending")) => return finish(transaction, project, id, status),
        (true, Some("pending")) => {
            check_revert(&transaction, project, owner, &proposal)?;
            let directory = proposal_directory(&root, &proposal)?;
            check_base(
                &snapshot(&directory)?.0,
                proposal.summary["baseDigest"].as_str().unwrap_or_default(),
            )?;
            validation::require_passed(&transaction, project, owner, &proposal, &directory)?;
            // Commit the approval before publishing. Retrying can recover a
            // process interruption between publishing and recording success.
            transaction.execute(
                "UPDATE project_skill_proposals SET status='applying' WHERE project_id=? AND id=?",
                params![project, id],
            )?;
        }
        (true, Some("applying")) => (),
        _ => {
            return Err(ProposalError::Conflict(
                "The proposal already has a review decision",
            ));
        }
    }
    transaction.commit()?;

    let transaction = Transaction::new_unchecked(db, TransactionBehavior::Immediate)?;
    let project_root = self::root(&transaction, project, owner)?;
    let proposal = record(&transaction, project, id)?;
    match proposal.summary["status"].as_str() {
        Some("applied") => return Ok(proposal.into_json()),
        Some("applying") => (),
        _ => return Err(ProposalError::Conflict("The proposal decision changed")),
    }
    let result = check_revert(&transaction, project, owner, &proposal)
        .and_then(|()| publish(&transaction, project, owner, &project_root, &proposal));
    let directory = match result {
        Ok(directory) => directory,
        Err(error) => {
            transaction.execute(
                "UPDATE project_skill_proposals SET status='pending' WHERE project_id=? AND id=?",
                params![project, id],
            )?;
            transaction.commit()?;
            return Err(error);
        }
    };
    // The directory entry must be durable before committing the database
    // decision. A sync error leaves the previous 'applying' state retryable.
    directory.sync()?;
    transaction.execute(
        "INSERT INTO project_skill_proposal_revisions (proposal_id, publication_order)
         VALUES (?, (SELECT COALESCE(MAX(publication_order), 0) + 1
                     FROM project_skill_proposal_revisions))
         ON CONFLICT(proposal_id) DO UPDATE SET publication_order=excluded.publication_order",
        [id],
    )?;
    finish(transaction, project, id, status)
}

fn revert_conflict() -> ProposalError {
    ProposalError::Conflict("The applied skill revision is no longer current")
}

fn check_current_revision(
    db: &Connection,
    project: &str,
    original: &Proposal,
    reversal: Option<&str>,
) -> Result<(), ProposalError> {
    if original.summary["status"] != "applied" {
        return Err(ProposalError::Conflict(
            "Only an applied proposal can be reversed",
        ));
    }
    let resolved_at = original.summary["resolvedAt"].as_str();
    if original.publication_order.is_none() && resolved_at.is_none() {
        return Err(revert_conflict());
    }
    let superseded: bool = db.query_row(
        "SELECT EXISTS(
           SELECT 1 FROM project_skill_proposals
           LEFT JOIN project_skill_proposal_revisions ON proposal_id=id
           WHERE project_id=?1 AND skill_id=?2 AND id!=?3
             AND ((status='applying' AND id IS NOT ?4)
               OR (status='applied' AND (
                 publication_order > ?5
                 OR (?5 IS NULL AND publication_order IS NOT NULL)
                 OR (publication_order IS NULL AND (resolved_at IS NULL OR resolved_at >= ?6))
               )))
         )",
        params![
            project,
            original.summary["skillId"].as_str(),
            original.summary["id"].as_str(),
            reversal,
            original.publication_order,
            resolved_at,
        ],
        |row| row.get(0),
    )?;
    if superseded {
        return Err(revert_conflict());
    }
    Ok(())
}

fn check_revert(
    db: &Connection,
    project: &str,
    owner: &str,
    proposal: &Proposal,
) -> Result<(), ProposalError> {
    let Some(original) = &proposal.reverts_proposal_id else {
        return Ok(());
    };
    check_source(
        db,
        project,
        owner,
        proposal.summary["sourceSessionId"]
            .as_str()
            .unwrap_or_default(),
    )?;
    let original = record(db, project, original)?;
    check_current_revision(db, project, &original, proposal.summary["id"].as_str())?;
    if original.project_root != proposal.project_root
        || original.summary["skillId"] != proposal.summary["skillId"]
        || original.after_content != proposal.before_content
        || original.before_content != proposal.after_content
    {
        return Err(revert_conflict());
    }
    Ok(())
}

fn finish(
    transaction: Transaction<'_>,
    project: &str,
    id: &str,
    status: &str,
) -> Result<Value, ProposalError> {
    transaction.execute(
        "UPDATE project_skill_proposals SET status=?, resolved_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE project_id=? AND id=?",
        params![status, project, id],
    )?;
    let proposal = record(&transaction, project, id)?;
    transaction.commit()?;
    Ok(proposal.into_json())
}

fn proposal_directory(root: &str, proposal: &Proposal) -> Result<Directory, ProposalError> {
    if root != proposal.project_root {
        return Err(ProposalError::Conflict("The project directory changed"));
    }
    directory(
        root,
        proposal.summary["skillId"].as_str().unwrap_or_default(),
    )
}

fn check_base(current: &str, expected: &str) -> Result<(), ProposalError> {
    if current != expected {
        return Err(ProposalError::Conflict(
            "The skill changed. Reload it before submitting or applying a proposal",
        ));
    }
    Ok(())
}

fn publish(
    db: &Connection,
    project: &str,
    owner: &str,
    root: &str,
    proposal: &Proposal,
) -> Result<Directory, ProposalError> {
    let directory = proposal_directory(root, proposal)?;
    let (digest, content) = snapshot(&directory)?;
    if content == proposal.after_content {
        return Ok(directory);
    }
    let expected = proposal.summary["baseDigest"].as_str().unwrap_or_default();
    check_base(&digest, expected)?;
    validation::require_passed(db, project, owner, proposal, &directory)?;
    let stage_name = format!(".proposal-{}", uuidv7());
    let staging = directory.create_child(&stage_name)?;
    let result = match directory.stage_replacement(
        SKILL_FILE,
        &staging,
        SKILL_FILE,
        proposal.after_content.as_bytes(),
    ) {
        Ok(()) => {
            let result = (|| {
                if !directory.same_as(&proposal_directory(root, proposal)?)? {
                    return Err(ProposalError::Conflict("The skill directory changed"));
                }
                check_base(&snapshot(&directory)?.0, expected)?;
                validation::require_passed(db, project, owner, proposal, &directory)?;
                staging.publish_replacement(SKILL_FILE, &directory, SKILL_FILE)?;
                Ok(())
            })();
            if result.is_err() {
                let _ = staging.remove_file(SKILL_FILE);
            }
            result
        }
        Err(error) => Err(error.into()),
    };
    let _ = directory.remove_empty_staging(&stage_name, &staging);
    result.map(|()| directory)
}
