use crate::services::email::{EmailService, outlook::DraftApproval, service::Error};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};

fn field<'a>(input: &'a Value, key: &str) -> Result<&'a str, Error> {
    input[key]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| format!("Missing draft {key}").into())
}

fn validate_patch(patch: &Value) -> Result<(), Error> {
    let fields = patch.as_object().ok_or("Expected draft fields")?;
    if fields.is_empty() {
        return Err("No draft changes".into());
    }
    for (key, value) in fields {
        match key.as_str() {
            "html" if value.is_boolean() && patch["body"].is_string() => (),
            "body" if value.is_string() && patch["html"].is_boolean() => (),
            "subject" if value.is_string() => (),
            "to" | "cc" | "bcc" => {
                let addresses = value.as_str().ok_or("Invalid recipients")?;
                for address in addresses
                    .split([',', ';'])
                    .map(str::trim)
                    .filter(|a| !a.is_empty())
                {
                    if !address.split_once('@').is_some_and(|(local, domain)| {
                        !local.is_empty() && !domain.is_empty() && !domain.contains('@')
                    }) || address.contains(['<', '>'])
                        || address.chars().any(|c| c.is_whitespace() || c.is_control())
                    {
                        return Err("Enter email addresses separated by commas.".into());
                    }
                }
            }
            _ => return Err("Invalid draft field".into()),
        }
    }
    Ok(())
}

pub(super) async fn handle(
    email: &EmailService,
    owner: &str,
    input: &Value,
) -> Result<Value, Error> {
    let account_id = field(input, "accountId")?;
    let id = field(input, "id")?;
    let action = field(input, "action")?;
    let account = email
        .get_account(Some(owner), account_id)
        .await?
        .ok_or("Account not found")?;
    let snapshot = email.review_draft(owner, &account, id).await?;
    if action == "review" {
        return Ok(snapshot);
    }
    if snapshot["changeKey"] != input["changeKey"] {
        return Err("This draft has changed. Reopen it before continuing.".into());
    }
    let mut args = json!({"accountId":account_id,"id":id});
    match action {
        "save" => {
            validate_patch(&input["patch"])?;
            args["patch"] = input["patch"].clone();
            email
                .mail_operation(owner, "email_draft_update", &args, Some(&account), None)
                .await
        }
        "add" => {
            let bytes = STANDARD.decode(field(input, "content")?)?;
            let result = email
                .write_target(Some(owner), Some(account_id), Some(&account))
                .await?
                .add_attachment(id, field(input, "name")?, bytes)
                .await?;
            Ok(result)
        }
        "remove" => {
            let file = field(input, "attachmentId")?;
            if !snapshot["attachments"].as_array().is_some_and(|items| {
                items
                    .iter()
                    .any(|a| a["id"] == file && a["isInline"] != true)
            }) {
                return Err("Attachment not found".into());
            }
            args["attachmentId"] = json!(file);
            email
                .mail_operation(
                    owner,
                    "email_draft_attachment_remove",
                    &args,
                    Some(&account),
                    None,
                )
                .await
        }
        "send" => {
            // A direct, authenticated user action must match exactly what the editor displayed.
            if input["review"] != snapshot || input["from"] != account.email {
                return Err("Review the current draft and mailbox before sending.".into());
            }
            let approval = DraftApproval {
                snapshot: &snapshot,
                authorize: Box::pin(async {
                    email
                        .get_account(Some(owner), account_id)
                        .await
                        .is_ok_and(|current| current.as_ref() == Some(&account))
                }),
            };
            email
                .mail_operation(
                    owner,
                    "email_draft_send",
                    &args,
                    Some(&account),
                    Some(approval),
                )
                .await
        }
        _ => Err("Unknown draft action".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn editor_accepts_partial_changes_and_clearing_copy_recipients() {
        assert!(
            validate_patch(
                &json!({"subject":"Update","cc":"","bcc":"a@example.test; b@example.test"})
            )
            .is_ok()
        );
        assert!(validate_patch(&json!({"body":"<p>Text</p>","html":true})).is_ok());
    }
    #[test]
    fn editor_rejects_ambiguous_or_unrelated_changes() {
        for value in [
            json!({}),
            json!({"to":"Name <a@example.test>"}),
            json!({"body":"text"}),
            json!({"includeSignature":true}),
            json!({"bcc":null}),
        ] {
            assert!(validate_patch(&value).is_err());
        }
    }
}
