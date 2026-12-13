//! Email tool presentation. The runtime supplies authenticated context, consent
//! authorization, cancellation, and optional session-scoped UI delivery.
use crate::{
    contracts::bounded_json::Utf16Text,
    execution::process_runner::ProcessCancellation,
    services::email::{
        EmailService,
        contracts::{ListMessagesOptions, SavedDraft},
        outlook::{OutlookFolderMutation, OutlookRuleOperation},
        service::{Error, OutlookMessageMutation},
    },
    surfaces::{
        filesystem::{FileOperation, FileReply, FileSystemSurface},
        registry::{SurfaceRef, SurfaceRegistry},
        remote_filesystem::RemoteFileSystemSurface,
    },
    tools::email_body_format::{assert_email_body_formatting, email_body_guidance},
    tools::filesystem_resolver::{FileSystemContext, FileSystemResolver},
    tools::list_preview::{ellipsize_text, format_ellipsed_list},
    tools::outlook_rules,
};
use futures_util::future::BoxFuture;
use serde_json::{Value, json};
use std::{path::Path, sync::Arc, time::Duration};
pub struct EmailToolContext {
    pub user_id: Option<String>,
    pub session_id: String,
    pub cancellation: ProcessCancellation,
    pub attachment_project: Option<EmailAttachmentProject>,
}
pub struct EmailAttachmentProject {
    pub root: String,
    pub execution_node_id: Option<String>,
    pub resolver: FileSystemResolver,
    pub registry: Arc<SurfaceRegistry>,
}
/// Must run the existing authenticated tool policy/consent path. No tool input
/// can assert authority. Read calls also need identity and session authorization.
pub type EmailToolAuthorize = Arc<
    dyn Fn(String, Option<String>, String) -> BoxFuture<'static, Result<(), String>> + Send + Sync,
>;
pub type EmailUiControl = Arc<
    dyn Fn(String, Option<String>, Value) -> BoxFuture<'static, Result<(), String>> + Send + Sync,
>;
pub struct EmailTools {
    pub email: Arc<EmailService>,
    pub authorize: EmailToolAuthorize,
    pub ui: Option<EmailUiControl>,
}
fn attachment_path(input: &Value) -> Result<&str, Error> {
    string(input, "path")
        .filter(|path| {
            path.encode_utf16().count() <= 2048
                && !path.contains(':')
                && path.chars().all(|ch| ch >= ' ' && ch != '\u{7f}')
                && path
                    .split(['/', '\\'])
                    .all(|part| !matches!(part, "" | "." | ".."))
        })
        .ok_or_else(|| "Use a relative file path within the active project.".into())
}
async fn project_attachment_surface(context: &EmailToolContext) -> Result<SurfaceRef, Error> {
    let project = context
        .attachment_project
        .as_ref()
        .filter(|project| !project.root.is_empty())
        .ok_or("Open a project before transferring Outlook attachments.")?;
    let surface = project
        .resolver
        .get_fs(
            &project.registry,
            &FileSystemContext {
                session_id: &context.session_id,
                project_root: &project.root,
            },
            None,
        )
        .await?;
    let Some((registered, owner)) = project.registry.surface_with_owner(surface.id()) else {
        return Err("The filesystem surface is no longer available.".into());
    };
    if !Arc::ptr_eq(&registered, &surface)
        || owner
            .as_deref()
            .is_some_and(|owner| Some(owner) != context.user_id.as_deref())
    {
        return Err("The filesystem surface must belong to the active project before transferring Outlook attachments.".into());
    }
    let snapshot = surface.snapshot()?;
    let metadata = &snapshot.metadata;
    if snapshot.session_id != context.session_id
        || metadata
            .get("projectRoot")
            .and_then(Value::as_str)
            .is_none_or(|root| {
                root.replace('\\', "/").trim_end_matches('/')
                    != project.root.replace('\\', "/").trim_end_matches('/')
            })
    {
        return Err("The filesystem surface must belong to the active project before transferring Outlook attachments.".into());
    }
    let remote = (surface.as_ref() as &dyn std::any::Any).is::<RemoteFileSystemSurface>();
    if project.execution_node_id.as_deref().is_some_and(|node| {
        if node == "gateway" {
            remote
        } else {
            !remote
                || owner.is_none()
                || metadata.get("nodeId").and_then(Value::as_str) != Some(node)
        }
    }) {
        return Err(
            "Open the remote project on its device before transferring Outlook attachments.".into(),
        );
    }
    Ok(surface)
}
async fn read_project_attachment(context: &EmailToolContext, path: &str) -> Result<Vec<u8>, Error> {
    use crate::services::email::transport::OUTLOOK_ATTACHMENT_LIMIT;
    let surface = project_attachment_surface(context).await?;
    let surface = surface.as_ref() as &dyn std::any::Any;
    let invalid = || "Choose a project file up to 25 MiB.";
    if let Some(remote) = surface.downcast_ref::<RemoteFileSystemSurface>() {
        let info = remote
            .stat_file(path)
            .await
            .map_err(|error| error.to_string())?;
        if info["isDirectory"].as_bool() != Some(false)
            || info["size"]
                .as_u64()
                .is_none_or(|size| size > OUTLOOK_ATTACHMENT_LIMIT as u64)
        {
            return Err(invalid().into());
        }
        let bytes = remote
            .read_binary(path)
            .await
            .map_err(|error| error.to_string())?;
        if bytes.len() > OUTLOOK_ATTACHMENT_LIMIT {
            return Err(invalid().into());
        }
        return Ok(bytes);
    }
    let fs = surface
        .downcast_ref::<FileSystemSurface>()
        .ok_or_else(invalid)?;
    match fs
        .execute(FileOperation::ReadBinaryLimited {
            path: path.into(),
            max_bytes: OUTLOOK_ATTACHMENT_LIMIT as u64,
        })
        .await
        .map_err(|error| error.to_string())?
    {
        FileReply::Bytes(bytes) => Ok(bytes),
        _ => Err(invalid().into()),
    }
}
fn failure(message: impl ToString) -> Value {
    json!({"ok":false,"message":message.to_string()})
}
fn outlook_saved_draft(draft: SavedDraft) -> Value {
    let mut data = json!({"folder": draft.folder});
    if let Some(id) = draft.message_id {
        data["messageId"] = json!(id);
    }
    if let Some(id) = draft.thread_id {
        data["threadId"] = json!(id);
    }
    data
}

