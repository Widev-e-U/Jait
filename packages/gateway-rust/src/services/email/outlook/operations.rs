//! Microsoft Graph operations with fixed path templates. An opaque cursor
//! can only contribute a query to the exact collection that produced it.
use super::{OutlookClient, to_recipients};
use crate::services::email::{
    EmailFolder,
    transport::{array, enc, required},
};
use serde_json::{Value, json};

const RULES: &str = "/me/mailFolders/inbox/messageRules";
const FOLDERS: &str = "?$top=50&$select=id,displayName,parentFolderId,childFolderCount,totalItemCount,unreadItemCount";
const ATTACHMENTS: &str = "?$top=25&$select=id,name,size,contentType,isInline";
pub(super) fn segment(value: &str) -> Result<String, String> {
    if matches!(value.trim(), "" | "." | "..")
        || value.chars().any(char::is_control)
        || value.encode_utf16().count() > 2048
    {
        return Err("Invalid Outlook identifier.".into());
    }
    Ok(enc(value))
}
pub(super) fn message(id: &str) -> Result<String, String> {
    Ok(format!("/me/messages/{}", segment(id)?))
}
fn folder(id: &str) -> Result<String, String> {
    Ok(format!("/me/mailFolders/{}", segment(id)?))
}
fn folder_collection(parent: Option<&str>) -> Result<String, String> {
    match parent {
        Some(id) => Ok(format!("{}/childFolders", folder(id)?)),
        None => Ok("/me/mailFolders".into()),
    }
}
pub(super) fn describe_folder(value: &Value) -> Result<EmailFolder, String> {
    Ok(EmailFolder {
        id: required(value, "id")?,
        name: required(value, "displayName")?,
        unread_count: value["unreadItemCount"].as_f64(),
        parent_folder_id: value["parentFolderId"].as_str().map(str::to_owned),
        child_folder_count: value["childFolderCount"].as_f64(),
        total_count: value["totalItemCount"].as_f64(),
    })
}
pub(super) fn attachment(raw: &Value) -> Result<Value, String> {
    let mut result = json!({"id":required(raw,"id")?});
    for k in ["name", "size", "contentType", "isInline"] {
        if let Some(v) = raw.get(k) {
            result[k] = v.clone();
        }
    }
    if let Some(kind) = raw["@odata.type"].as_str() {
        result["kind"] = json!(kind.strip_prefix("#microsoft.graph.").unwrap_or(kind));
    }
    Ok(result)
}
fn page_path(path: &str, query: &str, cursor: Option<&str>) -> Result<String, String> {
    let Some(cursor) = cursor else {
        return Ok(format!("{path}{query}"));
    };
    let invalid = "Invalid Outlook pagination cursor for this collection.";
    let parsed = url::Url::parse(cursor).map_err(|_| invalid)?;
    if cursor.len() > 8192
        || cursor.chars().any(char::is_control)
        || parsed.scheme() != "https"
        || parsed.host_str() != Some("graph.microsoft.com")
        || parsed.port().is_some()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.fragment().is_some()
        || parsed.path() != format!("/v1.0{path}")
    {
        return Err(invalid.into());
    }
    Ok(match parsed.query() {
        Some(q) => format!("{path}?{q}"),
        None => path.into(),
    })
}
fn draft_result(data: &Value) -> Result<Value, String> {
    let mut result = json!({"messageId":required(data,"id")?,"folder":"drafts"});
    if let Some(thread) = data.get("conversationId") {
        result["threadId"] = thread.clone();
    }
    Ok(result)
}
fn optional(source: &Value, keys: &[&str]) -> Value {
    let mut result = json!({});
    for key in keys {
        if let Some(v) = source.get(*key) {
            result[*key] = v.clone();
        }
    }
    result
}

impl OutlookClient {
    pub(super) async fn page(
        &self,
        token: &str,
        path: &str,
        query: &str,
        cursor: Option<&str>,
        key: &str,
    ) -> Result<Value, String> {
        let target = page_path(path, query, cursor)?;
        let data = self.request(token, &target, "GET", None).await?;
        let mut items = Vec::new();
        for raw in array(&data, "value")? {
            items.push(match key {
                "folders" => json!(describe_folder(raw)?),
                "attachments" => attachment(raw)?,
                "rules" if raw.is_object() => raw.clone(),
                _ => return Err("Invalid Outlook collection item.".into()),
            });
        }
        let mut result = json!({});
        result[key] = Value::Array(items);
        if let Some(next) = data["@odata.nextLink"].as_str() {
            page_path(path, query, Some(next))?;
            result["nextCursor"] = json!(next);
        }
        Ok(result)
    }
    pub(super) async fn folder_page(
        &self,
        token: &str,
        parent: Option<&str>,
        cursor: Option<&str>,
    ) -> Result<Value, String> {
        self.page(
            token,
            &folder_collection(parent)?,
            FOLDERS,
            cursor,
            "folders",
        )
        .await
    }

