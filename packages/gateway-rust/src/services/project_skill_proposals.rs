//! Explicit owner review of changes to existing project-local skills.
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
    "id, skill_id, source_session_id, base_digest, status, created_at, resolved_at";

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

struct Proposal {
    summary: Value,
    before_content: String,
    after_content: String,
    project_root: String,
}

impl Proposal {
    fn into_json(self) -> Value {
        let mut result = self.summary;
        result["beforeContent"] = json!(self.before_content);
        result["afterContent"] = json!(self.after_content);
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
    }))
}

fn record(db: &Connection, project: &str, id: &str) -> Result<Proposal, ProposalError> {
    db.query_row(
        &format!("SELECT {SUMMARY}, before_content, after_content, project_root FROM project_skill_proposals WHERE project_id=? AND id=?"),
        params![project, id],
        |row| Ok(Proposal {
            summary: summary(row)?,
            before_content: row.get(7)?,
            after_content: row.get(8)?,
            project_root: row.get(9)?,
        }),
    )
    .optional()?
    .ok_or(ProposalError::Missing)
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

fn snapshot(directory: &Directory) -> Result<(String, String), ProposalError> {
    let bytes = directory.read_single_link(SKILL_FILE, MAX_BYTES)?;
    let digest = format!("{:x}", Sha256::digest(&bytes));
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
    let proposals = db.prepare(&format!("SELECT {SUMMARY} FROM project_skill_proposals WHERE project_id=? ORDER BY status IN ('pending', 'applying') DESC, id DESC LIMIT 100"))?
        .query_map([project], summary)?.collect::<Result<Vec<_>, _>>()?;
    Ok(json!({"proposals":proposals}))
}

pub fn get(db: &Connection, project: &str, owner: &str, id: &str) -> Result<Value, ProposalError> {
    root(db, project, owner)?;
    Ok(record(db, project, id)?.into_json())
}

pub fn create(
    db: &Connection,
    project: &str,
    owner: &str,
    input: CreateProposal,
) -> Result<Value, ProposalError> {
    if input.after_content.len() > MAX_BYTES || input.after_content.contains('\0') {
        return Err(ProposalError::Invalid(
            "The proposed skill must be valid text, up to 24 KiB",
        ));
    }
    let frontmatter = parse_frontmatter(&input.after_content)
        .map_err(|_| ProposalError::Invalid("The skill needs valid frontmatter"))?;
    if [frontmatter.name, frontmatter.description]
        .iter()
        .any(|field| field.as_ref().is_none_or(|value| value.trim().is_empty()))
    {
        return Err(ProposalError::Invalid(
            "The skill needs a name and a description",
        ));
    }
    let transaction = Transaction::new_unchecked(db, TransactionBehavior::Immediate)?;
    let root = root(&transaction, project, owner)?;
    if SessionService::new(&transaction)
        .get(&input.source_session_id, Some(owner))?
        .is_none_or(|session| session.project_id.as_deref() != Some(project))
    {
        return Err(ProposalError::Invalid(
            "Select a source chat from this project",
        ));
    }
    let (digest, content) = snapshot(&directory(&root, &input.skill_id)?)?;
    check_base(&digest, &input.base_digest)?;
    if content == input.after_content {
        return Err(ProposalError::Invalid("The proposed skill is unchanged"));
    }
    let existing: Option<String> = transaction.query_row(
        "SELECT id FROM project_skill_proposals WHERE project_id=? AND skill_id=? AND source_session_id=? AND base_digest=? AND after_content=? AND status IN ('pending', 'applying') LIMIT 1",
        params![project, input.skill_id, input.source_session_id, input.base_digest, input.after_content],
        |row| row.get(0),
    ).optional()?;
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
        "INSERT INTO project_skill_proposals (id, project_id, project_root, skill_id, source_session_id, base_digest, before_content, after_content, status, created_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, 'pending', strftime('%Y-%m-%dT%H:%M:%fZ','now'))",
        params![id, project, root, input.skill_id, input.source_session_id, digest, content, input.after_content],
    )?;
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
            let directory = proposal_directory(&root, &proposal)?;
            check_base(
                &snapshot(&directory)?.0,
                proposal.summary["baseDigest"].as_str().unwrap_or_default(),
            )?;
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
    let directory = match publish(&project_root, &proposal) {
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
    finish(transaction, project, id, status)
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

fn publish(root: &str, proposal: &Proposal) -> Result<Directory, ProposalError> {
    let directory = proposal_directory(root, proposal)?;
    let (digest, content) = snapshot(&directory)?;
    if content == proposal.after_content {
        return Ok(directory);
    }
    let expected = proposal.summary["baseDigest"].as_str().unwrap_or_default();
    check_base(&digest, expected)?;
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
