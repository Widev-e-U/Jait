//! Individually approved chat controls share admission, queue, steering,
//! cancellation and session selection with the authenticated HTTP routes.
use super::{
    Admission, AdmitError, AuthUser, ChatRoutes, Response, SessionRecord, SessionService,
    SessionStateService, StatusCode, ToolExecutionContext, UserService, parse_chat_request,
    start_turn, steer_owned, valid_session,
};
use crate::{
    execution::process_runner::ProcessCancellation,
    security::consent_executor::{ActionReviewer, ReviewedAction, ToolDelegate, ToolResult},
    services::thread_defaults::{
        ThreadSelectionDefaults, normalize_reasoning_effort, resolve_chat_selection,
    },
    text::js_trim,
};
use futures_util::StreamExt;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    sync::{Arc, Weak},
    time::Duration,
};
use tokio::runtime::Handle;

#[path = "chat_destinations.rs"]
mod destinations;
pub(crate) use destinations::Submission;
use destinations::{Destination, Plan};

pub(crate) fn personal_session(
    db: &rusqlite::Connection,
    owner: &str,
    id: &str,
) -> Option<SessionRecord> {
    destinations::personal_session(db, owner, id)
}

pub(crate) const CONTROL: &str = "chat.control";
pub(crate) const CREATE: &str = "project.chat.create";
const CREATE_SUBMISSION_UNKNOWN: &str =
    "Created the chat, but submission status is unknown. Open the chat before retrying.";
pub(crate) fn definitions() -> [Value; 2] {
    [
        json!({
            "name":CONTROL,"displayName":"Control Chat","page":"chat",
            "description":"Inspect or control another local chat owned by the user. Use status for progress and queue excerpts, send to start an idle chat, queue to wait for a busy chat, steer to guide its current turn or stop to cancel it and pause a running goal. Send only the exact authorized message. Uses the target chat's recorded selection.",
            "discovery":{"aliases":["message another chat","steer other chat","stop other chat","queue message in chat","send to existing chat"],"capabilities":["send, queue, steer or stop messages in another existing chat"]},
            "tier":"standard","category":"gateway","source":"builtin","risk":"medium","defaultConsentLevel":"once",
            "parameters":{"type":"object","properties":{
                "action":{"type":"string","enum":["status","send","queue","steer","stop"]},
                "sessionId":{"type":"string","description":"An existing chat other than the current chat."},
                "message":{"type":"string","maxLength":100000,"description":"Exact authorized message for send, queue or steer."}
            },"required":["action","sessionId"]}
        }),
        json!({
            "name":CREATE,"displayName":"Create Project Chat","page":"chat",
            "description":"Start a separate conversation in an owned local project with the user's exact initial message. Specify a project ID or absolute project root. Use the current chat's provider and model unless the user requested a specific override.",
            "discovery":{"aliases":["new project chat","start project conversation","ask agent in project","create chat with message"],"capabilities":["create a separate project chat and start a message"]},
            "tier":"standard","category":"gateway","source":"builtin","risk":"medium","defaultConsentLevel":"once",
            "parameters":{"type":"object","properties":{
                "projectId":{"type":"string"},"projectRoot":{"type":"string"},"message":{"type":"string","maxLength":100000},
                "title":{"type":"string"},"providerId":{"type":"string"},"model":{"type":"string"},"reasoningEffort":{"type":"string"},
                "runtimeMode":{"type":"string","enum":["supervised"]}
            },"required":["message"]}
        }),
    ]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Action {
    Status,
    Send,
    Queue,
    Steer,
    Stop,
    Create,
}

impl Action {
    fn verb(self) -> &'static str {
        match self {
            Self::Status => "status",
            Self::Send => "send",
            Self::Queue => "queue",
            Self::Steer => "steer",
            Self::Stop => "stop",
            Self::Create => "create",
        }
    }
    fn submits(self) -> bool {
        matches!(self, Self::Queue | Self::Send | Self::Create)
    }
}

fn refused(reason: impl Into<String>) -> ToolResult {
    ToolResult::message(false, reason)
}
fn unavailable() -> ToolResult {
    refused("The chat service is unavailable.")
}
fn changed() -> ToolResult {
    refused(
        "The chat, project or selected settings changed during approval. Review the current chat before trying again.",
    )
}
fn answer(ok: bool, message: impl Into<String>, data: Value) -> ToolResult {
    ToolResult {
        ok,
        message: message.into(),
        data: Some(data),
    }
}
fn field<'a>(input: &'a Value, key: &str) -> Option<&'a str> {
    input[key].as_str().map(js_trim).filter(|s| !s.is_empty())
}

