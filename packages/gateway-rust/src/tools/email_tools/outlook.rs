//! Fixed Outlook tool definitions. Validate against these local schemas, not
//! the depth-limited copy advertised to a model.
mod rules;

use crate::{services::email::connection::validate_email as address, text::js_trim};
use serde_json::{Value, json};
use std::sync::LazyLock;

pub(crate) struct Spec {
    pub name: &'static str,
    pub success: &'static str,
    pub description: &'static str,
    pub read: bool,
    pub definition: Value,
    validator: jsonschema::Validator,
}
fn object(properties: Value, required: &[&str]) -> Value {
    let mut object = json!({"type":"object","properties":properties,"additionalProperties":false});
    if !required.is_empty() {
        object["required"] = json!(required);
    }
    object
}
fn fields(properties: &mut Value, names: &[&str], schema: Value) {
    for name in names {
        properties[*name] = schema.clone();
    }
}
fn text(min: usize, max: usize) -> Value {
    json!({"type":"string","minLength":min,"maxLength":max})
}
fn importance() -> Value {
    json!({"type":"string","enum":["low","normal","high"]})
}
fn spec(
    name: &'static str,
    description: &'static str,
    risk: &str,
    success: &'static str,
    mut properties: Value,
    required: &[&str],
) -> Spec {
    properties["accountId"] = text(1, 2048);
    let params = object(properties, required);
    let validator = jsonschema::draft7::options()
        .offline()
        .build(&params)
        .expect("fixed Outlook schema");
    let mut definition = json!({"name":name,"tier":"standard","category":"web","source":"builtin",
        "description":description,"risk":risk,"parameters":params});
    if risk == "high" {
        definition["defaultConsentLevel"] = json!("always");
    }
    Spec {
        name,
        description,
        read: risk == "low",
        success,
        definition,
        validator,
    }
}

