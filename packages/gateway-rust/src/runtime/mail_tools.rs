//! Interactive tools borrow the email routes' mailbox service. The operator
//! reviews the resolved sender and final body, including a saved signature.
//! Recheck the personal session, tool setting and mailbox before the effect.
mod outlook;
use crate::{
    routes::auth::AuthState,
    security::consent_executor::{
        ActionReviewer, ExecutionOrigin, ReviewedAction, ToolDelegate, ToolExecutionContext,
        ToolResult,
    },
    services::{
        email::{EmailAccount, EmailProvider, EmailService, imap::SmtpMessage},
        users::UserService,
    },
    tools::email_tools::{self, EmailToolContext, EmailTools},
    ws::WsHub,
};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

#[derive(Clone)]
pub(crate) struct MailTools {
    pub paired: Option<(crate::providers::paired_mcp::Grant, Arc<WsHub>)>,
    pub auth: AuthState,
    pub root: PathBuf,
    pub email: Arc<EmailService>,
    pub hub: Arc<Mutex<Option<Arc<WsHub>>>>,
}

fn denied() -> ToolResult {
    ToolResult::message(
        false,
        "Mail requires an enabled tool in an active personal chat owned by the account holder.",
    )
}
fn invalid(reason: impl ToString) -> ToolResult {
    ToolResult::message(false, reason.to_string())
}

impl MailTools {
    async fn authorize(&self, name: &str, ctx: &ToolExecutionContext) -> Result<(), ToolResult> {
        if let Some((grant, _)) = &self.paired {
            if ctx.origin != ExecutionOrigin::PairedUpload
                || name != super::tools_mount::OUTLOOK_PROJECT_UPLOAD
                || ctx.cancellation.is_cancelled()
                || grant.scope.owner != ctx.user_id
                || grant.scope.chat_session != ctx.session_id
                || ctx.project_root != Path::new(&grant.scope.project_root)
                || !super::tools_mount::paired_mcp_grant_is_current(&self.auth, grant)
                    .await
                    .unwrap_or(false)
            {
                return Err(denied());
            }
            let owner = ctx.user_id.clone();
            let enabled = self
                .auth
                .with_database(move |db| {
                    let disabled = UserService::new(db)
                        .get_settings(&owner)?
                        .disabled_tools
                        .into_iter()
                        .collect();
                    Ok(["file.read", super::tools_mount::OUTLOOK_PROJECT_UPLOAD]
                        .iter()
                        .all(|tool| !crate::tools::tool_names::is_tool_disabled(tool, &disabled)))
                })
                .await
                .unwrap_or(false);
            return if enabled { Ok(()) } else { Err(denied()) };
        }
        if !matches!(ctx.origin, ExecutionOrigin::User | ExecutionOrigin::Agent)
            || ctx.cancellation.is_cancelled()
            || ctx.user_id.is_empty()
            || ctx.session_id.starts_with("channel:")
        {
            return Err(denied());
        }
        let ctx = ctx.clone();
        let name = name.to_owned();
        let root = self.root.clone();
        let allowed =
            self.auth
                .with_database(move |db| {
                    let Some(row) = crate::routes::chat::actions::personal_session(
                        db,
                        &ctx.user_id,
                        &ctx.session_id,
                    ) else {
                        return Ok(false);
                    };
                    let users = UserService::new(db);
                    Ok(row.project_path.as_deref().map(Path::new).unwrap_or(&root)
                        == ctx.project_root
                        && users.find_by_id(&ctx.user_id)?.is_some()
                        && !users
                            .get_settings(&ctx.user_id)?
                            .disabled_tools
                            .contains(&name))
                })
                .await
                .map_err(|_| denied())?;
        if allowed { Ok(()) } else { Err(denied()) }
    }

    pub(crate) async fn read(
        &self,
        name: &str,
        input: &Value,
        ctx: &ToolExecutionContext,
    ) -> ToolResult {
        if !email_tools::is_read(name) {
            return denied();
        }
        if let Some(spec) = email_tools::outlook::find(name) {
            return self.outlook(spec, input, ctx, None, None).await;
        }
        self.execute(name, input, ctx, None, None).await
    }