fn success(message: impl ToString) -> Value {
    json!({"ok":true,"message":message.to_string()})
}
fn string<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str)
}
fn required<'a>(v: &'a Value, key: &str) -> Result<&'a str, String> {
    string(v, key)
        .filter(|s| {
            !s.is_empty() && s.encode_utf16().count() <= 2048 && !s.contains(['\r', '\n', '\0'])
        })
        .ok_or_else(|| format!("{key} is required"))
}
fn labels(v: &Value, key: &str) -> Result<Vec<String>, String> {
    match v.get(key) {
        None => Ok(vec![]),
        Some(Value::Array(a)) if a.len() <= 100 => a
            .iter()
            .map(|v| {
                v.as_str()
                    .filter(|s| s.len() <= 1024)
                    .map(String::from)
                    .ok_or("Invalid email label".into())
            })
            .collect(),
        _ => Err("Invalid email label list".into()),
    }
}
fn utf16(s: &str) -> Utf16Text {
    Utf16Text(s.encode_utf16().collect())
}
fn render(s: Utf16Text) -> String {
    String::from_utf16_lossy(&s.0)
}
fn optional_string_field<'a>(
    input: &'a Value,
    key: &str,
    valid: impl FnOnce(&str) -> bool,
) -> Result<Option<&'a str>, String> {
    match input.get(key) {
        None => Ok(None),
        Some(value) => value
            .as_str()
            .filter(|value| valid(value))
            .map(Some)
            .ok_or_else(|| format!("{key}: Invalid value")),
    }
}

fn outlook_identifier(value: &str) -> bool {
    !matches!(value, "" | "." | "..") && value.encode_utf16().count() <= 2048
}

fn require_only_fields(input: &Value, allowed: &[&str]) -> Result<(), String> {
    let fields = input
        .as_object()
        .ok_or("Email tool input must be an object")?;
    if let Some(extra) = fields.keys().find(|key| !allowed.contains(&key.as_str())) {
        return Err(format!("input: Unrecognized key: {extra}"));
    }
    Ok(())
}

fn outlook_draft_ids(input: &Value) -> Result<(Option<&str>, &str), String> {
    let account = optional_string_field(input, "accountId", outlook_identifier)?;
    let id = optional_string_field(input, "id", outlook_identifier)?.ok_or("id: Required")?;
    Ok((account, id))
}

fn outlook_draft_recipients<'a>(input: &'a Value, key: &str) -> Result<Option<&'a str>, String> {
    optional_string_field(input, key, |value| {
        value.encode_utf16().count() <= 8192
            && (value.is_empty()
                || value.split([',', ';']).all(|address| {
                    crate::services::email::connection::validate_email(address).is_ok()
                }))
    })
}