static TOOLS: LazyLock<Vec<Spec>> = LazyLock::new(|| {
    let id = text(1, 2048);
    let cursor = text(1, 8192);
    let title = text(1, 255);
    let addresses = text(0, 8192);
    let transfer = json!({"type":"string","enum":["move","copy"]});
    let body = text(0, 500_000);
    let mut patch = object(
        json!({"to":addresses,"cc":addresses,"bcc":addresses,"subject":text(0,998),
        "body":body,"html":{"type":"boolean"},"includeSignature":{"type":"boolean",
            "description":"Apply the mailbox's enabled Jait signature to the supplied body. Default false."}}),
        &[],
    );
    patch["minProperties"] = json!(1);
    vec![
        spec(
            "email_folders",
            "List mailbox folders with ids. Outlook supports a parent folder and a page cursor.",
            "low",
            "Folders listed.",
            json!({"parentFolderId":id,"cursor":cursor}),
            &[],
        ),
        spec(
            "email_folder_create",
            "Create a top-level Outlook folder or a subfolder.",
            "medium",
            "Outlook folder created.",
            json!({"name":title,"parentFolderId":id}),
            &["name"],
        ),
        spec(
            "email_folder_rename",
            "Rename an Outlook folder.",
            "medium",
            "Outlook folder renamed.",
            json!({"folderId":id,"name":title}),
            &["folderId", "name"],
        ),
        spec(
            "email_folder_move",
            "Move an Outlook folder and its contents under a different parent.",
            "medium",
            "Outlook folder moved.",
            json!({"folderId":id,"destinationId":id}),
            &["folderId", "destinationId"],
        ),
        spec(
            "email_folder_copy",
            "Copy an Outlook folder and its contents under a different parent.",
            "medium",
            "Outlook folder copied.",
            json!({"folderId":id,"destinationId":id}),
            &["folderId", "destinationId"],
        ),
        spec(
            "email_folder_delete",
            "Delete an Outlook folder and its contents.",
            "high",
            "Outlook folder deleted.",
            json!({"folderId":id}),
            &["folderId"],
        ),
        spec(
            "email_message_transfer",
            "Move or copy one Outlook message. To archive, move it to archive. Returns its new id.",
            "medium",
            "Outlook message transferred.",
            json!({"id":id,"action":transfer,"destinationId":id}),
            &["id", "action", "destinationId"],
        ),
        spec(
            "email_message_transfer_many",
            "Move or copy up to ten specific messages in order. Stops at the first unconfirmed transfer.",
            "medium",
            "Outlook messages transferred.",
            json!({"ids":{"type":"array","minItems":1,"maxItems":10,"uniqueItems":true,"items":id},"action":transfer,"destinationId":id}),
            &["ids", "action", "destinationId"],
        ),
        spec(
            "email_message_state",
            "Update the read state, importance or follow-up flag of an Outlook message.",
            "medium",
            "Outlook message updated.",
            json!({"id":id,"isRead":{"type":"boolean"},"importance":importance(),
                "flagStatus":{"type":"string","enum":["flagged","complete","notFlagged"]}}),
            &["id"],
        ),
        spec(
            "email_conversation_draft",
            "Save an unsent reply, reply-all or forward. Only forwards need recipients. Use two or more lines for a nonempty comment.",
            "medium",
            "Outlook conversation draft saved.",
            json!({"id":id,"action":{"type":"string","enum":["reply","replyAll","forward"]},"comment":body,"to":addresses}),
            &["id", "action"],
        ),
        spec(
            "email_draft_update",
            "Edit an Outlook draft in place. Omitted fields stay unchanged. Set patch.includeSignature to add the saved Jait signature to the supplied body. Preserve quoted history.",
            "medium",
            "Outlook draft updated.",
            json!({"id":id,"patch":patch}),
            &["id", "patch"],
        ),
        spec(
            "email_draft_send",
            "Send an Outlook draft to its current recipients with all attachments.",
            "high",
            "Outlook accepted the draft for sending.",
            json!({"id":id}),
            &["id"],
        ),
        spec(
            "email_attachments",
            "List attachments on an Outlook message.",
            "low",
            "Outlook attachments listed.",
            json!({"id":id,"cursor":cursor}),
            &["id"],
        ),
        spec(
            "email_draft_attachment_remove",
            "Remove an attachment from an unsent Outlook draft.",
            "medium",
            "Outlook draft attachment removed.",
            json!({"id":id,"attachmentId":id}),
            &["id", "attachmentId"],
        ),
        spec(
            "email_rules",
            "List Outlook inbox rules, their conditions, exceptions, order and enabled state.",
            "low",
            "Outlook inbox rules listed.",
            json!({"cursor":cursor}),
            &[],
        ),
        spec(
            "email_rule_create",
            "Create an Outlook rule for future mail. Empty conditions match every incoming message.",
            "high",
            "Outlook inbox rule created.",
            json!({"rule":rules::schema(false)}),
            &["rule"],
        ),
        spec(
            "email_rule_update",
            "Update an Outlook inbox rule. Specified conditions, actions or exceptions replace those fields.",
            "high",
            "Outlook inbox rule updated.",
            json!({"ruleId":id,"patch":rules::schema(true)}),
            &["ruleId", "patch"],
        ),
        spec(
            "email_rule_delete",
            "Permanently delete an Outlook inbox rule.",
            "high",
            "Outlook inbox rule deleted.",
            json!({"ruleId":id}),
            &["ruleId"],
        ),
        spec(
            "email_attachment_save",
            "Save an Outlook attachment up to 25 MiB to a new file under the local project. Use a relative path.",
            "medium",
            "Outlook attachment saved to the project.",
            json!({"id":id,"attachmentId":id,"path":id}),
            &["id", "attachmentId", "path"],
        ),
        spec(
            "email_draft_attachment_add",
            "Upload a local project file up to 25 MiB to an unsent Outlook draft.",
            "high",
            "File attached to the Outlook draft.",
            json!({"id":id,"path":id}),
            &["id", "path"],
        ),
    ]
});

pub(crate) fn find(name: &str) -> Option<&'static Spec> {
    if !name.starts_with("email_") {
        return None;
    }
    TOOLS.iter().find(|spec| spec.name == name)
}
pub(super) fn definitions() -> impl Iterator<Item = Value> {
    TOOLS.iter().map(|tool| tool.definition.clone())
}