fn validate(name: &str, input: &Value, ctx: &ToolExecutionContext) -> Result<Action, ToolResult> {
    let cancelled = if name == CREATE {
        "Chat creation was cancelled before it started."
    } else {
        "Chat control was cancelled before it started."
    };
    if name == CREATE && ctx.cancellation.is_cancelled() {
        return Err(refused(cancelled));
    }
    let Some(fields) = input.as_object() else {
        return Err(refused("Expected chat arguments."));
    };
    let (action, allowed): (_, &[&str]) = match name {
        CONTROL => {
            let action = serde_json::from_value::<Action>(input["action"].clone())
                .ok()
                .filter(|a| *a != Action::Create)
                .ok_or_else(|| {
                    refused("action must be one of status, send, queue, steer, stop.")
                })?;
            let id = field(input, "sessionId")
                .filter(|id| valid_session(id))
                .ok_or_else(|| refused("sessionId is required."))?;
            if id == ctx.session_id {
                return Err(refused("chat.control cannot target the current chat."));
            }
            (action, &["sessionId", "action", "message"])
        }
        CREATE => {
            if field(input, "projectId").is_none() && field(input, "projectRoot").is_none() {
                return Err(refused("projectId or projectRoot is required."));
            }
            if input.get("reasoningEffort").is_some()
                && normalize_reasoning_effort(&input["reasoningEffort"]).is_none()
            {
                return Err(refused("Invalid reasoningEffort."));
            }
            if input.get("runtimeMode").is_some() && input["runtimeMode"] != "supervised" {
                return Err(refused("Project chats require supervised execution."));
            }
            (
                Action::Create,
                &[
                    "projectId",
                    "projectRoot",
                    "title",
                    "message",
                    "providerId",
                    "model",
                    "reasoningEffort",
                    "runtimeMode",
                ],
            )
        }
        _ => return Err(unavailable()),
    };
    if fields
        .iter()
        .any(|(key, value)| !allowed.contains(&key.as_str()) || !value.is_string())
    {
        return Err(refused("Unsupported chat argument."));
    }
    let text = input["message"].as_str().unwrap_or_default();
    if (action.submits() || action == Action::Steer) && js_trim(text).is_empty() {
        return Err(refused(format!(
            "message is required for {}.",
            action.verb()
        )));
    }
    if text.encode_utf16().count() > 100_000 {
        return Err(refused("message exceeds 100,000 characters."));
    }
    if action.submits() && text.len() > 32 * 1024 {
        return Err(refused("The message exceeds the chat input limit."));
    }
    if ctx.cancellation.is_cancelled() {
        return Err(refused(cancelled));
    }
    Ok(action)
}

// An in-process reviewer gives the consent layer an immutable action. The
// tool registry itself has no route to dispatch an unreviewed message.
pub(crate) fn reviewer(weak: Weak<ChatRoutes>, gateway: Handle) -> ActionReviewer {
    Arc::new(move |name, input, ctx| {
        let weak = weak.clone();
        let gateway = gateway.clone();
        Box::pin(async move {
            let chat = weak.upgrade().ok_or_else(unavailable)?;
            let action = validate(name, input, ctx)?;
            let plan = Plan::prepare(&chat, ctx, action, input).await?;
            plan.check_folder(ctx).await?;
            let active = plan.target.as_deref().and_then(|id| {
                chat.active
                    .turns
                    .lock()
                    .unwrap()
                    .get(id)
                    .filter(|turn| turn.owner == ctx.user_id && !turn.cancellation.is_cancelled())
                    .map(|turn| (turn.control_id.clone(), turn.stream_turn_id.clone()))
            });
            if action == Action::Send && active.is_some() {
                return Err(refused(
                    "That chat is running a turn. Use steer, queue or stop first.",
                ));
            }
            let stream_id = active.as_ref().and_then(|(_, id)| id.clone());
            if action == Action::Steer && stream_id.is_none() {
                return Err(refused(
                    "Steering requires an active chat turn. Use queue or send when the chat is idle.",
                ));
            }
            let binding = active.map(|(id, _)| id);
            let mut preview = json!({"action":action.verb(),"name":plan.name,"sessionId":plan.target,
                "projectId":plan.project,"project":plan.project_title,"projectRoot":plan.root});
            if action.submits() {
                preview["selection"] = json!(plan.choice)
            }
            if action.submits() || action == Action::Steer {
                preview["message"] = json!(plan.message)
            }
            if action == Action::Steer {
                preview["turnId"] = json!(stream_id)
            }
            let summary = match action {
                Action::Create => format!(
                    "Create a project chat named {} and send the initial message",
                    plan.name
                ),
                Action::Stop => format!(
                    "Stop the current turn and pause any running goal in {}",
                    plan.name
                ),
                Action::Status => {
                    format!("Read status and queued message excerpts from {}", plan.name)
                }
                _ => format!("Chat {} in {}", action.verb(), plan.name),
            };
            let submitted = input.clone();
            let effect: ToolDelegate = Arc::new(move |_, input, ctx, _permit| {
                let chat = weak.upgrade();
                let plan = plan.clone();
                let binding = binding.clone();
                let stream_id = stream_id.clone();
                let exact = *input == submitted;
                let input = input.clone();
                let ctx = ctx.clone();
                let gateway = gateway.clone();
                Box::pin(async move {
                    let Some(chat) = chat else {
                        return Ok(unavailable());
                    };
                    if !exact || ctx.cancellation.is_cancelled() {
                        return Ok(changed());
                    }
                    // The dispatcher's executor can be temporary. The recipient
                    // owns the turn after admission, including stream drainage.
                    let mut admission = tokio::task::JoinSet::new();
                    admission.spawn_on(
                        async move {
                            chat.control_chat(plan, &ctx, &input, binding, stream_id)
                                .await
                                .unwrap_or_else(|e| e)
                        },
                        &gateway,
                    );
                    Ok(admission
                        .join_next()
                        .await
                        .and_then(std::result::Result::ok)
                        .unwrap_or_else(unavailable))
                })
            });
            Ok(ReviewedAction {
                summary,
                preview: preview.as_object().cloned().unwrap_or_default(),
                effect,
            })
        })
    })
}