pub fn metadata(has_ui: bool) -> Value {
    let identifier = json!({"type":"string","minLength":1,"maxLength":2048});
    let cursor = json!({"type":"string","minLength":1,"maxLength":8192});
    let transfer_action = json!({"type":"string","enum":["move","copy"]});
    let display_name = json!({"type":"string","minLength":1,"maxLength":255});
    let mut result = Vec::new();
    for (name, risk, description, properties, required) in [
        (
            "email_accounts",
            "low",
            "List connected email account ids and addresses. Use accountId when multiple mailboxes are connected.",
            json!({}),
            vec![],
        ),
        (
            "email_folders",
            "low",
            "List mailbox folders with IDs. For Outlook, pass parentFolderId to list subfolders and use nextCursor to page.",
            json!({"accountId":identifier,"parentFolderId":identifier,"cursor":{"type":"string","minLength":1,"maxLength":8192}}),
            vec![],
        ),
        (
            "email_folder_create",
            "medium",
            "Create a top-level Outlook folder or a subfolder under parentFolderId.",
            json!({"accountId":identifier,"parentFolderId":identifier,"name":display_name}),
            vec!["name"],
        ),
        (
            "email_folder_rename",
            "medium",
            "Rename an Outlook folder.",
            json!({"accountId":identifier,"folderId":identifier,"name":display_name}),
            vec!["folderId", "name"],
        ),
        (
            "email_folder_move",
            "medium",
            "Move an Outlook folder and its contents under a different parent. Use msgfolderroot for the mailbox root.",
            json!({"accountId":identifier,"folderId":identifier,"destinationId":identifier}),
            vec!["folderId", "destinationId"],
        ),
        (
            "email_folder_copy",
            "medium",
            "Copy an Outlook folder and its contents under a different parent. Use msgfolderroot for the mailbox root.",
            json!({"accountId":identifier,"folderId":identifier,"destinationId":identifier}),
            vec!["folderId", "destinationId"],
        ),
        (
            "email_folder_delete",
            "high",
            "Delete an Outlook folder and its contents.",
            json!({"accountId":identifier,"folderId":identifier}),
            vec!["folderId"],
        ),
        (
            "email_message_state",
            "medium",
            "Mark an Outlook message read or unread, set its importance, or set, clear or complete its native follow-up flag. Provide at least one change.",
            json!({"accountId":identifier,"id":identifier,"isRead":{"type":"boolean"},"flagStatus":{"type":"string","enum":["flagged","notFlagged","complete"]},"importance":{"type":"string","enum":["low","normal","high"]}}),
            vec!["id"],
        ),
        (
            "email_message_transfer",
            "medium",
            "Move or copy an Outlook message to a folder. To archive, move it to 'archive'. Returns the new message ID.",
            json!({"accountId":identifier,"id":identifier,"action":transfer_action,"destinationId":identifier}),
            vec!["id", "action", "destinationId"],
        ),
        (
            "email_message_transfer_many",
            "medium",
            "Move or copy up to 10 explicitly selected Outlook messages, in order. Stops at the first error and returns each successful transfer's new message ID and the remaining IDs.",
            json!({"accountId":identifier,"ids":{"type":"array","items":identifier,"minItems":1,"maxItems":10,"uniqueItems":true},"action":transfer_action,"destinationId":identifier}),
            vec!["ids", "action", "destinationId"],
        ),
        (
            "email_list",
            "low",
            "List recent emails from a connected mailbox. Returns message summaries with ids for email_read, email_tag or email_delete.",
            json!({"accountId":{"type":"string"},"folder":{"type":"string"},"query":{"type":"string"},"limit":{"type":"number"}}),
            vec![],
        ),
        (
            "email_read",
            "low",
            "Read the full content (headers + body) of a single email by its message id.",
            json!({"id":{"type":"string"},"accountId":{"type":"string"}}),
            vec!["id"],
        ),
        (
            "email_send",
            "medium",
            "Send an email, or reply to an existing message when replyToMessageId is set. Provide to/subject/body for a new message.",
            json!({"to":{"type":"string"},"subject":{"type":"string"},"body":{"type":"string","description":email_body_guidance()},"cc":{"type":"string"},"bcc":{"type":"string"},"replyToMessageId":{"type":"string"},"html":{"type":"boolean"},"includeSignature":{"type":"boolean"},"accountId":{"type":"string"}}),
            vec!["body"],
        ),
        (
            "email_draft",
            "medium",
            "Save a new unsent email in the selected mailbox's Drafts folder. The recipient and subject can be left blank for later editing.",
            json!({"to":{"type":"string"},"subject":{"type":"string"},"body":{"type":"string","description":email_body_guidance()},"cc":{"type":"string"},"bcc":{"type":"string"},"html":{"type":"boolean"},"includeSignature":{"type":"boolean"},"accountId":{"type":"string"}}),
            vec!["body"],
        ),
        (
            "email_conversation_draft",
            "medium",
            "Save an unsent Outlook reply, reply-all, or forward draft from an existing message. Outlook supplies the quoted message. Forward requires recipients.",
            json!({"id":{"type":"string"},"action":{"type":"string","enum":["reply","replyAll","forward"]},"comment":{"type":"string"},"to":{"type":"string"},"accountId":{"type":"string"}}),
            vec!["id", "action"],
        ),
        (
            "email_draft_update",
            "medium",
            "Edit an existing Outlook draft in place. Omitted fields stay as they are. Empty recipient fields clear those recipients.",
            json!({"id":{"type":"string"},"patch":{"type":"object"},"accountId":{"type":"string"}}),
            vec!["id", "patch"],
        ),
        (
            "email_draft_send",
            "high",
            "Send an existing Outlook draft as it currently stands, including its recipients, body and attachments. Use email_read and email_attachments to review it first.",
            json!({"id":{"type":"string"},"accountId":{"type":"string"}}),
            vec!["id"],
        ),
        (
            "email_draft_attachment_add",
            "high",
            "Attach a project file up to 25 MiB to an unsent Outlook draft. The file is uploaded to your Outlook mailbox for later sending.",
            json!({"id":{"type":"string"},"path":{"type":"string","minLength":1,"maxLength":2048},"accountId":{"type":"string"}}),
            vec!["id", "path"],
        ),
        (
            "email_rules",
            "low",
            "List Outlook inbox rules, their order, enabled state, conditions, exceptions and actions.",
            json!({"accountId":identifier,"cursor":cursor}),
            vec![],
        ),
        (
            "email_rule_create",
            "high",
            "Create a server-side Outlook rule for future inbox mail. Specify sequence, enabled state, conditions and actions. Conditions {} match all incoming messages.",
            json!({"accountId":identifier,"rule":outlook_rules::schema(false)}),
            vec!["rule"],
        ),
        (
            "email_rule_update",
            "high",
            "Update an Outlook inbox rule. Enable or disable it with isEnabled, reorder it with sequence, or replace its conditions, exceptions or actions. Omitted fields stay as they are.",
            json!({"accountId":identifier,"ruleId":identifier,"patch":outlook_rules::schema(true)}),
            vec!["ruleId", "patch"],
        ),
        (
            "email_rule_delete",
            "high",
            "Delete an Outlook inbox rule permanently.",
            json!({"accountId":identifier,"ruleId":identifier}),
            vec!["ruleId"],
        ),
        (
            "email_attachment_save",
            "medium",
            "Save an Outlook attachment up to 25 MiB to a new file in the gateway-local active project.",
            json!({"accountId":identifier,"id":identifier,"attachmentId":identifier,"path":identifier}),
            vec!["id", "attachmentId", "path"],
        ),
        (
            "email_attachments",
            "low",
            "List Outlook message attachments with IDs and sizes. Pass nextCursor to page.",
            json!({"accountId":identifier,"id":identifier,"cursor":{"type":"string","minLength":1,"maxLength":8192}}),
            vec!["id"],
        ),
        (
            "email_draft_attachment_remove",
            "medium",
            "Remove an attachment from an unsent Outlook draft.",
            json!({"id":{"type":"string"},"attachmentId":{"type":"string"},"accountId":{"type":"string"}}),
            vec!["id", "attachmentId"],
        ),
        (
            "email_tag",
            "medium",
            "Add or remove labels (Gmail) / categories (Outlook) on a message. New Gmail labels are created automatically.",
            json!({"id":{"type":"string"},"accountId":{"type":"string"},"add":{"type":"array","items":{"type":"string"}},"remove":{"type":"array","items":{"type":"string"}}}),
            vec!["id"],
        ),
        (
            "email_delete",
            "high",
            "Move an email to trash / deleted items by its message id.",
            json!({"id":{"type":"string"},"accountId":{"type":"string"}}),
            vec!["id"],
        ),
        (
            "email_view",
            "low",
            "Display an email as a rendered card with action=open and messageId. Use navigate to open the Email page, compose for a draft, or refresh to reload it.",
            json!({"action":{"type":"string","enum":["navigate","open","compose","refresh"]},"accountId":{"type":"string"},"folder":{"type":"string"},"messageId":{"type":"string"},"to":{"type":"string"},"subject":{"type":"string"},"body":{"type":"string"},"replyToMessageId":{"type":"string"}}),
            vec!["action"],
        ),
    ] {
        if name == "email_view" && !has_ui {
            continue;
        }
        let mut params = json!({"type":"object","properties":properties});
        if !required.is_empty() {
            params["required"] = json!(required);
        }
        if matches!(
            name,
            "email_folders" | "email_attachments" | "email_attachment_save"
        ) || name.starts_with("email_folder_")
            || name.starts_with("email_message_")
            || name.starts_with("email_draft_")
            || name == "email_conversation_draft"
            || name == "email_rules"
            || name.starts_with("email_rule_")
        {
            params["additionalProperties"] = json!(false);
        }
        let mut definition = json!({"name":name,"description":description,"tier":"standard","category":"web","source":"builtin","risk":risk,"parameters":params});
        if matches!(
            name,
            "email_folder_delete" | "email_draft_attachment_add" | "email_draft_send"
        ) || name.starts_with("email_rule_")
        {
            definition["defaultConsentLevel"] = json!("always");
        }
        result.push(definition);
    }
    json!(result)
}
impl EmailTools {
    async fn control(&self, context: &EmailToolContext, data: Value) -> Result<(), String> {
        let ui = self
            .ui
            .as_ref()
            .ok_or("Email page control is not connected")?;
        tokio::time::timeout(
            Duration::from_secs(2),
            ui(context.session_id.clone(), context.user_id.clone(), data),
        )
        .await
        .map_err(|_| "Email page control timed out".to_string())?
    }
    async fn outlook_draft_write_result(
        &self,
        context: &EmailToolContext,
        message: &str,
        account_id: String,
        mut data: Value,
    ) -> Value {
        let _ = self
            .control(context, json!({"action":"refresh","accountId":account_id}))
            .await;
        data["accountId"] = json!(account_id);
        json!({"ok":true,"message":message,"data":data})
    }