fn trim_names(args: &mut Value) {
    // Change only fields Zod trims. Preserve body, comment, subject, ids,
    // paths and explicit empty recipients.
    if let Some(Value::String(name)) = args.get_mut("name") {
        *name = js_trim(name).to_owned();
    }
    for key in ["rule", "patch"] {
        let Some(rule) = args.get_mut(key) else {
            continue;
        };
        if let Some(Value::String(name)) = rule.get_mut("displayName") {
            *name = js_trim(name).to_owned();
        }
        for block in ["conditions", "exceptions", "actions"] {
            let Some(fields) = rule.get_mut(block).and_then(Value::as_object_mut) else {
                continue;
            };
            for array in fields.values_mut().filter_map(Value::as_array_mut) {
                for item in array {
                    if let Value::String(word) = item {
                        *word = js_trim(word).to_owned();
                    }
                }
            }
        }
    }
}
fn valid_id(id: &str) -> bool {
    !matches!(id.trim(), "" | "." | "..") && !id.chars().any(char::is_control)
}
fn addresses(value: &Value) -> Result<(), String> {
    if let Some(s) = value.as_str().filter(|s| !s.is_empty()) {
        if s.contains(['\r', '\n', '\0']) {
            return Err("Invalid recipient list.".into());
        }
        for item in s.split([',', ';']) {
            address(item)?;
        }
    }
    Ok(())
}
impl Spec {
    pub fn parse(&self, input: &Value) -> Result<Value, String> {
        let mut args = input.clone();
        trim_names(&mut args);
        if !self.validator.is_valid(&args)
            || !crate::contracts::schema::lengths_match(&self.definition["parameters"], &args)
        {
            return Err(format!(
                "Invalid {} arguments. Check required fields, types and allowed values.",
                self.name
            ));
        }
        let fixed = [
            "id",
            "accountId",
            "parentFolderId",
            "folderId",
            "destinationId",
            "attachmentId",
            "ruleId",
        ];
        if fixed
            .iter()
            .any(|key| args[*key].as_str().is_some_and(|s| !valid_id(s)))
            || args["ids"]
                .as_array()
                .is_some_and(|ids| ids.iter().any(|s| !s.as_str().is_some_and(valid_id)))
        {
            return Err("Invalid mailbox identifier.".into());
        }
        match self.name {
            "email_message_state"
                if ["isRead", "flagStatus", "importance"]
                    .iter()
                    .all(|k| args.get(*k).is_none()) =>
            {
                return Err("Provide isRead, flagStatus or importance.".into());
            }
            "email_conversation_draft" => {
                let forward = args["action"] == "forward";
                if (forward && args["to"].as_str().is_none_or(str::is_empty))
                    || (!forward && args.get("to").is_some())
                {
                    return Err("Provide recipients only for a forward.".into());
                }
                addresses(&args["to"])?;
                let comment = args["comment"].as_str().unwrap_or_default();
                if js_trim(comment).is_empty() {
                    return Err("Provide a formatted comment for the conversation draft; without one only the quoted message would be saved.".into());
                }
                super::format::check(comment, false)?;
            }
            "email_draft_update" => {
                let patch = &args["patch"];
                if patch.get("html").is_some() && patch.get("body").is_none() {
                    return Err("Include a body when setting html.".into());
                }
                if patch["includeSignature"] == true && patch.get("body").is_none() {
                    return Err("Include a body when requesting the saved signature.".into());
                }
                if patch["includeSignature"] == false
                    && patch.as_object().is_some_and(|fields| fields.len() == 1)
                {
                    return Err("Provide at least one draft field to update.".into());
                }
                if patch["subject"]
                    .as_str()
                    .is_some_and(|s| s.contains(['\r', '\n', '\0']))
                {
                    return Err("Invalid email subject.".into());
                }
                for key in ["to", "cc", "bcc"] {
                    addresses(&patch[key])?;
                }
                super::format::check(
                    patch["body"].as_str().unwrap_or_default(),
                    patch["html"] == true,
                )?;
            }
            "email_rule_create" => rules::validate(&args["rule"])?,
            "email_rule_update" => rules::validate(&args["patch"])?,
            "email_attachment_save" | "email_draft_attachment_add" => {
                let path = args["path"].as_str().ok_or("Missing path")?;
                if path.contains(':')
                    || path.chars().any(char::is_control)
                    || path.trim() != path
                    || path
                        .split(['\\', '/'])
                        .any(|s| matches!(s, "" | "." | ".."))
                {
                    return Err("Use a relative path inside the active project.".into());
                }
                args["path"] = json!(path.replace('\\', "/"));
            }
            _ => {}
        }
        Ok(args)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn parse(name: &str, value: Value) -> Result<Value, String> {
        find(name).unwrap().parse(&value)
    }
    #[test]
    fn only_list_tools_have_read_access() {
        let read: Vec<_> = TOOLS.iter().filter(|s| s.read).map(|s| s.name).collect();
        assert_eq!(read, ["email_folders", "email_attachments", "email_rules"]);
        for name in [
            "email_draft_send",
            "email_rule_create",
            "email_rule_delete",
            "email_rule_update",
            "email_folder_delete",
        ] {
            assert_eq!(
                find(name).unwrap().definition["defaultConsentLevel"],
                "always"
            );
        }
    }
    #[test]
    fn review_uses_validated_fields_only() {
        for (name, args) in [
            ("email_folder_create", json!({"name":"   "})),
            ("email_folder_create", json!({"name":"📧".repeat(128)})),
            (
                "email_folder_move",
                json!({"folderId":".","destinationId":"A"}),
            ),
            ("email_message_state", json!({"id":"m"})),
            ("email_message_state", json!({"id":"m","importance":"top"})),
            (
                "email_message_transfer_many",
                json!({"action":"move","ids":["m","m"],"destinationId":"trash"}),
            ),
            (
                "email_message_transfer",
                json!({"action":"delete","id":"m","destinationId":"x"}),
            ),
            (
                "email_conversation_draft",
                json!({"id":"m","action":"reply","to":""}),
            ),
            (
                "email_conversation_draft",
                json!({"id":"m","action":"forward","to":"a@b.c"}),
            ),
            (
                "email_draft_update",
                json!({"id":"m","patch":{"html":true}}),
            ),
            (
                "email_draft_update",
                json!({"id":"m","patch":{"includeSignature":true}}),
            ),
            (
                "email_draft_update",
                json!({"id":"m","patch":{"includeSignature":false}}),
            ),
            (
                "email_draft_update",
                json!({"id":"m","patch":{"html":true,"body":"<p>One</p>"}}),
            ),
            ("email_draft_send", json!({"id":"m","to":"x@example.com"})),
            ("email_rule_update", json!({"ruleId":"r","patch":{}})),
            (
                "email_rule_update",
                json!({"ruleId":"r","patch":{"actions":{"markAsRead":false}}}),
            ),
            (
                "email_rule_update",
                json!({"ruleId":"r","patch":{"actions":{"forwardTo":[{"emailAddress":{"address":"bad"}}]}}}),
            ),
            (
                "email_rule_update",
                json!({"ruleId":"r","patch":{"conditions":{"withinSizeRange":{"minimumSize":4,"maximumSize":2}}}}),
            ),
            (
                "email_rule_update",
                json!({"ruleId":"r","patch":{"conditions":{"undeclared":true}}}),
            ),
        ] {
            assert!(parse(name, args.clone()).is_err(), "{name} {args}");
        }
        let rule = parse(
            "email_rule_create",
            json!({"rule":{"displayName":" Notices ",
            "sequence":1,"isEnabled":true,"conditions":{"subjectContains":[" abc "]},
            "actions":{"forwardTo":[{"emailAddress":{"address":"user@example.org"}}]}}}),
        )
        .unwrap();
        assert_eq!(rule["rule"]["displayName"], "Notices");
        assert_eq!(
            rule["rule"]["conditions"]["subjectContains"],
            json!(["abc"])
        );
        assert!(
            parse(
                "email_draft_update",
                json!({"id":"id","patch":{"bcc":"","body":"one<br>two","html":true}})
            )
            .is_ok()
        );
    }
}
