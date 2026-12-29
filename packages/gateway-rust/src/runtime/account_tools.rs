//! Interactive account tools. Updates use a single-use decision, then
//! re-read the affected settings inside the transaction that changes them.
mod integrations;
mod preferences;
mod schema;
#[cfg(target_os = "linux")]
mod speaker;
pub(crate) use schema::{GET, UPDATE, definitions};

use super::channels_host::NativeChannelHost;
use crate::{
    routes::auth::AuthState,
    security::consent_executor::{
        ActionReviewer, ExecutionOrigin, ReviewedAction, ToolDelegate, ToolExecutionContext,
        ToolResult,
    },
    services::{
        input_requests::{SecretInput, SecretInputService},
        user_secrets::UserSecretService,
        users::{UserService, UserSettings},
    },
    text::js_trim,
};
use rusqlite::{Connection, Transaction, TransactionBehavior};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::HashSet, path::PathBuf, sync::Arc};

#[derive(Clone)]
pub(crate) struct AccountTools {
    auth: AuthState,
    default_root: PathBuf,
    #[cfg(target_os = "linux")]
    state_dir: PathBuf,
    prompts: SecretInputService,
    vault: UserSecretService,
    channels: Arc<NativeChannelHost>,
}
fn refused(reason: &str) -> ToolResult {
    ToolResult::message(false, reason)
}
fn failed() -> ToolResult {
    refused("Could not verify or save the requested account settings.")
}
fn changed() -> ToolResult {
    refused(
        "The account, session or settings changed. Review the current values before trying again.",
    )
}
fn saved(message: &str, mut data: Value, link: Value) -> ToolResult {
    let result = crate::tools::links::render_link(&link);
    if result["ok"] == true {
        data["href"] = result["data"]["href"].clone();
        data["destinationLinks"] = json!([result["data"]]);
    }
    ToolResult {
        ok: true,
        message: message.into(),
        data: Some(data),
    }
}

#[derive(PartialEq, Eq)]
struct Review {
    fingerprint: [u8; 32],
    prompt: Option<String>,
    target: Option<String>,
}
impl Review {
    // The fingerprint is private to the pending decision. It never appears
    // in the prompt, result, tool arguments or a persistent approval record.
    fn new(observed: &Value, prompt: Option<String>, target: Option<String>) -> Self {
        Self {
            fingerprint: Sha256::digest(observed.to_string()).into(),
            prompt,
            target,
        }
    }
}
struct Pending<'a> {
    prompts: &'a SecretInputService,
    owner: &'a str,
    id: String,
}
impl Drop for Pending<'_> {
    fn drop(&mut self) {
        self.prompts.cancel(&self.id, Some(self.owner));
    }
}

impl AccountTools {
    pub fn new(
        auth: AuthState,
        default_root: PathBuf,
        #[cfg(target_os = "linux")] state_dir: PathBuf,
        prompts: SecretInputService,
        vault: UserSecretService,
        channels: Arc<NativeChannelHost>,
    ) -> Self {
        Self {
            auth,
            default_root,
            #[cfg(target_os = "linux")]
            state_dir,
            prompts,
            vault,
            channels,
        }
    }