impl ChatRoutes {
    async fn control_chat(
        &self,
        plan: Plan,
        ctx: &ToolExecutionContext,
        input: &Value,
        binding: Option<String>,
        stream_id: Option<String>,
    ) -> Result<ToolResult, ToolResult> {
        let target = plan.destination(self, ctx, input).await?;
        if ctx.cancellation.is_cancelled() {
            let mut data = target.data;
            data["accepted"] = json!(false);
            let message = if plan.action == Action::Create {
                "Created the chat, but message submission was cancelled before it started."
            } else {
                "Chat control was cancelled before submission."
            };
            return Err(answer(false, message, data));
        }
        let id = &target.session.id;
        let owner = &target.user.id;
        match plan.action {
            Action::Status => {
                let snapshot = self
                    .snapshot_for_owner(owner, id, true)
                    .await
                    .map_err(|_| unavailable())?;
                let mut data = target.data;
                for (key, value) in snapshot.as_object().ok_or_else(unavailable)? {
                    data[key] = value.clone()
                }
                let message = if data["running"] == true {
                    "A turn is running in that chat."
                } else {
                    "That chat is idle."
                };
                Ok(answer(true, message, data))
            }
            Action::Stop => {
                let stopped = self
                    .stop_owned_chat(owner, id, None, Some(binding))
                    .await
                    .map_err(|_| changed())?;
                let mut data = target.data;
                data["cancelled"] = json!(stopped);
                Ok(answer(
                    true,
                    if stopped {
                        "Stopped the running turn. Any running goal was paused."
                    } else {
                        "No turn was running. Any running goal was paused."
                    },
                    data,
                ))
            }
            Action::Steer => {
                let result = steer_owned(
                    self,
                    owner,
                    id.clone(),
                    json!({"message":plan.message,"expectedTurnId":stream_id}),
                );
                if result.status() != StatusCode::OK {
                    return Err(answer(
                        false,
                        "The active turn changed or cannot accept steering.",
                        target.data,
                    ));
                }
                let bytes = axum::body::to_bytes(result.into_body(), 8192)
                    .await
                    .map_err(|_| unavailable())?;
                let receipt: Value = serde_json::from_slice(&bytes).map_err(|_| unavailable())?;
                let mut data = target.data;
                data["turnId"] = receipt["turnId"].clone();
                data["queuedMessageId"] = receipt["queuedMessageId"].clone();
                Ok(answer(
                    true,
                    "Steering accepted. The running turn picks it up at its next step.",
                    data,
                ))
            }
            Action::Send | Action::Queue | Action::Create => {
                self.submit_controlled_chat(target, plan, ctx).await
            }
        }
    }