    pub async fn execute(&self, name: &str, input: &Value, context: &EmailToolContext) -> Value {
        if context.cancellation.is_cancelled() {
            return failure("Email operation cancelled");
        }
        if ![
            "email_folders",
            "email_folder_create",
            "email_folder_rename",
            "email_folder_move",
            "email_folder_copy",
            "email_folder_delete",
            "email_message_state",
            "email_message_transfer",
            "email_message_transfer_many",
            "email_accounts",
            "email_list",
            "email_read",
            "email_send",
            "email_draft",
            "email_conversation_draft",
            "email_draft_update",
            "email_draft_send",
            "email_attachments",
            "email_attachment_save",
            "email_rules",
            "email_rule_create",
            "email_rule_update",
            "email_rule_delete",
            "email_draft_attachment_remove",
            "email_draft_attachment_add",
            "email_tag",
            "email_delete",
            "email_view",
        ]
        .contains(&name)
        {
            return failure("Unknown email tool");
        }
        // A trusted no-auth local owner may be represented by None, matching
        // the service; only the host's authorization callback can permit it.
        let work = async {
            let authorize = (self.authorize)(
                name.into(),
                context.user_id.clone(),
                context.session_id.clone(),
            );
            tokio::select! {
                _ = context.cancellation.wait_cancelled() => return Err("Email operation cancelled".into()),
                result = authorize => result?,
            }
            self.dispatch(name, input, context).await
        };
        tokio::select! {
            biased;
            _=context.cancellation.wait_cancelled(), if name != "email_message_transfer_many" =>failure("Email operation cancelled; any in-flight send may have completed"),
            result=tokio::time::timeout(Duration::from_secs(60),work)=>match result {Ok(Ok(v))=>v,Ok(Err(e))=>failure(e),Err(_)=>failure("Email operation timed out; any in-flight send may have completed")}
        }
    }
    async fn dispatch_rules(
        &self,
        name: &str,
        input: &Value,
        context: &EmailToolContext,
    ) -> Result<Value, Error> {
        let allowed: &[&str] = match name {
            "email_rules" => &["accountId", "cursor"],
            "email_rule_create" => &["accountId", "rule"],
            "email_rule_update" => &["accountId", "ruleId", "patch"],
            "email_rule_delete" => &["accountId", "ruleId"],
            _ => return Err("Unknown Outlook inbox rule tool".into()),
        };
        require_only_fields(input, allowed)?;
        let account = optional_string_field(input, "accountId", outlook_identifier)?;
        let rule_id = || {
            optional_string_field(input, "ruleId", outlook_identifier)?
                .ok_or_else(|| "ruleId: Required".to_owned())
        };
        let (operation, message) = match name {
            "email_rules" => (
                OutlookRuleOperation::List {
                    cursor: optional_string_field(input, "cursor", |value| {
                        !value.is_empty() && value.encode_utf16().count() <= 8192
                    })?,
                },
                "Outlook inbox rules listed.",
            ),
            "email_rule_create" => (
                OutlookRuleOperation::Create {
                    rule: outlook_rules::normalize(&input["rule"], false)?,
                },
                "Outlook inbox rule created.",
            ),
            "email_rule_update" => (
                OutlookRuleOperation::Update {
                    id: rule_id()?,
                    patch: outlook_rules::normalize(&input["patch"], true)?,
                },
                "Outlook inbox rule updated.",
            ),
            "email_rule_delete" => (
                OutlookRuleOperation::Delete { id: rule_id()? },
                "Outlook inbox rule deleted.",
            ),
            _ => unreachable!("unknown inbox rule tool"),
        };
        let mutates = operation.mutates();
        let (account, mut data) = self
            .email
            .outlook_inbox_rules(context.user_id.as_deref(), account, operation)
            .await?;
        if mutates {
            let _ = self
                .control(context, json!({"action":"refresh","accountId":account}))
                .await;
        }
        data["accountId"] = json!(account);
        Ok(json!({"ok":true,"message":message,"data":data}))
    }