    fn account(
        &self,
        db: &Connection,
        ctx: &ToolExecutionContext,
        name: &str,
    ) -> Result<(UserSettings, bool), ToolResult> {
        let id = &ctx.user_id;
        if ctx.cancellation.is_cancelled()
            || !matches!(
                ctx.origin,
                ExecutionOrigin::User | ExecutionOrigin::Agent | ExecutionOrigin::McpAccount
            )
            || ctx.session_id.starts_with("channel:")
        {
            return Err(changed());
        }
        let row = crate::routes::chat::actions::personal_session(db, id, &ctx.session_id)
            .ok_or_else(changed)?;
        if row
            .project_path
            .as_deref()
            .map(std::path::Path::new)
            .unwrap_or(&self.default_root)
            != ctx.project_root
        {
            return Err(changed());
        }
        let users = UserService::new(db);
        users
            .find_by_id(id)
            .map_err(|_| failed())?
            .ok_or_else(changed)?;
        let settings = users.get_settings(id).map_err(|_| failed())?;
        if settings.disabled_tools.iter().any(|t| t == name) {
            return Err(changed());
        }
        Ok((settings, users.is_owner(id).map_err(|_| failed())?))
    }
    pub async fn read(&self, input: &Value, ctx: &ToolExecutionContext) -> ToolResult {
        if !input.as_object().is_some_and(|o| o.is_empty()) {
            return refused("Read settings takes no arguments.");
        }
        let service = self.clone();
        let ctx = ctx.clone();
        self.auth
            .with_database(move |db| {
                let result = (|| {
                    let (settings, owner) = service.account(db, &ctx, GET)?;
                    let mut data = preferences::public(settings);
                    service.integrations(db, &ctx.user_id, owner, &mut data)?;
                    Ok(ToolResult {
                        ok: true,
                        message: "Saved account settings".into(),
                        data: Some(data),
                    })
                })();
                Ok(result.unwrap_or_else(|e| e))
            })
            .await
            .unwrap_or_else(|_| failed())
    }
    fn inspect(
        &self,
        db: &Connection,
        ctx: &ToolExecutionContext,
        input: &Value,
        allowed: &HashSet<String>,
    ) -> Result<(Review, UserSettings), ToolResult> {
        let (settings, owner) = self.account(db, ctx, UPDATE)?;
        #[cfg(target_os = "linux")]
        if input.get("speakerSession").is_some() {
            if !owner {
                return Err(refused(
                    "Only the gateway owner can renew the local speaker.",
                ));
            }
            return Ok((self.speaker_review(db, ctx)?, settings));
        }
        let review = if integration(input) {
            self.integration_review(db, &ctx.user_id, owner, input)?
        } else {
            preferences::review(&settings, input, allowed)?
        };
        Ok((review, settings))
    }
    pub fn reviewer(self, allowed: HashSet<String>) -> ActionReviewer {
        let allowed = Arc::new(allowed);
        Arc::new(move |name, input, ctx| {
            let service = self.clone();
            let allowed = allowed.clone();
            Box::pin(async move {
                if name != UPDATE || !schema::valid(input) {
                    return Err(refused(
                        "Provide supported settings fields. Use a private prompt for credentials.",
                    ));
                }
                let (check, args, bound, list) =
                    (service.clone(), input.clone(), ctx.clone(), allowed.clone());
                let review = service
                    .auth
                    .with_database(move |db| {
                        Ok(check.inspect(db, &bound, &args, &list).map(|(r, _)| r))
                    })
                    .await
                    .map_err(|_| failed())??;
                let mut preview = input.as_object().cloned().ok_or_else(failed)?;
                if let Some(target) = &review.target {
                    preview.insert("destination".into(), json!(target));
                }
                let summary = if input.get("speakerSession").is_some() {
                    "Give the local speaker a new seven-day Jait session with your account permissions".to_owned()
                } else {
                    format!(
                        "Update account settings ({})",
                        input
                            .as_object()
                            .ok_or_else(failed)?
                            .keys()
                            .cloned()
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                };
                let original = input.clone();
                let (owner, session) = (ctx.user_id.clone(), ctx.session_id.clone());
                let review = Arc::new(review);
                let effect: ToolDelegate = Arc::new(move |tool, args, ctx, _permit| {
                    let exact = tool == UPDATE
                        && *args == original
                        && ctx.user_id == owner
                        && ctx.session_id == session;
                    let service = service.clone();
                    let allowed = allowed.clone();
                    let review = review.clone();
                    let args = args.clone();
                    let ctx = ctx.clone();
                    Box::pin(async move {
                        if !exact || ctx.cancellation.is_cancelled() {
                            return Ok(changed());
                        }
                        Ok(service
                            .commit(ctx, args, allowed, review)
                            .await
                            .unwrap_or_else(|e| e))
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

    async fn secret(
        &self,
        ctx: &ToolExecutionContext,
        label: &str,
        target: Option<&str>,
    ) -> Result<String, ToolResult> {
        let suffix = target.map(|s| format!(" for {s}")).unwrap_or_default();
        let request = self
            .prompts
            .request_secret(SecretInput {
                session_id: ctx.session_id.clone(),
                user_id: Some(ctx.user_id.clone()),
                requested_by: Some(UPDATE.into()),
                title: format!("Enter {label}"),
                prompt: format!(
                    "Enter the value to save in your Jait account for {label}{suffix}."
                ),
                ..Default::default()
            })
            .map_err(|_| failed())?;
        let _pending = Pending {
            prompts: &self.prompts,
            owner: &ctx.user_id,
            id: request.id,
        };
        let answer = tokio::select! {biased;
            ()=ctx.cancellation.wait_cancelled()=>None,
            result=request.result=>result.ok().flatten(),
        };
        answer
            .as_ref()
            .and_then(Value::as_str)
            .map(js_trim)
            .filter(|s| !s.is_empty() && s.len() <= 16384 && !s.chars().any(char::is_control))
            .map(str::to_owned)
            .ok_or_else(|| refused("No credential was saved."))
    }
    async fn commit(
        &self,
        ctx: ToolExecutionContext,
        args: Value,
        allowed: Arc<HashSet<String>>,
        review: Arc<Review>,
    ) -> Result<ToolResult, ToolResult> {
        let secret = match &review.prompt {
            Some(label) => Some(self.secret(&ctx, label, review.target.as_deref()).await?),
            None => None,
        };
        let service = self.clone();
        self.auth
            .with_database(move |db| {
                let tx = Transaction::new_unchecked(db, TransactionBehavior::Immediate)?;
                let Ok((current, settings)) = service.inspect(&tx, &ctx, &args, &allowed) else {
                    return Ok(Err(changed()));
                };
                if current != *review || ctx.cancellation.is_cancelled() {
                    return Ok(Err(changed()));
                }
                #[cfg(target_os = "linux")]
                if args.get("speakerSession").is_some() {
                    // The transaction stabilizes owner and session membership.
                    // Publishing the private file is the only external effect.
                    return Ok(service.renew_speaker(&tx, &ctx, &review));
                }
                let saved = if integration(&args) {
                    service
                        .save_integration(&tx, &ctx.user_id, &args, secret)
                        .and_then(|mut result| {
                            integrations::record_change(
                                &tx,
                                &ctx.session_id,
                                &ctx.action_id,
                                &args,
                                &mut result,
                            )?;
                            Ok(result)
                        })
                } else {
                    preferences::apply(&UserService::new(&tx), settings, &args, secret)
                };
                if ctx.cancellation.is_cancelled() {
                    return Ok(Err(changed()));
                }
                if saved.is_ok() {
                    tx.commit()?;
                }
                Ok(saved)
            })
            .await
            .map_err(|_| failed())?
    }
}
fn integration(input: &Value) -> bool {
    ["emailAccount", "channel", "meetingRecording"]
        .iter()
        .any(|name| input.get(*name).is_some())
}