    async fn submit_controlled_chat(
        &self,
        target: Destination,
        plan: Plan,
        ctx: &ToolExecutionContext,
    ) -> Result<ToolResult, ToolResult> {
        let mut data = target.data;
        let (committed, receipt) = tokio::sync::watch::channel(false);
        let submission = Submission::new(&target.session, &plan, committed);
        let id = target.session.id;
        let Ok(mut body) = parse_chat_request(json!({"sessionId":id,"content":plan.message,
            "provider":plan.choice.provider_id,"model":plan.choice.model,
            "reasoningEffort":plan.choice.reasoning_effort,"runtimeMode":plan.choice.runtime_mode}))
        else {
            data["accepted"] = json!(false);
            return Err(answer(false, "Invalid chat settings.", data));
        };
        // The HTTP parser allows the operator default for an ordinary web send.
        // This tool must retain the exact approved provider, even for "jait".
        body.selection.provider.clone_from(&plan.choice.provider_id);
        body.controlled = Some(submission);
        body.admission_scope = Some(crate::services::input_requests::QuestionResume {
            project_id: target.session.project_id,
            project_root: plan.root.to_str().ok_or_else(changed)?.to_owned(),
            selection: body.selection.clone(),
        });
        let owner = &target.user.id;
        let admission = async {
            match self.try_admit(owner, &id, false) {
                Ok(lease) => {
                    start_turn(self, target.user.clone(), body, lease, Admission::Direct).await
                }
                Err(AdmitError::Busy { chat_turn: true }) if plan.action == Action::Queue => {
                    self.queue_send(owner, &body).await
                }
                Err(error) => error.response(),
            }
        };
        let response = tokio::select! {biased;
            () = ctx.cancellation.wait_cancelled() => {
                data["accepted"] = Value::Null;
                let message = if plan.action == Action::Create {
                    CREATE_SUBMISSION_UNKNOWN
                } else {
                    "Submission was cancelled. Check the target chat before retrying."
                };
                return Err(answer(false, message, data));
            }
            result = admission => result
        };
        let status = response.status();
        if !matches!(status, StatusCode::OK | StatusCode::ACCEPTED) {
            data["accepted"] = json!(false);
            return Err(answer(
                false,
                format!("The chat rejected the message (HTTP {}).", status.as_u16()),
                data,
            ));
        }
        let queued = status == StatusCode::ACCEPTED;
        if !accepted(response, receipt, &ctx.cancellation).await {
            data["accepted"] = Value::Null;
            let message = if plan.action == Action::Create {
                CREATE_SUBMISSION_UNKNOWN
            } else {
                "Submission status is unknown. Check the target chat before retrying."
            };
            return Err(answer(false, message, data));
        }
        data["accepted"] = json!(true);
        data["queued"] = json!(queued);
        let message = if plan.action == Action::Create {
            "Created a separate project chat and accepted its initial message."
        } else if queued {
            "Queued the message for the end of the current turn."
        } else {
            "Started a turn in that chat."
        };
        Ok(answer(true, message, data))
    }
}

/// A live HTTP stream does not echo the user request. Its durable record
/// and the queue write signal acceptance only after the transaction commits.
/// Drain the stream on the gateway so the caller can finish first.
async fn accepted(
    response: Response,
    mut receipt: tokio::sync::watch::Receiver<bool>,
    cancellation: &ProcessCancellation,
) -> bool {
    tokio::spawn(async move {
        let mut bytes = response.into_body().into_data_stream();
        while let Some(Ok(_)) = bytes.next().await {}
    });
    tokio::select! {biased;
        ()=cancellation.wait_cancelled()=>false,
        result=tokio::time::timeout(Duration::from_secs(10),receipt.wait_for(|done|*done))=>matches!(result,Ok(Ok(_))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::security::consent_executor::{ExecutionOrigin, RuntimeMode};
    use axum::body::Body;

    #[test]
    fn cancelled_project_chat_reports_before_creation() {
        let ctx = ToolExecutionContext {
            user_id: "owner".into(),
            session_id: "source".into(),
            action_id: "create-chat".into(),
            project_root: PathBuf::from(env!("CARGO_MANIFEST_DIR")),
            origin: ExecutionOrigin::Agent,
            runtime_mode: RuntimeMode::Supervised,
            cancellation: ProcessCancellation::default(),
            on_output: None,
            on_nested_event: None,
        };
        ctx.cancellation.cancel();
        let result = validate(CREATE, &Value::Null, &ctx).unwrap_err();
        assert!(!result.ok);
        assert_eq!(
            result.message,
            "Chat creation was cancelled before it started."
        );
        assert!(result.data.is_none());
    }

    #[tokio::test]
    async fn controlled_chat_acceptance_requires_a_commit_and_honors_cancellation() {
        let cancellation = ProcessCancellation::default();
        let (_pending, receipt) = tokio::sync::watch::channel(false);
        let result = accepted(Response::new(Body::empty()), receipt, &cancellation);
        tokio::pin!(result);
        assert!(futures_util::poll!(result.as_mut()).is_pending());
        cancellation.cancel();
        assert!(!result.await);

        let cancellation = ProcessCancellation::default();
        let (committed, receipt) = tokio::sync::watch::channel(false);
        let result = accepted(Response::new(Body::empty()), receipt, &cancellation);
        tokio::pin!(result);
        assert!(futures_util::poll!(result.as_mut()).is_pending());
        committed.send_replace(true);
        assert!(result.await);
    }
}