    async fn dispatch_folders(
        &self,
        name: &str,
        input: &Value,
        context: &EmailToolContext,
    ) -> Result<Value, Error> {
        let user = context.user_id.as_deref();
        let allowed: &[&str] = match name {
            "email_folders" => &["accountId", "parentFolderId", "cursor"],
            "email_folder_create" => &["accountId", "name", "parentFolderId"],
            "email_folder_rename" => &["accountId", "folderId", "name"],
            "email_folder_move" | "email_folder_copy" => {
                &["accountId", "folderId", "destinationId"]
            }
            "email_folder_delete" => &["accountId", "folderId"],
            _ => return Err("Unknown email folder tool".into()),
        };
        require_only_fields(input, allowed)?;
        let identifier = |key| optional_string_field(input, key, outlook_identifier);
        let account = identifier("accountId")?;
        if name == "email_folders" {
            let parent = identifier("parentFolderId")?;
            let cursor = optional_string_field(input, "cursor", |value| {
                !value.is_empty() && value.encode_utf16().count() <= 8192
            })?;
            let data = self
                .email
                .list_folder_page(user, account, parent, cursor)
                .await?;
            let count = data["folders"]
                .as_array()
                .ok_or("Invalid email folder response")?
                .len();
            return Ok(json!({"ok":true,"message":format!("{count} folder(s)."),"data":data}));
        }
        let required_id = |key| identifier(key)?.ok_or_else(|| format!("{key}: Required"));
        let display_name = || {
            optional_string_field(input, "name", |value| {
                let size = value.trim().encode_utf16().count();
                (1..=255).contains(&size)
            })?
            .map(str::trim)
            .ok_or_else(|| "name: Required".to_string())
        };
        let (mutation, message) = match name {
            "email_folder_create" => (
                OutlookFolderMutation::Create {
                    name: display_name()?,
                    parent: identifier("parentFolderId")?,
                },
                "Outlook folder created.",
            ),
            "email_folder_rename" => (
                OutlookFolderMutation::Rename {
                    id: required_id("folderId")?,
                    name: display_name()?,
                },
                "Outlook folder renamed.",
            ),
            "email_folder_move" | "email_folder_copy" => {
                let copy = name == "email_folder_copy";
                (
                    OutlookFolderMutation::Transfer {
                        id: required_id("folderId")?,
                        destination: required_id("destinationId")?,
                        copy,
                    },
                    if copy {
                        "Outlook folder copied."
                    } else {
                        "Outlook folder moved."
                    },
                )
            }
            "email_folder_delete" => (
                OutlookFolderMutation::Delete {
                    id: required_id("folderId")?,
                },
                "Outlook folder deleted.",
            ),
            _ => return Err("Unknown email folder mutation".into()),
        };
        let (account_id, folder) = self
            .email
            .mutate_outlook_folder(user, account, mutation)
            .await?;
        let _ = self
            .control(context, json!({"action":"refresh","accountId":account_id}))
            .await;
        let mut data = match folder {
            Some(folder) => serde_json::to_value(folder)?,
            None => json!({}),
        };
        data["accountId"] = json!(account_id);
        Ok(json!({"ok":true,"message":message,"data":data}))
    }