    async fn execute(
        &self,
        name: &str,
        input: &Value,
        ctx: &ToolExecutionContext,
        approved: Option<&EmailAccount>,
        reviewed_reply: Option<&SmtpMessage>,
    ) -> ToolResult {
        let service = self.clone();
        let bound = ctx.clone();
        let action = name.to_owned();
        let ui_service = self.clone();
        let ui_ctx = ctx.clone();
        let ui_tool = name.to_owned();
        let tools = EmailTools {
            email: self.email.clone(),
            authorize: Arc::new(move |tool, owner, session| {
                let service = service.clone();
                let ctx = bound.clone();
                let matches = action == tool
                    && owner.as_ref() == Some(&ctx.user_id)
                    && session == ctx.session_id;
                Box::pin(async move {
                    if !matches {
                        return Err(denied().message);
                    }
                    service.authorize(&tool, &ctx).await.map_err(|e| e.message)
                })
            }),
            ui: Some(Arc::new(move |session, owner, data| {
                let service = ui_service.clone();
                let ctx = ui_ctx.clone();
                let name = ui_tool.clone();
                Box::pin(async move {
                    if owner.as_ref() != Some(&ctx.user_id) || session != ctx.session_id {
                        return Err(denied().message);
                    }
                    service
                        .authorize(&name, &ctx)
                        .await
                        .map_err(|e| e.message)?;
                    let hub = service
                        .hub
                        .lock()
                        .ok()
                        .and_then(|h| h.clone())
                        .ok_or("Email page is unavailable")?;
                    hub.send_ui_command(
                        &ctx.user_id,
                        Some(&session),
                        json!({"command":"email.control","data":data}),
                    );
                    Ok(())
                })
            })),
        };
        let (_signal, cancelled) = tokio::sync::watch::channel(false);
        let context = EmailToolContext {
            user_id: Some(ctx.user_id.clone()),
            session_id: ctx.session_id.clone(),
            cancelled,
        };
        tokio::select! {
            biased;
            ()=ctx.cancellation.wait_cancelled()=>invalid("Email operation cancelled. An in-flight operation may already have completed."),
            result=tools.execute_reviewed(name,input,&context,approved,reviewed_reply)=>serde_json::from_value(result)
                .unwrap_or_else(|_|invalid("Invalid mail tool response")),
        }
    }

    pub(crate) fn reviewer(self) -> ActionReviewer {
        Arc::new(move |name, input, ctx| {
            let service = self.clone();
            Box::pin(async move {
                if !email_tools::is_change(name) {
                    return Err(denied());
                }
                service.authorize(name, ctx).await?;
                let outlook = email_tools::outlook::find(name);
                let normalized = if let Some(spec) = outlook {
                    spec.parse(input).map_err(invalid)?
                } else {
                    email_tools::validate(name, input).map_err(invalid)?;
                    input.clone()
                };
                let composed = matches!(name, "email_send" | "email_draft")
                    .then(|| email_tools::composed(name, input))
                    .transpose()
                    .map_err(invalid)?;
                let account = service
                    .email
                    .resolve_account(Some(&ctx.user_id), input["accountId"].as_str())
                    .await
                    .map_err(invalid)?;
                let mut preview = normalized.as_object().cloned().ok_or_else(denied)?;
                preview.insert("accountId".into(), json!(account.id));
                preview.insert(
                    "mailbox".into(),
                    json!({"email":account.email,"provider":account.provider}),
                );
                let mut reviewed_reply = None;
                if let Some(message) = composed {
                    if name == "email_send"
                        && account.provider == EmailProvider::Imap
                        && message.reply_to_message_id.is_some()
                    {
                        let target = service
                            .email
                            .write_target(Some(&ctx.user_id), Some(&account.id), Some(&account))
                            .await
                            .map_err(invalid)?;
                        let reply = target.prepare_imap_reply(message).await.map_err(invalid)?;
                        service.authorize(name, ctx).await?;
                        preview.insert("to".into(), json!(reply.to));
                        preview.insert("subject".into(), json!(reply.subject));
                        preview.insert("body".into(), json!(reply.body));
                        reviewed_reply = Some(Arc::new(reply));
                    } else {
                        let final_message = EmailService::with_signature(&account, message);
                        preview.insert("body".into(), json!(final_message.body));
                    }
                }
                let approved = if outlook.is_some() {
                    Some(Arc::new(
                        service
                            .review_outlook(name, ctx, &account, &mut preview)
                            .await?,
                    ))
                } else {
                    None
                };
                let description = match name {
                    "email_send" if input.get("replyToMessageId").is_some() => "Send a reply from",
                    "email_send" => "Send an email from",
                    "email_draft" => "Save an unsent draft in",
                    "email_tag" => "Change message labels in",
                    "email_delete" => "Move a message to the trash in",
                    _ => "Change mailbox",
                };
                let summary = match outlook {
                    Some(spec) => format!("{} · {}", account.email, spec.description),
                    None => format!("{description} {}", account.email),
                };
                let bound = ctx.clone();
                let action = name.to_owned();
                let original = input.clone();
                let mut pinned = normalized;
                pinned["accountId"] = json!(account.id);
                let account = Arc::new(account);
                let effect: ToolDelegate = Arc::new(move |tool, args, ctx, _permit| {
                    let matches = tool == action
                        && *args == original
                        && bound.user_id == ctx.user_id
                        && bound.session_id == ctx.session_id
                        && bound.action_id == ctx.action_id
                        && bound.project_root == ctx.project_root
                        && bound.origin == ctx.origin;
                    let service = service.clone();
                    let account = account.clone();
                    let pinned = pinned.clone();
                    let approved = approved.clone();
                    let reviewed_reply = reviewed_reply.clone();
                    Box::pin(async move {
                        if !matches || ctx.cancellation.is_cancelled() {
                            return Ok(denied());
                        }
                        if let Some(spec) = outlook {
                            return Ok(service
                                .outlook(spec, &pinned, ctx, Some(&account), approved.as_deref())
                                .await);
                        }
                        Ok(service
                            .execute(
                                tool,
                                &pinned,
                                ctx,
                                Some(&account),
                                reviewed_reply.as_deref(),
                            )
                            .await)
                    })
                });
                Ok(ReviewedAction {
                    summary,
                    preview,
                    effect,
                })
            })
        })
    }
}