    pub(super) async fn assert_draft(&self, token: &str, id: &str) -> Result<(), String> {
        let target = format!("{}?$select=isDraft", message(id)?);
        if self.request(token, &target, "GET", None).await?["isDraft"] != true {
            return Err("This Outlook message is already sent or is not a draft.".into());
        }
        Ok(())
    }

    pub(crate) async fn draft_review(&self, token: &str, id: &str) -> Result<Value, String> {
        let target = format!(
            "{}?$select=id,isDraft,changeKey,subject,body,toRecipients,ccRecipients,bccRecipients,hasAttachments",
            message(id)?
        );
        let raw = self.request(token, &target, "GET", None).await?;
        if raw["isDraft"] != true
            || raw["id"] != id
            || raw["changeKey"].as_str().is_none_or(str::is_empty)
        {
            return Err("Could not verify the current version of this Outlook draft.".into());
        }
        let mut view = optional(
            &raw,
            &[
                "id",
                "changeKey",
                "subject",
                "body",
                "toRecipients",
                "ccRecipients",
                "bccRecipients",
                "hasAttachments",
            ],
        );
        if raw["hasAttachments"] == true {
            let path = format!("{}/attachments", message(id)?);
            let mut cursor = None::<String>;
            let mut items = Vec::new();
            for _ in 0..40 {
                let page = self
                    .page(token, &path, ATTACHMENTS, cursor.as_deref(), "attachments")
                    .await?;
                items.extend_from_slice(array(&page, "attachments")?);
                cursor = page["nextCursor"].as_str().map(str::to_owned);
                if cursor.is_none() {
                    break;
                }
            }
            if cursor.is_some() || items.is_empty() || items.len() > 1000 {
                return Err("Unable to verify this draft's attachments.".into());
            }
            view["attachments"] = Value::Array(items);
        }
        Ok(view)
    }
    async fn transfer(&self, token: &str, source: &str, args: &Value) -> Result<Value, String> {
        let action = transfer_action(args)?;
        let raw = self
            .request(
                token,
                &format!("{}/{action}", message(source)?),
                "POST",
                Some(json!({"destinationId":required(args,"destinationId")?})),
            )
            .await?;
        let mut result = json!({"id":required(&raw,"id")?});
        if let Some(parent) = raw.get("parentFolderId") {
            result["folderId"] = parent.clone();
        }
        Ok(result)
    }
    async fn transfer_many(&self, token: &str, args: &Value) -> Result<Value, String> {
        let ids = args["ids"]
            .as_array()
            .filter(|ids| (1..=10).contains(&ids.len()))
            .ok_or("Invalid message list")?;
        let mut transferred = Vec::new();
        for (i, id) in ids.iter().enumerate() {
            let source = id.as_str().ok_or("Invalid message id")?;
            match self.transfer(token, source, args).await {
                Ok(mut data) => {
                    data["sourceId"] = id.clone();
                    transferred.push(data);
                }
                Err(e) => {
                    return Ok(
                        json!({"transferred":transferred,"remainingIds":&ids[i+1..],"unconfirmedId":source,"error":e}),
                    );
                }
            }
        }
        Ok(json!({"transferred":transferred,"remainingIds":[]}))
    }

    async fn save_conversation(
        &self,
        token: &str,
        id: &str,
        args: &Value,
    ) -> Result<Value, String> {
        let action = match args["action"].as_str() {
            Some("reply") => "createReply",
            Some("replyAll") => "createReplyAll",
            Some("forward") => "createForward",
            _ => return Err("Invalid Outlook conversation draft.".into()),
        };
        let mut data = optional(args, &["comment"]);
        if action == "createForward" {
            data["toRecipients"] = json!(to_recipients(&required(args, "to")?));
        }
        let body = data
            .as_object()
            .is_some_and(|v| !v.is_empty())
            .then_some(data);
        let draft = self
            .request(token, &format!("{}/{action}", message(id)?), "POST", body)
            .await?;
        draft_result(&draft)
    }
    async fn edit_draft(&self, token: &str, id: &str, patch: &Value) -> Result<Value, String> {
        self.assert_draft(token, id).await?;
        let mut data = optional(patch, &["subject"]);
        if let Some(body) = patch.get("body") {
            data["body"] =
                json!({"contentType":if patch["html"]==true{"HTML"}else{"Text"},"content":body});
        }
        for field in ["to", "cc", "bcc"] {
            if let Some(addresses) = patch[field].as_str() {
                data[format!("{field}Recipients")] = json!(to_recipients(addresses));
            }
        }
        draft_result(
            &self
                .request(token, &message(id)?, "PATCH", Some(data))
                .await?,
        )
    }