    async fn dispatch_outlook_message(
        &self,
        name: &str,
        input: &Value,
        context: &EmailToolContext,
    ) -> Result<Value, Error> {
        let identify = |key| optional_string_field(input, key, outlook_identifier);
        let required_id = |key| identify(key)?.ok_or_else(|| format!("{key}: Required"));
        let (mutation, success, batch_size) = if name == "email_message_state" {
            require_only_fields(
                input,
                &["accountId", "id", "isRead", "flagStatus", "importance"],
            )?;
            let mut patch = json!({});
            if let Some(read) = input.get("isRead") {
                patch["isRead"] = json!(read.as_bool().ok_or("isRead: Invalid value")?);
            }
            if let Some(flag) = optional_string_field(input, "flagStatus", |flag| {
                matches!(flag, "flagged" | "notFlagged" | "complete")
            })? {
                patch["flag"] = json!({"flagStatus": flag});
            }
            if let Some(importance) = optional_string_field(input, "importance", |importance| {
                matches!(importance, "low" | "normal" | "high")
            })? {
                patch["importance"] = json!(importance);
            }
            if patch == json!({}) {
                return Err("Provide isRead, flagStatus or importance.".into());
            }
            (
                OutlookMessageMutation::State {
                    id: required_id("id")?,
                    patch,
                },
                "Outlook message updated.",
                None,
            )
        } else {
            let many = name == "email_message_transfer_many";
            let key = if many { "ids" } else { "id" };
            require_only_fields(input, &["accountId", key, "action", "destinationId"])?;
            let destination = required_id("destinationId")?;
            let action =
                optional_string_field(input, "action", |action| matches!(action, "move" | "copy"))?
                    .ok_or("action: Required")?;
            let copy = action == "copy";
            if many {
                let values = input["ids"]
                    .as_array()
                    .filter(|ids| (1..=10).contains(&ids.len()))
                    .ok_or("Provide between 1 and 10 message IDs.")?;
                let mut ids = Vec::with_capacity(values.len());
                for value in values {
                    let id = value
                        .as_str()
                        .filter(|id| outlook_identifier(id))
                        .ok_or("ids: Invalid value")?;
                    if ids.contains(&id) {
                        return Err("Provide distinct message IDs.".into());
                    }
                    ids.push(id);
                }
                let size = ids.len();
                (
                    OutlookMessageMutation::TransferMany {
                        ids,
                        destination,
                        copy,
                    },
                    "",
                    Some(size),
                )
            } else {
                (
                    OutlookMessageMutation::Transfer {
                        id: required_id("id")?,
                        destination,
                        copy,
                    },
                    "Outlook message transferred.",
                    None,
                )
            }
        };
        let (account, mut data) = self
            .email
            .mutate_outlook_message(
                context.user_id.as_deref(),
                identify("accountId")?,
                mutation,
                &context.cancellation,
            )
            .await?;
        let _ = self
            .control(context, json!({"action":"refresh","accountId":account}))
            .await;
        data["accountId"] = json!(account);
        let mut message = success.to_owned();
        let error = data["error"].as_str();
        if let Some(total) = batch_size {
            let transferred = data["transferred"]
                .as_array()
                .ok_or("Invalid transfer response")?
                .len();
            message = format!("{transferred}/{total} Outlook messages transferred.");
            if let Some(error) = error {
                message.push(' ');
                message.push_str(error);
                if data.get("unconfirmedId").is_some() {
                    message.push_str(
                        " Check the destination for the unconfirmed message before retrying.",
                    );
                }
            }
        }
        Ok(json!({"ok":error.is_none(),"message":message,"data":data}))
    }

