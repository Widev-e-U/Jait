//! Validate and bind the provider-specific action to an interactive session.
mod files;
use super::{MailTools, ToolExecutionContext, ToolResult, denied, invalid};
use crate::{
    runtime::tools_mount::PairedSourceCheck,
    security::project_source_restrictions::{ProjectSourceRestrictions, RESTRICTED},
    services::email::{EmailAccount, EmailProvider, outlook::DraftApproval},
    tools::email_tools::outlook::Spec,
    ws::{FilesystemRequestError, ProviderDispatchCheck},
};
use serde_json::{Map, Value, json};
use std::{sync::Arc, time::Duration};

#[derive(Default)]
pub(super) struct Review {
    draft: Option<Value>,
    file: Option<files::Review>,
}

impl MailTools {
    pub(super) async fn review_outlook(
        &self,
        name: &str,
        ctx: &ToolExecutionContext,
        account: &EmailAccount,
        preview: &mut Map<String, Value>,
    ) -> Result<Review, ToolResult> {
        if account.provider != EmailProvider::Outlook {
            return Err(invalid(
                "This operation requires a connected Outlook account.",
            ));
        }
        let mut review = Review {
            draft: None,
            file: if let Some((grant, _)) = &self.paired {
                files::paired_path(preview.get("path").and_then(Value::as_str))?;
                ProjectSourceRestrictions::require_unrestricted_reads(
                    &self.auth.worker(),
                    &ctx.user_id,
                )
                .await
                .map_err(invalid)?;
                preview.insert("projectRoot".into(), json!(grant.scope.project_root));
                preview.insert("device".into(), json!(grant.scope.node));
                None
            } else {
                files::Review::prepare(name, self, ctx, preview).await?
            },
        };
        if name == "email_draft_update"
            && let Some(patch) = preview.get_mut("patch")
            && patch["includeSignature"] == true
        {
            *patch =
                crate::services::email::EmailService::draft_patch_with_signature(account, patch)
                    .map_err(invalid)?;
        }
        if name == "email_draft_send" {
            let id = preview
                .get("id")
                .and_then(Value::as_str)
                .ok_or_else(denied)?;
            let current = self
                .email
                .review_draft(&ctx.user_id, account, id)
                .await
                .map_err(invalid)?;
            preview.insert("draft".into(), current.clone());
            review.draft = Some(current);
        }
        Ok(review)
    }
    pub(super) async fn outlook(
        &self,
        spec: &Spec,
        args: &Value,
        ctx: &ToolExecutionContext,
        account: Option<&EmailAccount>,
        review: Option<&Review>,
    ) -> ToolResult {
        if spec.read != account.is_none() || account.is_some() != review.is_some() {
            return denied();
        }
        let name = spec.name;
        if let Err(e) = self.authorize(name, ctx).await {
            return e;
        }
        let args = match spec.parse(args) {
            Ok(args) => args,
            Err(e) => return invalid(e),
        };
        let work = async {
            if matches!(name, "email_attachment_save" | "email_draft_attachment_add") {
                if let Some((grant, hub)) = &self.paired {
                    let account = account.ok_or_else(denied)?;
                    let path = files::paired_path(args["path"].as_str())?;
                    let authorize: ProviderDispatchCheck = {
                        let service = self.clone();
                        let ctx = ctx.clone();
                        Arc::new(move || {
                            let (service, ctx) = (service.clone(), ctx.clone());
                            Box::pin(async move { service.authorize(name, &ctx).await.is_ok() })
                        })
                    };
                    let source = PairedSourceCheck::new(&self.auth, &ctx.user_id, name, authorize);
                    let bytes = hub
                        .read_project_attachment(
                            &ctx.user_id,
                            &grant.scope.node,
                            &grant.scope.project_root,
                            path,
                            &ctx.cancellation,
                            &source.authorize,
                        )
                        .await
                        .map_err(|error| match error {
                            FilesystemRequestError::SourcePolicy(reason) => invalid(reason),
                            _ if source.denied() => invalid(RESTRICTED),
                            _ => invalid("Could not read the approved file on the paired device."),
                        })?;
                    self.authorize(name, ctx).await?;
                    let target = self
                        .email
                        .write_target(Some(&ctx.user_id), Some(&account.id), Some(account))
                        .await
                        .map_err(invalid)?;
                    let current = self
                        .email
                        .resolve_account(Some(&ctx.user_id), Some(&account.id))
                        .await
                        .map_err(invalid)?;
                    if &current != account {
                        return Err(denied());
                    }
                    if !(source.authorize)().await {
                        return Err(if source.denied() {
                            invalid(RESTRICTED)
                        } else {
                            denied()
                        });
                    }
                    return target
                        .add_attachment(
                            args["id"].as_str().ok_or_else(denied)?,
                            path.rsplit('/').next().ok_or_else(denied)?,
                            bytes,
                        )
                        .await
                        .map_err(invalid);
                }
                let file = review.and_then(|r| r.file.as_ref()).ok_or_else(denied)?;
                return file
                    .execute(name, self, ctx, account.ok_or_else(denied)?, &args)
                    .await;
            }
            let approval = if name == "email_draft_send" {
                let snapshot = review.and_then(|r| r.draft.as_ref()).ok_or_else(denied)?;
                let approved = account.ok_or_else(denied)?;
                Some(DraftApproval {
                    snapshot,
                    authorize: Box::pin(async move {
                        let Ok(Some(current)) = self
                            .email
                            .get_account(Some(&ctx.user_id), &approved.id)
                            .await
                        else {
                            return false;
                        };
                        &current == approved && self.authorize(name, ctx).await.is_ok()
                    }),
                })
            } else {
                None
            };
            self.email
                .mail_operation(&ctx.user_id, name, &args, account, approval)
                .await
                .map_err(invalid)
        };
        let data = tokio::select! {
            biased;
            ()=ctx.cancellation.wait_cancelled()=>return invalid("Mailbox operation cancelled. Check any in-flight change before retrying."),
            result=tokio::time::timeout(Duration::from_secs(60),work)=>match result{
                Ok(Ok(value))=>value,
                Ok(Err(e))=>return e,
                Err(_)=>return invalid("Mailbox operation timed out. Check any in-flight change before retrying."),
            }
        };
        if let Some(account) = account
            && name != "email_attachment_save"
            && self.authorize(name, ctx).await.is_ok()
            && let Some(hub) = self.hub.lock().ok().and_then(|h| h.clone())
        {
            hub.send_ui_command(&ctx.user_id,Some(&ctx.session_id),json!({"command":"email.control","data":{"action":"refresh","accountId":account.id}}));
        }
        let mut ok = true;
        let count = |v: &Value| v.as_array().map_or(0, Vec::len);
        let message = match name {
            "email_folders" => format!("{} folder(s).", count(&data["folders"])),
            "email_message_transfer_many" => {
                let mut summary = format!(
                    "{}/{} Outlook messages transferred.",
                    count(&data["transferred"]),
                    count(&args["ids"])
                );
                if let Some(error) = data["error"].as_str() {
                    ok = false;
                    summary.push(' ');
                    summary.push_str(error);
                    if data.get("unconfirmedId").is_some() {
                        summary.push_str(
                            " Check the destination for the unconfirmed message before retrying.",
                        );
                    }
                }
                summary
            }
            _ => spec.success.into(),
        };
        ToolResult {
            ok,
            message,
            data: Some(data),
        }
    }
}
