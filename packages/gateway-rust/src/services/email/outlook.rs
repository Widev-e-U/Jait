//! Microsoft Graph mailbox implementation.
use super::{
    contracts::*,
    inline_images::{embed_inline_images, inline_image_data},
    transport::{self, Transport, array, enc, required, text},
};
use crate::execution::process_runner::ProcessCancellation;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::collections::HashMap;
#[derive(Clone)]
pub struct OutlookClient {
    http: Transport,
    cleanup_runtime: Option<tokio::runtime::Handle>,
}
pub(crate) enum OutlookFolderMutation<'a> {
    Create {
        name: &'a str,
        parent: Option<&'a str>,
    },
    Rename {
        id: &'a str,
        name: &'a str,
    },
    Transfer {
        id: &'a str,
        destination: &'a str,
        copy: bool,
    },
    Delete {
        id: &'a str,
    },
}

pub(crate) enum OutlookRuleOperation<'a> {
    List { cursor: Option<&'a str> },
    Create { rule: Value },
    Update { id: &'a str, patch: Value },
    Delete { id: &'a str },
}

impl OutlookRuleOperation<'_> {
    pub(crate) fn mutates(&self) -> bool {
        !matches!(self, Self::List { .. })
    }
}

fn folder_path(id: &str) -> Result<String, String> {
    if matches!(id, "" | "." | "..") {
        return Err("Invalid Outlook identifier.".into());
    }
    Ok(format!("/me/mailFolders/{}", enc(id)))
}

fn folder_collection(parent: Option<&str>) -> Result<String, String> {
    match parent {
        Some(id) => Ok(format!("{}/childFolders", folder_path(id)?)),
        None => Ok("/me/mailFolders".into()),
    }
}

fn graph_page_path(collection: &str, cursor: &str) -> Result<String, String> {
    let invalid = "Invalid Outlook pagination cursor for this collection.";
    let next = url::Url::parse(cursor).map_err(|_| invalid)?;
    if next.scheme() != "https"
        || next.host_str() != Some("graph.microsoft.com")
        || next.port().is_some()
        || !next.username().is_empty()
        || next.password().is_some()
        || next.fragment().is_some()
        || next.path() != format!("/v1.0{collection}")
    {
        return Err(invalid.into());
    }
    let mut path = collection.to_owned();
    if let Some(query) = next.query() {
        path.push('?');
        path.push_str(query);
    }
    Ok(path)
}

fn describe_attachment(attachment: &Value) -> MailAttachmentSummary {
    MailAttachmentSummary {
        id: text(attachment, "id"),
        name: text(attachment, "name"),
        size: attachment["size"].as_u64(),
        content_type: attachment["contentType"].as_str().map(str::to_owned),
        is_inline: attachment["isInline"].as_bool(),
        kind: attachment["@odata.type"].as_str().map(|kind| {
            kind.strip_prefix("#microsoft.graph.")
                .unwrap_or(kind)
                .to_owned()
        }),
    }
}

fn describe_folder(folder: &Value) -> Result<EmailFolder, String> {
    Ok(EmailFolder {
        id: required(folder, "id")?,
        name: required(folder, "displayName")?,
        unread_count: folder["unreadItemCount"].as_f64(),
        parent_folder_id: folder["parentFolderId"].as_str().map(String::from),
        child_folder_count: folder["childFolderCount"].as_u64(),
        total_count: folder["totalItemCount"].as_u64(),
    })
}

fn recipient(v: &Value) -> String {
    let e = &v["emailAddress"];
    let address = text(e, "address");
    let name = text(e, "name");
    if name.is_empty() {
        address
    } else {
        format!("{name} <{address}>")
    }
}
fn recipients(v: &Value) -> String {
    v.as_array()
        .map(|a| {
            a.iter()
                .map(recipient)
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default()
}
fn to_recipients(s: &str) -> Vec<Value> {
    s.split([',', ';'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| json!({"emailAddress":{"address":s}}))
        .collect()
}
fn draft_patch_body(patch: &Value) -> Result<Value, String> {
    let object = patch
        .as_object()
        .ok_or_else(|| "Invalid Outlook draft update".to_string())?;
    let field = |key: &str| -> Result<Option<Value>, String> {
        match object.get(key) {
            None => Ok(None),
            Some(Value::Null) => Ok(None),
            Some(value) => value
                .as_str()
                .map(|s| Some(json!(s)))
                .ok_or_else(|| "Invalid Outlook draft update".to_string()),
        }
    };
    let mut body = serde_json::Map::new();
    if let Some(subject) = field("subject")? {
        body.insert("subject".into(), subject);
    }
    if let Some(body_text) = field("body")? {
        let html = match object.get("html") {
            None | Some(Value::Null) => false,
            Some(value) => value
                .as_bool()
                .ok_or_else(|| "Invalid Outlook draft update".to_string())?,
        };
        body.insert(
            "body".into(),
            json!({"contentType": if html { "HTML" } else { "Text" }, "content": body_text}),
        );
    }
    for (source, target) in [
        ("to", "toRecipients"),
        ("cc", "ccRecipients"),
        ("bcc", "bccRecipients"),
    ] {
        if let Some(recipients) = field(source)? {
            body.insert(
                target.into(),
                json!(to_recipients(recipients.as_str().unwrap_or_default())),
            );
        }
    }
    Ok(Value::Object(body))
}
fn summary(m: &Value) -> Result<EmailMessageSummary, String> {
    Ok(EmailMessageSummary {
        id: required(m, "id")?,
        thread_id: m["conversationId"].as_str().map(String::from),
        from: recipient(&m["from"]),
        to: recipients(&m["toRecipients"]),
        subject: text(m, "subject"),
        snippet: text(m, "bodyPreview"),
        date: text(m, "receivedDateTime"),
        unread: m["isRead"] == false,
        labels: array(m, "categories")?
            .iter()
            .map(|c| {
                c.as_str()
                    .map(String::from)
                    .ok_or("Invalid Outlook category".into())
            })
            .collect::<Result<_, String>>()?,
        has_attachments: m["hasAttachments"] == true,
    })
}
impl OutlookClient {
    pub fn new(http: Transport) -> Self {
        Self {
            http,
            cleanup_runtime: tokio::runtime::Handle::try_current().ok(),
        }
    }
    async fn request(
        &self,
        token: &str,
        path: &str,
        method: &str,
        body: Option<Value>,
    ) -> Result<Value, String> {
        transport::api(&self.http, "outlook", token, path, method, body, false).await
    }
    pub(super) async fn inbox_rules(
        &self,
        token: &str,
        operation: OutlookRuleOperation<'_>,
    ) -> Result<Value, String> {
        const COLLECTION: &str = "/me/mailFolders/inbox/messageRules";
        let is_list = !operation.mutates();
        let rule_path = |id| format!("{COLLECTION}/{}", enc(id));
        let (path, method, body) = match operation {
            OutlookRuleOperation::List { cursor } => (
                match cursor {
                    Some(cursor) => graph_page_path(COLLECTION, cursor)?,
                    None => COLLECTION.to_owned(),
                },
                "GET",
                None,
            ),
            OutlookRuleOperation::Create { rule } => (COLLECTION.to_owned(), "POST", Some(rule)),
            OutlookRuleOperation::Update { id, patch } => (rule_path(id), "PATCH", Some(patch)),
            OutlookRuleOperation::Delete { id } => (rule_path(id), "DELETE", None),
        };
        let response =
            transport::api_response(&self.http, "outlook", token, &path, method, body, false)
                .await?;
        if response.status == 403 {
            return Err("Microsoft Graph denied access to Outlook inbox rules. Reconnect Outlook from the Email page and grant MailboxSettings.ReadWrite. Your organization may require administrator consent.".into());
        }
        let response = transport::decode_api_response("outlook", response)?;
        if !is_list {
            return Ok(response);
        }
        let mut data = json!({"rules":array(&response, "value")?});
        if let Some(cursor) = response["@odata.nextLink"].as_str() {
            data["nextCursor"] = json!(cursor);
        }
        Ok(data)
    }

    pub async fn list_messages(
        &self,
        token: &str,
        opts: ListMessagesOptions,
    ) -> Result<Vec<EmailMessageSummary>, String> {
        let folder = opts.folder.as_deref().unwrap_or("inbox");
        let collection = if folder.eq_ignore_ascii_case("all") {
            "/me/messages".to_owned()
        } else {
            format!("/me/mailFolders/{}/messages", enc(folder))
        };
        let path = {
            let mut q = url::form_urlencoded::Serializer::new(String::new());
            q.append_pair("$top", &transport::limit(opts.limit, 25, 50).to_string())
                .append_pair("$select", "id,conversationId,subject,bodyPreview,receivedDateTime,isRead,isDraft,importance,parentFolderId,flag,hasAttachments,categories,from,toRecipients");
            if let Some(query) = opts.query.as_deref().filter(|s| !s.is_empty()) {
                q.append_pair("$search", &format!("\"{}\"", query.replace('"', "")));
            } else {
                q.append_pair("$orderby", "receivedDateTime desc");
            }
            format!("{collection}?{}", q.finish())
        };
        let data = transport::api(&self.http, "outlook", token, &path, "GET", None, true).await?;
        let items = array(&data, "value")?;
        if items.len() > 50 {
            return Err("Outlook returned too many messages".into());
        }
        items.iter().map(summary).collect()
    }
    pub async fn get_message(&self, token: &str, id: &str) -> Result<EmailMessageFull, String> {
        let m = self
            .request(token, &format!("/me/messages/{}", enc(id)), "GET", None)
            .await?;
        let summary = summary(&m)?;
        let is_html = text(&m["body"], "contentType").eq_ignore_ascii_case("html");
        let mut html = if is_html {
            text(&m["body"], "content")
        } else {
            String::new()
        };
        if html.to_lowercase().contains("cid:") {
            let mut images = HashMap::new();
            // Attachment failures preserve the original readable message, as in the reference.
            if let Ok(data)=self.request(token,&format!("/me/messages/{}/attachments?$select=id,contentId,isInline,contentType,size&$top=20",enc(id)),"GET",None).await
                && let Ok(items)=array(&data,"value") {for a in items.iter().take(20){
                    if images.len()>=12{break;}let cid=text(a,"contentId");let mime=text(a,"contentType");
                    if a["isInline"]!=true || cid.is_empty() || !html.contains(&format!("cid:{cid}")) || inline_image_data(&mime,"AA==").is_none() || a["size"].as_u64().unwrap_or(0)>1024*1024{continue;}
                    let aid=required(a,"id")?;
                    match self.request(token,&format!("/me/messages/{}/attachments/{}?$select=contentBytes",enc(id),enc(&aid)),"GET",None).await{
                        Ok(raw)=>if let Some(data)=raw["contentBytes"].as_str().and_then(|s|inline_image_data(&mime,s)){images.insert(cid,data);},Err(_)=>break,
                    }
                }}
            html = embed_inline_images(&html, &images);
        }
        Ok(EmailMessageFull {
            summary,
            cc: recipients(&m["ccRecipients"]),
            body_text: if is_html {
                String::new()
            } else {
                text(&m["body"], "content")
            },
            body_html: html,
        })
    }
    pub async fn send_message(
        &self,
        token: &str,
        input: SendMessageInput,
    ) -> Result<SentMessage, String> {
        let input = super::connection::provider_send_email(input)?;
        if let Some(id) = input.reply_to_message_id {
            let mut message =
                json!({"ccRecipients":to_recipients(input.cc.as_deref().unwrap_or(""))});
            if !input.to.is_empty() {
                message["toRecipients"] = json!(to_recipients(&input.to));
            }
            self.request(
                token,
                &format!("/me/messages/{}/reply", enc(&id)),
                "POST",
                Some(json!({"message":message,"comment":input.body})),
            )
            .await?;
            return Ok(SentMessage { id });
        }
        self.request(token,"/me/sendMail","POST",Some(json!({"message":{"subject":input.subject,"body":{"contentType":if input.html==Some(true){"HTML"}else{"Text"},"content":input.body},"toRecipients":to_recipients(&input.to),"ccRecipients":to_recipients(input.cc.as_deref().unwrap_or("")),"bccRecipients":to_recipients(input.bcc.as_deref().unwrap_or(""))},"saveToSentItems":true}))).await?;
        Ok(SentMessage { id: String::new() })
    }
    pub async fn create_draft(
        &self,
        token: &str,
        input: DraftMessageInput,
    ) -> Result<SavedDraft, String> {
        let input = super::connection::provider_draft_email(input)?;
        let body = json!({
            "subject": input.subject,
            "body": {
                "contentType": if input.html == Some(true) { "HTML" } else { "Text" },
                "content": input.body,
            },
            "toRecipients": to_recipients(&input.to),
            "ccRecipients": to_recipients(input.cc.as_deref().unwrap_or("")),
            "bccRecipients": to_recipients(input.bcc.as_deref().unwrap_or("")),
        });
        let draft = self
            .request(token, "/me/messages", "POST", Some(body))
            .await?;
        Ok(SavedDraft {
            folder: "drafts".into(),
            message_id: required(&draft, "id").ok(),
            thread_id: {
                let thread = text(&draft, "conversationId");
                if thread.is_empty() {
                    None
                } else {
                    Some(thread)
                }
            },
        })
    }
    pub async fn create_conversation_draft(
        &self,
        token: &str,
        id: &str,
        action: &str,
        comment: Option<&str>,
        to: Option<&str>,
    ) -> Result<SavedDraft, String> {
        let endpoint = match action {
            "reply" => "createReply",
            "replyAll" => "createReplyAll",
            "forward" => "createForward",
            _ => return Err("Invalid Outlook conversation draft action".into()),
        };
        let mut body = serde_json::Map::new();
        if let Some(comment) = comment.filter(|value| !value.trim().is_empty()) {
            body.insert("comment".into(), json!(comment));
        }
        if endpoint == "createForward" {
            let to = to
                .filter(|value| !value.trim().is_empty())
                .ok_or("Provide to for a forward. Outlook supplies recipients for replies.")?;
            body.insert("toRecipients".into(), json!(to_recipients(to)));
        } else if let Some(to) = to.filter(|value| !value.trim().is_empty()) {
            let _ = to;
            return Err(
                "Provide to for a forward. Outlook supplies recipients for replies.".into(),
            );
        }
        let draft = self
            .request(
                token,
                &format!("/me/messages/{}/{endpoint}", enc(id)),
                "POST",
                Some(Value::Object(body)),
            )
            .await?;
        Ok(SavedDraft {
            folder: "drafts".into(),
            message_id: required(&draft, "id").ok(),
            thread_id: {
                let thread = text(&draft, "conversationId");
                if thread.is_empty() {
                    None
                } else {
                    Some(thread)
                }
            },
        })
    }
    pub async fn update_draft(
        &self,
        token: &str,
        id: &str,
        patch: &Value,
    ) -> Result<SavedDraft, String> {
        self.assert_draft(token, id).await?;
        let draft = self
            .request(
                token,
                &format!("/me/messages/{}", enc(id)),
                "PATCH",
                Some(draft_patch_body(patch)?),
            )
            .await?;
        Ok(SavedDraft {
            folder: "drafts".into(),
            message_id: required(&draft, "id").ok(),
            thread_id: {
                let thread = text(&draft, "conversationId");
                if thread.is_empty() {
                    None
                } else {
                    Some(thread)
                }
            },
        })
    }
    pub async fn send_draft(&self, token: &str, id: &str) -> Result<Value, String> {
        self.request(
            token,
            &format!("/me/messages/{}/send", enc(id)),
            "POST",
            None,
        )
        .await?;
        Ok(json!({ "draftMessageId": id }))
    }
    pub async fn add_draft_attachment(
        &self,
        token: &str,
        id: &str,
        name: &str,
        content: &[u8],
    ) -> Result<MailAttachmentSummary, String> {
        if content.len() > transport::OUTLOOK_ATTACHMENT_LIMIT {
            return Err("Outlook draft attachment exceeds the 25 MiB upload limit.".into());
        }
        self.assert_draft(token, id).await?;
        let path = format!("/me/messages/{}/attachments", enc(id));
        if content.len() >= 3_000_000 {
            let session = self.request(token, &format!("{path}/createUploadSession"), "POST", Some(json!({
                "AttachmentItem": {"attachmentType":"file", "name": name, "size": content.len()},
            }))).await?;
            let current_runtime = tokio::runtime::Handle::current();
            let attachment_id = transport::outlook_upload(
                &text(&session, "uploadUrl"),
                content,
                self.cleanup_runtime.as_ref().unwrap_or(&current_runtime),
            )
            .await?;
            return Ok(MailAttachmentSummary {
                id: attachment_id.unwrap_or_default(),
                name: name.into(),
                size: Some(content.len() as u64),
                kind: Some("fileAttachment".into()),
                ..MailAttachmentSummary::default()
            });
        }
        let attachment = self
            .request(
                token,
                &path,
                "POST",
                Some(json!({
                    "@odata.type": "#microsoft.graph.fileAttachment",
                    "name": name,
                    "contentBytes": STANDARD.encode(content),
                })),
            )
            .await?;
        Ok(describe_attachment(&attachment))
    }

    pub(super) async fn list_attachment_page(
        &self,
        token: &str,
        id: &str,
        cursor: Option<&str>,
    ) -> Result<(Vec<MailAttachmentSummary>, Option<String>), String> {
        if matches!(id, "" | "." | "..") {
            return Err("Invalid Outlook identifier.".into());
        }
        let collection = format!("/me/messages/{}/attachments", enc(id));
        let path = match cursor {
            Some(cursor) => graph_page_path(&collection, cursor)?,
            None => format!("{collection}?$top=25&$select=id,name,size,contentType,isInline"),
        };
        let data = self.request(token, &path, "GET", None).await?;
        let attachments = array(&data, "value")?
            .iter()
            .map(describe_attachment)
            .collect();
        let next = data["@odata.nextLink"].as_str().map(String::from);
        Ok((attachments, next))
    }

    pub(super) async fn download_attachment(
        &self,
        download: &transport::OutlookAttachmentDownload,
        token: &str,
        message: &str,
        attachment: &str,
    ) -> Result<(MailAttachmentSummary, Vec<u8>), String> {
        if [message, attachment]
            .iter()
            .any(|id| matches!(*id, "" | "." | ".."))
        {
            return Err("Invalid Outlook identifier.".into());
        }
        let path = format!(
            "/me/messages/{}/attachments/{}?$select=id,name,size,contentType,isInline",
            enc(message),
            enc(attachment)
        );
        let metadata = describe_attachment(&self.request(token, &path, "GET", None).await?);
        if metadata.kind.as_deref() == Some("referenceAttachment") {
            return Err(
                "This Outlook attachment is a cloud reference. Open the linked file in Outlook."
                    .into(),
            );
        }
        if metadata
            .size
            .is_some_and(|size| size > transport::OUTLOOK_ATTACHMENT_LIMIT as u64)
        {
            return Err("Outlook attachment exceeds the 25 MiB download limit.".into());
        }
        let bytes = download.get(token, message, attachment).await?;
        Ok((metadata, bytes))
    }

    pub async fn remove_draft_attachment(
        &self,
        token: &str,
        id: &str,
        attachment_id: &str,
    ) -> Result<(), String> {
        self.assert_draft(token, id).await?;
        self.request(
            token,
            &format!(
                "/me/messages/{}/attachments/{}",
                enc(id),
                enc(attachment_id)
            ),
            "DELETE",
            None,
        )
        .await?;
        Ok(())
    }
    async fn assert_draft(&self, token: &str, id: &str) -> Result<(), String> {
        let message = self
            .request(
                token,
                &format!("/me/messages/{}?$select=isDraft", enc(id)),
                "GET",
                None,
            )
            .await?;
        if message["isDraft"].as_bool() != Some(true) {
            return Err("This Outlook message is already sent or is not a draft.".into());
        }
        Ok(())
    }
    pub async fn tag_message(
        &self,
        token: &str,
        id: &str,
        add: Vec<String>,
        remove: Vec<String>,
    ) -> Result<(), String> {
        if add.len() + remove.len() > 100 {
            return Err("Too many email categories".into());
        }
        let path = format!("/me/messages/{}", enc(id));
        let m = self
            .request(token, &format!("{path}?$select=categories"), "GET", None)
            .await?;
        let mut categories = array(&m, "categories")?
            .iter()
            .map(|c| {
                c.as_str()
                    .map(String::from)
                    .ok_or("Invalid Outlook category")
            })
            .collect::<Result<Vec<_>, _>>()?;
        for c in add {
            if !categories.contains(&c) {
                categories.push(c);
            }
        }
        categories.retain(|c| !remove.contains(c));
        self.request(
            token,
            &path,
            "PATCH",
            Some(json!({"categories":categories})),
        )
        .await?;
        Ok(())
    }
    pub async fn delete_message(&self, token: &str, id: &str) -> Result<(), String> {
        self.request(token, &format!("/me/messages/{}", enc(id)), "DELETE", None)
            .await?;
        Ok(())
    }
    pub(super) async fn transfer_message(
        &self,
        token: &str,
        id: &str,
        destination: &str,
        copy: bool,
    ) -> Result<Value, String> {
        let action = if copy { "copy" } else { "move" };
        let path = format!("/me/messages/{}/{action}", enc(id));
        let message = self
            .request(
                token,
                &path,
                "POST",
                Some(json!({"destinationId": destination})),
            )
            .await?;
        let mut data = json!({"id": required(&message, "id")?});
        if let Some(folder) = message.get("parentFolderId") {
            data["folderId"] = folder.clone();
        }
        Ok(data)
    }

    pub(super) async fn transfer_messages(
        &self,
        token: &str,
        ids: &[&str],
        destination: &str,
        copy: bool,
        cancellation: &ProcessCancellation,
    ) -> Value {
        let mut transferred = Vec::new();
        for (index, id) in ids.iter().enumerate() {
            if cancellation.is_cancelled() {
                return json!({"transferred":transferred,"remainingIds":ids[index..],"error":"Transfer cancelled."});
            }
            let result = tokio::select! {
                biased;
                result = self.transfer_message(token, id, destination, copy) => result,
                _ = cancellation.wait_cancelled() => Err("Transfer cancelled.".into()),
            };
            match result {
                Ok(mut data) => {
                    data["sourceId"] = json!(id);
                    transferred.push(data);
                }
                Err(error) => {
                    return json!({
                        "transferred":transferred,"remainingIds":ids[index + 1..],
                        "unconfirmedId":id,"error":error,
                    });
                }
            }
        }
        json!({"transferred":transferred,"remainingIds":[]})
    }

    pub(super) async fn set_message_state(
        &self,
        token: &str,
        id: &str,
        patch: Value,
    ) -> Result<Value, String> {
        let path = format!("/me/messages/{}", enc(id));
        let message = self.request(token, &path, "PATCH", Some(patch)).await?;
        let mut data =
            json!({"id": required(&message, "id")?, "unread": message["isRead"] == false});
        if let Some(flag) = message["flag"].get("flagStatus") {
            data["flagStatus"] = flag.clone();
        }
        if let Some(importance) = message.get("importance") {
            data["importance"] = importance.clone();
        }
        Ok(data)
    }

    pub async fn list_folders(&self, token: &str) -> Result<Vec<EmailFolder>, String> {
        Ok(self.list_folder_page(token, None, None).await?.0)
    }

    pub(super) async fn list_folder_page(
        &self,
        token: &str,
        parent: Option<&str>,
        cursor: Option<&str>,
    ) -> Result<(Vec<EmailFolder>, Option<String>), String> {
        let collection = folder_collection(parent)?;
        let path = match cursor {
            Some(cursor) => graph_page_path(&collection, cursor)?,
            None => format!(
                "{collection}?$top=50&$select=id,displayName,parentFolderId,childFolderCount,totalItemCount,unreadItemCount"
            ),
        };
        let data = self.request(token, &path, "GET", None).await?;
        let folders = array(&data, "value")?
            .iter()
            .map(describe_folder)
            .collect::<Result<_, _>>()?;
        let next = data["@odata.nextLink"].as_str().map(String::from);
        Ok((folders, next))
    }

    pub(super) async fn mutate_folder(
        &self,
        token: &str,
        mutation: OutlookFolderMutation<'_>,
    ) -> Result<Option<EmailFolder>, String> {
        let (method, path, body) = match mutation {
            OutlookFolderMutation::Create { name, parent } => (
                "POST",
                folder_collection(parent)?,
                Some(json!({"displayName": name})),
            ),
            OutlookFolderMutation::Rename { id, name } => (
                "PATCH",
                folder_path(id)?,
                Some(json!({"displayName": name})),
            ),
            OutlookFolderMutation::Transfer {
                id,
                destination,
                copy,
            } => (
                "POST",
                format!(
                    "{}/{}",
                    folder_path(id)?,
                    if copy { "copy" } else { "move" }
                ),
                Some(json!({"destinationId": destination})),
            ),
            OutlookFolderMutation::Delete { id } => ("DELETE", folder_path(id)?, None),
        };
        let data = self.request(token, &path, method, body).await?;
        if method == "DELETE" {
            return Ok(None);
        }
        describe_folder(&data).map(Some)
    }

    pub async fn get_profile_email(&self, token: &str) -> Result<String, String> {
        let m = self
            .request(token, "/me?$select=mail,userPrincipalName", "GET", None)
            .await?;
        Ok(m["mail"]
            .as_str()
            .or_else(|| m["userPrincipalName"].as_str())
            .unwrap_or("")
            .into())
    }
}
super::impl_mailbox_client!(OutlookClient);