    async fn dispatch(
        &self,
        name: &str,
        input: &Value,
        context: &EmailToolContext,
    ) -> Result<Value, Error> {
        if !input.is_object() {
            return Err("Email tool input must be an object".into());
        }
        let user = context.user_id.as_deref();
        let account = string(input, "accountId");
        match name {
            "email_rules" | "email_rule_create" | "email_rule_update" | "email_rule_delete" => {
                self.dispatch_rules(name, input, context).await
            }
            "email_folders"
            | "email_folder_create"
            | "email_folder_rename"
            | "email_folder_move"
            | "email_folder_copy"
            | "email_folder_delete" => self.dispatch_folders(name, input, context).await,
            "email_message_state" | "email_message_transfer" | "email_message_transfer_many" => {
                self.dispatch_outlook_message(name, input, context).await
            }
            "email_accounts" => {
                let accounts=self.email.list_accounts(user).await?.into_iter().map(|a|json!({"id":a.id,"email":a.email,"provider":a.provider,"displayName":a.display_name,"status":a.status})).collect::<Vec<_>>();
                Ok(
                    json!({"ok":true,"message":format!("{} connected email account(s).",accounts.len()),"data":{"accounts":accounts}}),
                )
            }
            "email_list" => {
                let data = self
                    .email
                    .list_messages(
                        user,
                        account,
                        ListMessagesOptions {
                            folder: string(input, "folder").map(String::from),
                            query: string(input, "query").map(String::from),
                            limit: input["limit"].as_f64(),
                        },
                    )
                    .await?;
                let messages = data["messages"]
                    .as_array()
                    .ok_or("Invalid email list response")?;
                let lines = messages
                    .iter()
                    .map(|m| {
                        let date = string(m, "date").unwrap_or("");
                        let date = if date.contains('T') {
                            date.chars().take(16).collect::<String>().replace('T', " ")
                        } else {
                            date.into()
                        };
                        let subject = string(m, "subject")
                            .filter(|s| !s.is_empty())
                            .or_else(|| string(m, "snippet"))
                            .unwrap_or("");
                        let flags = format!(
                            "{}{}",
                            if m["unread"] == true { " [unread]" } else { "" },
                            if m["hasAttachments"] == true {
                                " [attachments]"
                            } else {
                                ""
                            }
                        );
                        utf16(&format!(
                            "• {date} — {}: {}{flags}",
                            string(m, "from").unwrap_or(""),
                            render(ellipsize_text(
                                &subject.encode_utf16().collect::<Vec<_>>(),
                                None
                            ))
                        ))
                    })
                    .collect::<Vec<_>>();
                let preview = render(format_ellipsed_list(&lines, Some(15.0)));
                let mut message = format!(
                    "{} message(s) from {}",
                    messages.len(),
                    data["account"]["email"].as_str().unwrap_or("")
                );
                if lines.is_empty() {
                    message.push('.');
                } else {
                    message.push_str(":\n");
                    message.push_str(&preview);
                }
                Ok(
                    json!({"ok":true,"message":message,"data":{"account":{"id":data["account"]["id"],"email":data["account"]["email"],"provider":data["account"]["provider"]},"messages":messages}}),
                )
            }
            "email_read" => {
                let id = required(input, "id")?;
                let resolved = self.email.resolve_account(user, account).await?;
                let message = self.email.get_message(user, Some(&resolved.id), id).await?;
                let body = if !message.body_text.is_empty() {
                    message.body_text.clone()
                } else {
                    let plain = regex::Regex::new(r"<[^>]+>")
                        .unwrap()
                        .replace_all(&message.body_html, " ");
                    plain.split_whitespace().collect::<Vec<_>>().join(" ")
                };
                let mut data = serde_json::to_value(&message)?;
                data["body"] = json!(body);
                data["accountId"] = json!(resolved.id);
                Ok(
                    json!({"ok":true,"message":format!("{} — from {}",message.summary.subject,message.summary.from),"data":data}),
                )
            }
            "email_send" => {
                let mut body = serde_json::Map::new();
                for key in [
                    "to",
                    "subject",
                    "body",
                    "cc",
                    "bcc",
                    "replyToMessageId",
                    "html",
                    "includeSignature",
                ] {
                    if let Some(value) = input.get(key) {
                        body.insert(key.into(), value.clone());
                    }
                }
                for key in ["to", "subject"] {
                    body.entry(key.to_string()).or_insert(json!(""));
                }
                // Mirror TS email-tools: assert formatting before sending.
                assert_email_body_formatting(
                    string(input, "body"),
                    input.get("html").and_then(Value::as_bool).unwrap_or(false),
                )?;
                self.email
                    .send_message(user, account, Value::Object(body))
                    .await?;
                let _ = self
                    .control(context, json!({"action":"refresh","accountId":account}))
                    .await;
                Ok(success(
                    if string(input, "replyToMessageId").is_some_and(|s| !s.is_empty()) {
                        "Reply sent.".into()
                    } else {
                        format!(
                            "Email sent to {}.",
                            string(input, "to").unwrap_or("undefined")
                        )
                    },
                ))
            }
            "email_draft" => {
                let mut body = serde_json::Map::new();
                for key in [
                    "to",
                    "subject",
                    "body",
                    "cc",
                    "bcc",
                    "html",
                    "includeSignature",
                ] {
                    if let Some(value) = input.get(key) {
                        body.insert(key.into(), value.clone());
                    }
                }
                for key in ["to", "subject"] {
                    body.entry(key.to_string()).or_insert(json!(""));
                }
                assert_email_body_formatting(
                    string(input, "body"),
                    input.get("html").and_then(Value::as_bool).unwrap_or(false),
                )?;
                let saved = self
                    .email
                    .create_draft(user, account, Value::Object(body))
                    .await?;
                let _ = self
                    .control(context, json!({"action":"refresh","accountId":account}))
                    .await;
                Ok(json!({"ok":true,"message":"Email saved to Drafts.","data":saved}))
            }
            "email_conversation_draft" => {
                require_only_fields(input, &["id", "action", "comment", "to", "accountId"])?;
                let (account, id) = outlook_draft_ids(input)?;
                let action = optional_string_field(input, "action", |value| {
                    matches!(value, "reply" | "replyAll" | "forward")
                })?
                .ok_or("action: Required")?;
                let comment = optional_string_field(input, "comment", |value| {
                    value.encode_utf16().count() <= 500_000
                })?;
                let to = outlook_draft_recipients(input, "to")?;
                if (action == "forward" && to.is_none_or(str::is_empty))
                    || (action != "forward" && to.is_some())
                {
                    return Err(
                        "Provide to for a forward. Outlook supplies recipients for replies.".into(),
                    );
                }
                assert_email_body_formatting(comment, false)?;
                let (account, saved) = self
                    .email
                    .create_conversation_draft(user, account, id, action, comment, to)
                    .await?;
                Ok(self
                    .outlook_draft_write_result(
                        context,
                        "Outlook conversation draft saved.",
                        account,
                        outlook_saved_draft(saved),
                    )
                    .await)
            }
            "email_draft_update" => {
                require_only_fields(input, &["id", "patch", "accountId"])?;
                let (account, id) = outlook_draft_ids(input)?;
                let patch = input.get("patch").ok_or("patch: Required")?;
                require_only_fields(patch, &["to", "cc", "bcc", "subject", "body", "html"])?;
                if patch.as_object().is_some_and(serde_json::Map::is_empty) {
                    return Err("patch: Provide at least one draft field to update.".into());
                }
                for key in ["to", "cc", "bcc"] {
                    outlook_draft_recipients(patch, key)?;
                }
                optional_string_field(patch, "subject", |value| {
                    value.encode_utf16().count() <= 998
                })?;
                let body = optional_string_field(patch, "body", |value| {
                    value.encode_utf16().count() <= 500_000
                })?;
                let html = match patch.get("html") {
                    Some(value) => {
                        if body.is_none() {
                            return Err("patch: Provide a body when setting html.".into());
                        }
                        value.as_bool().ok_or("patch.html: Invalid value")?
                    }
                    None => false,
                };
                assert_email_body_formatting(body, html)?;
                let (account, saved) = self.email.update_draft(user, account, id, patch).await?;
                Ok(self
                    .outlook_draft_write_result(
                        context,
                        "Outlook draft updated.",
                        account,
                        outlook_saved_draft(saved),
                    )
                    .await)
            }
            "email_draft_send" => {
                require_only_fields(input, &["id", "accountId"])?;
                let (account, id) = outlook_draft_ids(input)?;
                let (account, data) = self.email.send_draft(user, account, id).await?;
                Ok(self
                    .outlook_draft_write_result(
                        context,
                        "Outlook accepted the draft for sending.",
                        account,
                        data,
                    )
                    .await)
            }
            "email_draft_attachment_add" => {
                require_only_fields(input, &["id", "path", "accountId"])?;
                let (account, id) = outlook_draft_ids(input)?;
                let path = attachment_path(input)?;
                let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
                let (account, attachment) = self
                    .email
                    .add_draft_attachment(
                        user,
                        account,
                        id,
                        name,
                        read_project_attachment(context, path),
                    )
                    .await?;
                Ok(self
                    .outlook_draft_write_result(
                        context,
                        "File attached to the Outlook draft.",
                        account,
                        json!(attachment),
                    )
                    .await)
            }
            "email_attachment_save" => {
                require_only_fields(input, &["accountId", "id", "attachmentId", "path"])?;
                let account = optional_string_field(input, "accountId", outlook_identifier)?;
                let id = optional_string_field(input, "id", outlook_identifier)?
                    .ok_or("id: Required")?;
                let attachment = optional_string_field(input, "attachmentId", outlook_identifier)?
                    .ok_or("attachmentId: Required")?;
                let path = attachment_path(input)?;
                let surface = project_attachment_surface(context).await?;
                let local = (surface.as_ref() as &dyn std::any::Any)
                    .downcast_ref::<FileSystemSurface>()
                    .ok_or("Saving Outlook attachments requires a gateway-local project.")?;
                let project = context
                    .attachment_project
                    .as_ref()
                    .ok_or("Open a project before transferring Outlook attachments.")?;
                let (account, metadata, bytes) = self
                    .email
                    .download_outlook_attachment(user, account, id, attachment)
                    .await?;
                let size = bytes.len();
                local
                    .write_new_binary(
                        Path::new(&project.root),
                        path,
                        bytes,
                        context.cancellation.clone(),
                    )
                    .await
                    .map_err(|error| error.to_string())?;
                let mut data =
                    json!({"accountId":account,"path":path,"name":metadata.name,"size":size});
                if let Some(content_type) = metadata.content_type {
                    data["contentType"] = json!(content_type);
                }
                Ok(
                    json!({"ok":true,"message":"Outlook attachment saved to the project.","data":data}),
                )
            }
            "email_attachments" => {
                require_only_fields(input, &["accountId", "id", "cursor"])?;
                let account = optional_string_field(input, "accountId", outlook_identifier)?;
                let id = optional_string_field(input, "id", outlook_identifier)?
                    .ok_or("id: Required")?;
                let cursor = optional_string_field(input, "cursor", |value| {
                    !value.is_empty() && value.encode_utf16().count() <= 8192
                })?;
                let data = self
                    .email
                    .list_outlook_attachment_page(user, account, id, cursor)
                    .await?;
                Ok(json!({"ok":true,"message":"Outlook attachments listed.","data":data}))
            }
            "email_draft_attachment_remove" => {
                require_only_fields(input, &["id", "attachmentId", "accountId"])?;
                let (account, id) = outlook_draft_ids(input)?;
                let attachment_id =
                    optional_string_field(input, "attachmentId", outlook_identifier)?
                        .ok_or("attachmentId: Required")?;
                let account = self
                    .email
                    .remove_draft_attachment(user, account, id, attachment_id)
                    .await?;
                Ok(self
                    .outlook_draft_write_result(
                        context,
                        "Outlook draft attachment removed.",
                        account,
                        json!({}),
                    )
                    .await)
            }
            "email_tag" => {
                self.email
                    .tag_message(
                        user,
                        account,
                        required(input, "id")?,
                        labels(input, "add")?,
                        labels(input, "remove")?,
                    )
                    .await?;
                let _ = self
                    .control(context, json!({"action":"refresh","accountId":account}))
                    .await;
                Ok(success("Tags updated."))
            }
            "email_delete" => {
                self.email
                    .delete_message(user, account, required(input, "id")?)
                    .await?;
                let _ = self
                    .control(context, json!({"action":"refresh","accountId":account}))
                    .await;
                Ok(success("Message moved to trash."))
            }
            "email_view" => {
                let action = required(input, "action")?;
                if !["navigate", "open", "compose", "refresh"].contains(&action) {
                    return Err("Invalid email view action".into());
                }
                if action == "open" {
                    let id = required(input, "messageId")?;
                    let a = self.email.resolve_account(user, account).await?;
                    let message = self.email.get_message(user, Some(&a.id), id).await?;
                    return Ok(
                        json!({"ok":true,"message":format!("Email: {} — {}",message.summary.subject,message.summary.from),"data":{"accountId":a.id,"message":message}}),
                    );
                }
                if let Some(account) = account
                    && self.email.get_account(user, account).await?.is_none()
                {
                    return Err("Account not found".into());
                }
                let mut data = serde_json::Map::new();
                for key in [
                    "action",
                    "accountId",
                    "folder",
                    "messageId",
                    "to",
                    "subject",
                    "body",
                    "replyToMessageId",
                ] {
                    if let Some(v) = input.get(key) {
                        data.insert(key.into(), v.clone());
                    }
                }
                self.control(context, Value::Object(data)).await?;
                Ok(success(format!("Email page: {action}.")))
            }
            _ => Err("Unknown email tool".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outlook_high_risk_draft_and_folder_tools_require_each_approval() {
        let metadata = metadata(false);
        let tools = metadata.as_array().unwrap();
        for name in [
            "email_folder_delete",
            "email_draft_attachment_add",
            "email_draft_send",
        ] {
            let tool = tools.iter().find(|tool| tool["name"] == name).unwrap();
            assert_eq!(tool["risk"], "high", "{name}");
            assert_eq!(tool["defaultConsentLevel"], "always", "{name}");
        }
    }
}
