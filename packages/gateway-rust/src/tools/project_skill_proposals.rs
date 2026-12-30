//! Read a local skill or stage a change for the project owner's review.
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    db::worker::DatabaseWorker,
    services::{
        project_skill_proposals::{
            self as proposals, CreateProposal, ProposalAuthor, ProposalError,
        },
        sessions::SessionService,
    },
};

pub(crate) const NAME: &str = "skills.propose";
const CHAT_RESULT_LIMIT: usize = 14 * 1024;

pub(crate) fn definition() -> Value {
    json!({
        "name": NAME,
        "description": "Read an existing .jait/skills skill in this chat's project, or submit replacement Markdown for the project owner's review. Publication requires a passing project skill test and owner approval.",
        "source": "builtin",
        "tier": "standard",
        "category": "skills",
        "parameters": {
            "type": "object",
            "required": ["action", "skillId"],
            "additionalProperties": false,
            "properties": {
                "action": {"type": "string", "enum": ["read", "propose"]},
                "skillId": {"type": "string", "description": "Directory name of an existing project-local skill"},
                "baseDigest": {"type": "string", "description": "SHA-256 digest returned by read; required for propose"},
                "afterContent": {"type": "string", "description": "Complete updated SKILL.md, including frontmatter; required for propose", "maxLength": 24576}
            }
        }
    })
}

#[derive(Deserialize)]
#[serde(
    tag = "action",
    rename_all = "snake_case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum Input {
    Read {
        skill_id: String,
    },
    Propose {
        skill_id: String,
        base_digest: String,
        after_content: String,
    },
}

pub(crate) async fn execute(
    db: DatabaseWorker,
    owner: String,
    session_id: String,
    input: Value,
) -> Value {
    let input = match serde_json::from_value::<Input>(input) {
        Ok(input) => input,
        Err(_) => {
            return json!({"ok":false,"message":"Invalid skill proposal input. Read the project skill to get its base digest before proposing."});
        }
    };
    let outcome = db.run(move |db| {
        let result = (|| {
            let project_id = SessionService::new(db)
                .get(&session_id, Some(&owner))?
                .filter(|session| session.status.as_deref() == Some("active"))
                .and_then(|session| session.project_id)
                .ok_or(ProposalError::Invalid("Start from a chat in the project that owns the skill"))?;
            match input {
                Input::Read { skill_id } => {
                    let snapshot = proposals::load_skill(db, &project_id, &owner, &skill_id)?;
                    Ok(read_reply(&skill_id, snapshot))
                }
                Input::Propose { skill_id, base_digest, after_content } => {
                    let proposal = proposals::create(db, &project_id, &owner, CreateProposal {
                        skill_id,
                        source_session_id: session_id,
                        base_digest,
                        after_content,
                    }, ProposalAuthor::Jait)?;
                    Ok(json!({
                        "ok":true,
                        "message":"Skill proposal saved for owner review in Settings → Skills. Run the project skill tests before applying.",
                        "data":{"id":proposal["id"],"projectId":project_id,"skillId":proposal["skillId"],"status":proposal["status"],"testRequired":proposal["testRequired"]},
                    }))
                }
            }
        })();
        Ok::<Result<Value, ProposalError>, _>(result)
    }).await;
    match outcome {
        Ok(Ok(reply)) => reply,
        Ok(Err(ProposalError::Invalid(message) | ProposalError::Conflict(message))) => {
            json!({"ok":false,"message":message})
        }
        Ok(Err(ProposalError::Missing)) => {
            json!({"ok":false,"message":"The project or skill is unavailable"})
        }
        Ok(Err(ProposalError::Storage(_))) => {
            json!({"ok":false,"message":"The project skill could not be accessed safely"})
        }
        _ => json!({"ok":false,"message":"The skill proposal service is unavailable"}),
    }
}

fn read_reply(skill_id: &str, snapshot: Value) -> Value {
    let reply = json!({"ok":true,"message":"Read the current project skill", "data":snapshot});
    if serde_json::to_vec(&reply).is_ok_and(|bytes| bytes.len() < CHAT_RESULT_LIMIT) {
        return reply;
    }
    let path = format!(".jait/skills/{skill_id}/SKILL.md");
    json!({
        "ok":true,
        "message":"The skill exceeds the chat tool output limit. Read the file in sections before proposing a change, or edit and submit it in Settings → Skills.",
        "data":{"digest":reply["data"]["digest"],"path":path,"contentOmitted":true},
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skill_tool_bounds_escaped_output_and_rejects_rebinding() {
        let small = read_reply("example", json!({"digest":"base","content":"small"}));
        assert_eq!(small["data"]["content"], "small");
        let large = read_reply(
            "example",
            json!({"digest":"base","content":"\"".repeat(8000)}),
        );
        assert_eq!(large["data"]["digest"], "base");
        assert_eq!(large["data"]["path"], ".jait/skills/example/SKILL.md");
        assert!(large["data"].get("content").is_none());
        assert!(
            serde_json::from_value::<Input>(
                json!({"action":"read","skillId":"example","projectId":"other"})
            )
            .is_err()
        );
        assert!(
            serde_json::from_value::<Input>(json!({"action":"apply","skillId":"example"})).is_err()
        );
    }
}