    pub(crate) async fn operation(
        &self,
        token: &str,
        name: &str,
        args: &Value,
        reviewed: Option<super::DraftApproval<'_>>,
    ) -> Result<Value, String> {
        let cursor = args["cursor"].as_str();
        let id = || required(args, "id");
        let parent = args["parentFolderId"].as_str();
        let folder_id = || folder(&required(args, "folderId")?);
        match name {
            "email_folders" => self.folder_page(token, parent, cursor).await,
            "email_folder_create"
            | "email_folder_rename"
            | "email_folder_move"
            | "email_folder_copy" => {
                let (method, path, data) = match name {
                    "email_folder_create" => (
                        "POST",
                        folder_collection(parent)?,
                        json!({"displayName":required(args,"name")?}),
                    ),
                    "email_folder_rename" => (
                        "PATCH",
                        folder_id()?,
                        json!({"displayName":required(args,"name")?}),
                    ),
                    _ => {
                        let action = if name == "email_folder_copy" {
                            "copy"
                        } else {
                            "move"
                        };
                        (
                            "POST",
                            format!("{}/{action}", folder_id()?),
                            json!({"destinationId":required(args,"destinationId")?}),
                        )
                    }
                };
                Ok(json!(describe_folder(
                    &self.request(token, &path, method, Some(data)).await?
                )?))
            }
            "email_folder_delete" => self.request(token, &folder_id()?, "DELETE", None).await,
            "email_message_transfer" => self.transfer(token, &id()?, args).await,
            "email_message_transfer_many" => self.transfer_many(token, args).await,
            "email_message_state" => {
                let mut patch = optional(args, &["isRead", "importance"]);
                if let Some(flag) = args.get("flagStatus") {
                    patch["flag"] = json!({"flagStatus":flag});
                }
                let raw = self
                    .request(token, &message(&id()?)?, "PATCH", Some(patch))
                    .await?;
                let mut state = json!({"id":required(&raw,"id")?,"unread":raw["isRead"]==false});
                if let Some(flag) = raw["flag"].get("flagStatus") {
                    state["flagStatus"] = flag.clone();
                }
                if let Some(importance) = raw.get("importance") {
                    state["importance"] = importance.clone();
                }
                Ok(state)
            }
            "email_conversation_draft" => self.save_conversation(token, &id()?, args).await,
            "email_draft_update" => self.edit_draft(token, &id()?, &args["patch"]).await,
            "email_draft_send" => {
                let id = id()?;
                let approval =
                    reviewed.ok_or("The current draft must be reviewed before sending.")?;
                if &self.draft_review(token, &id).await? != approval.snapshot {
                    return Err("The draft changed during approval. Review the current draft before sending.".into());
                }
                if !approval.authorize.await {
                    return Err("Outlook send approval is no longer valid. Review the current draft before sending.".into());
                }
                self.request(token, &format!("{}/send", message(&id)?), "POST", None)
                    .await?;
                Ok(json!({"draftMessageId":id}))
            }
            "email_attachments" => {
                self.page(
                    token,
                    &format!("{}/attachments", message(&id()?)?),
                    ATTACHMENTS,
                    cursor,
                    "attachments",
                )
                .await
            }
            "email_draft_attachment_remove" => {
                let id = id()?;
                self.assert_draft(token, &id).await?;
                let attachment = segment(&required(args, "attachmentId")?)?;
                self.request(
                    token,
                    &format!("{}/attachments/{attachment}", message(&id)?),
                    "DELETE",
                    None,
                )
                .await
            }
            "email_rules" => self.page(token, RULES, "", cursor, "rules").await,
            "email_rule_create" => {
                self.request(token, RULES, "POST", Some(args["rule"].clone()))
                    .await
            }
            "email_rule_update" | "email_rule_delete" => {
                let path = format!("{RULES}/{}", segment(&required(args, "ruleId")?)?);
                if name == "email_rule_update" {
                    self.request(token, &path, "PATCH", Some(args["patch"].clone()))
                        .await
                } else {
                    self.request(token, &path, "DELETE", None).await
                }
            }
            _ => Err("Unknown Outlook tool.".into()),
        }
    }
}

fn transfer_action(input: &Value) -> Result<&str, String> {
    match input["action"].as_str() {
        Some(s @ ("move" | "copy")) => Ok(s),
        _ => Err("Expected move or copy.".into()),
    }
}
