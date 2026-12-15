//! Chat access to the owner's profile store and explicitly shared previews.
#[cfg(target_os = "linux")]
#[path = "browser_record.rs"]
mod recording;
use crate::{
    security::consent_executor::ToolExecutionContext, services::browser_profiles::BrowserProfiles,
};
use serde_json::{Value, json};
#[cfg(unix)]
use std::sync::{Arc, OnceLock, Weak};

#[cfg(unix)]
#[derive(Clone, Copy)]
pub(super) enum PageAction<'a> {
    Read,
    Discovery,
    ReviewClick(
        &'a Value,
        &'a crate::execution::process_runner::ProcessCancellation,
        &'a OnceLock<crate::execution::process_runner::ProcessCancellation>,
    ),
    Click(
        &'a Value,
        &'a crate::execution::process_runner::ProcessCancellation,
        &'a crate::execution::process_runner::ProcessCancellation,
    ),
    Network(&'a crate::execution::process_runner::ProcessCancellation),
    #[cfg(target_os = "linux")]
    Screenshot(&'a ToolExecutionContext),
    #[cfg(target_os = "linux")]
    RecordFrame(&'a ToolExecutionContext, &'a OnceLock<RecordedFrame>),
    Navigate(
        &'a str,
        &'a crate::execution::process_runner::ProcessCancellation,
    ),
    Interact(
        &'a Value,
        &'a crate::execution::process_runner::ProcessCancellation,
    ),
    Delay(u64),
    WaitForSelector(u64),
}

#[derive(Clone)]
pub(crate) struct BrowserTools {
    pub profiles: BrowserProfiles,
    #[cfg(unix)]
    workflows: super::browser_workflows::Workflows,
    #[cfg(unix)]
    handoff: Arc<OnceLock<crate::tools::browser_handoff::BrowserHandoffTool>>,
    #[cfg(target_os = "linux")]
    recordings: recording::Recordings,
    #[cfg(unix)]
    runtime: Arc<OnceLock<Weak<super::preview_mount::PreviewRuntime>>>,
    #[cfg(unix)]
    preview: Arc<OnceLock<super::preview_chat::ChatPreviewTools>>,
}

fn definitions() -> Vec<Value> {
    let profiles = crate::routes::browser_profiles::tool_definition();
    #[cfg(not(unix))]
    return vec![profiles];
    #[cfg(unix)]
    {
        let [observe, extract] = super::browser_workflows::discovery::definitions();
        let mut definitions = vec![
            observe,
            extract,
            profiles,
            super::preview_network::definition(),
            super::browser_workflows::task::definition(),
            json!({"name":"browser.handoff","category":"browser","tier":"standard","source":"builtin",
            "description":"Give the shared browser to the user for a private or manual step. Ask with a message, or resume with requestId alone. Only an explicit Done response can return control. Verify the page after the transfer.",
            "parameters":{"type":"object","additionalProperties":false,"properties":{
                "message":{"type":"string","minLength":1,"maxLength":2000},"requestId":{"type":"string"}}}}),
            json!({"name":"browser.check","category":"browser","tier":"standard","source":"builtin",
            "description":"Check whether a selector exists and optionally contains the expected text in the shared preview. Returns only a match result.",
            "parameters":{"type":"object","additionalProperties":false,"required":["selector"],"properties":{
                "selector":{"type":"string","minLength":1,"maxLength":1000},"text":{"type":"string","maxLength":4000}}}}),
            json!({"name":"browser.click","category":"browser","tier":"standard","source":"builtin",
            "description":"Review and click a unique visible control in the shared preview. Pass a CSS selector or an exact visible label. Each click requires interactive approval. Form submissions with fields are unavailable.",
            "parameters":{"type":"object","additionalProperties":false,"properties":{
                "browserId":{"type":"string"},"selector":{"type":"string","maxLength":4096},
                "target":{"type":"string","maxLength":500},"expected":{"type":"string","maxLength":8192}}}}),
            json!({"name":"browser.open","category":"browser","tier":"standard","source":"builtin",
            "description":"Inspect this chat's shared preview. Pass a URL to navigate within the approved local origin before inspecting it.",
            "parameters":{"type":"object","additionalProperties":false,"properties":{
                "browserId":{"type":"string"},"url":{"type":"string","maxLength":4096},"selector":{"type":"string","maxLength":4096}}}}),
            json!({"name":"browser.navigate","category":"browser","tier":"standard","source":"builtin",
            "description":"Navigate the shared preview within its approved local origin and read the resulting page.",
            "parameters":{"type":"object","additionalProperties":false,"required":["url"],"properties":{"browserId":{"type":"string"},"url":{"type":"string","maxLength":4096}}}}),
            json!({"name":"browser.snapshot","category":"browser","tier":"standard","source":"builtin",
            "description":"Read a text snapshot of the managed preview shared with this chat.",
            "parameters":{"type":"object","additionalProperties":false,"properties":{"browserId":{"type":"string"},"maxElements":{"type":"integer","minimum":1,"maximum":30}}}}),
            json!({"name":"browser.scroll","category":"browser","tier":"standard","source":"builtin",
            "description":"Scroll the shared preview to an absolute position and return the new snapshot.",
            "parameters":{"type":"object","required":["x","y"],"additionalProperties":false,"properties":{
                "browserId":{"type":"string"},"x":{"type":"number"},"y":{"type":"number"}}}}),
            field_definition(
                "browser.type",
                "text",
                "Fill one visible text field in the shared preview. Secret and file inputs are excluded.",
            ),
            field_definition(
                "browser.select",
                "value",
                "Choose one enabled option by value in a visible select element in the shared preview.",
            ),
            json!({"name":"browser.wait","category":"browser","tier":"standard","source":"builtin",
            "description":"Wait for a visible CSS selector or a short delay in the shared preview, then return a snapshot.",
            "parameters":{"type":"object","additionalProperties":false,"properties":{
                "browserId":{"type":"string"},"selector":{"type":"string","maxLength":4096},
                "timeoutMs":{"type":"integer","minimum":1,"maximum":60000,"default":10000},
                "durationMs":{"type":"integer","minimum":1,"maximum":5000}}}}),
            json!({"name":"browser.inspect","category":"browser","tier":"standard","source":"builtin",
            "description":"Inspect the shared preview and optionally diagnose a selector.",
            "parameters":{"type":"object","additionalProperties":false,"properties":{"browserId":{"type":"string"},"selector":{"type":"string"}}}}),
        ];
        definitions.extend(super::browser_workflows::definitions());
        #[cfg(target_os = "linux")]
        let definitions = {
            let mut tools = definitions;
            tools.push(json!({"name":"browser.record","category":"browser","tier":"standard","source":"builtin",
            "description":"Record the shared preview. Capture saves a three-second GIF. Start a GIF or MP4 before an interaction and stop to save the clip. Changing browser control discards the recording.",
            "parameters":{"type":"object","additionalProperties":false,"required":["action"],"properties":{
                "action":{"type":"string","enum":["capture","start","status","stop"]},"format":{"type":"string","enum":["gif","mp4"]}}}}));
            tools.push(json!({"name":"browser.screenshot","category":"browser","tier":"standard","source":"builtin",
            "description":"Save a PNG of the shared preview to a new project file and display it in chat. Defaults to .jait/shots/.",
            "parameters":{"type":"object","additionalProperties":false,"properties":{
                "browserId":{"type":"string"},"path":{"type":"string","maxLength":4096}}}}));
            tools
        };
        definitions
    }
}

#[cfg(unix)]
fn field_definition(name: &str, parameter: &str, description: &str) -> Value {
    json!({"name":name,"category":"browser","tier":"standard","source":"builtin","description":description,
        "parameters":{"type":"object","required":["selector",parameter],"additionalProperties":false,"properties":{
            "browserId":{"type":"string"},"selector":{"type":"string","maxLength":4096},
            (parameter):{"type":"string","maxLength":65536},
            "expected":{"type":"string","description":"Optional JSON identity of the field from a fresh snapshot. Reject the action if the identity has changed."}}}})
}

#[cfg(unix)]
fn field_identity(raw: &str) -> Option<Value> {
    let guard: Value = serde_json::from_str(raw).ok()?;
    let fields = guard.as_object()?;
    let bounded = |value: &Value, max| {
        value
            .as_str()
            .is_some_and(|s| s.encode_utf16().count() <= max)
    };
    if !(guard["documentUrl"].as_str().is_some_and(|s| !s.is_empty())
        && guard["documentTimeOrigin"].is_number()
        && guard["tagName"].as_str().is_some_and(|s| !s.is_empty())
        && guard["name"].is_string()
        && guard["text"].is_string())
    {
        return None;
    }
    fields
        .iter()
        .all(|(key, value)| match key.as_str() {
            "documentUrl" => bounded(value, 4096),
            "documentTimeOrigin" => value.as_f64().is_some_and(f64::is_finite),
            "tagName" => bounded(value, 100),
            "name" | "text" => bounded(value, 200),
            "inputType" => bounded(value, 50),
            "option" => value.as_object().is_some_and(|o| {
                o.len() == 2 && bounded(&value["value"], 200) && bounded(&value["label"], 200)
            }),
            _ => false,
        })
        .then_some(guard)
}

pub(crate) fn public_definitions() -> Vec<Value> {
    let definitions = definitions();
    #[cfg(unix)]
    let definitions = definitions
        .into_iter()
        .chain(
            super::preview_chat::definitions()
                .filter_map(|(definition, compatibility)| (!compatibility).then_some(definition)),
        )
        .collect();
    definitions
}

impl BrowserTools {
    pub fn new(profiles: BrowserProfiles, db: crate::db::worker::DatabaseWorker) -> Self {
        #[cfg(not(unix))]
        let _ = db;
        Self {
            profiles,
            #[cfg(unix)]
            workflows: super::browser_workflows::Workflows::new(db),
            #[cfg(unix)]
            handoff: Default::default(),
            #[cfg(target_os = "linux")]
            recordings: Default::default(),
            #[cfg(unix)]
            runtime: Default::default(),
            #[cfg(unix)]
            preview: Default::default(),
        }
    }

    #[cfg(unix)]
    pub fn attach(
        &self,
        runtime: &Arc<super::preview_mount::PreviewRuntime>,
        questions: crate::services::input_requests::UserQuestionService,
    ) {
        let tool = crate::tools::browser_handoff::BrowserHandoffTool::with_default_ticker(
            Arc::new(Arc::downgrade(runtime)),
            Arc::new(questions),
        );
        assert!(
            self.handoff.set(tool).is_ok(),
            "browser handoff is attached once"
        );
        self.runtime
            .set(Arc::downgrade(runtime))
            .expect("preview runtime is attached once");
    }

    #[cfg(unix)]
    pub(crate) fn attach_preview_tools(&self, tools: super::preview_chat::ChatPreviewTools) {
        assert!(
            self.preview.set(tools).is_ok(),
            "preview tools are attached once"
        );
    }

    pub(crate) fn registered_definitions(&self) -> Vec<(Value, bool)> {
        let definitions = definitions()
            .into_iter()
            .map(|definition| (definition, false));
        #[cfg(unix)]
        let definitions = definitions.chain(
            self.preview
                .get()
                .into_iter()
                .flat_map(|_| super::preview_chat::definitions()),
        );
        definitions.collect()
    }

    pub async fn execute(&self, name: &str, input: Value, ctx: &ToolExecutionContext) -> Value {
        let cancelled = || json!({"ok":false,"message":"Cancelled"});
        if ctx.cancellation.is_cancelled() {
            return cancelled();
        }
        #[cfg(unix)]
        if name == "browser.handoff" {
            let Some(tool) = self.handoff.get() else {
                return json!({"ok":false,"message":"Browser handoff unavailable"});
            };
            if !input.as_object().is_some_and(|o| {
                o.iter()
                    .all(|(k, v)| matches!(k.as_str(), "message" | "requestId") && v.is_string())
            }) {
                return json!({"ok":false,"message":"Invalid browser handoff arguments"});
            }
            let mut handoff = crate::tools::browser_handoff::HandoffContext::new(
                &ctx.session_id,
                Some(&ctx.user_id),
            );
            handoff.project_root = Some(&ctx.project_root);
            if let Some(output) = ctx.on_output.clone() {
                handoff = handoff.with_output(Arc::new(move |text| output(text.to_owned())));
            }
            let answer = tool.execute(&input, &handoff);
            tokio::pin!(answer);
            let result = tokio::select! { biased;
                ()=ctx.cancellation.wait_cancelled()=>{handoff.cancel.cancel();answer.await},
                result=&mut answer=>result,
            };
            return result.to_value();
        }
        #[cfg(unix)]
        if name.starts_with("browser.workflow.") {
            return self.workflows.execute(name, &input, ctx).await;
        }
        if name == "browser.profiles" {
            let profiles = self.profiles.clone();
            let owner = ctx.user_id.clone();
            let signal = ctx.cancellation.clone();
            return tokio::task::spawn_blocking(move || {
                if signal.is_cancelled() {
                    return cancelled();
                }
                crate::routes::browser_profiles::execute_tool(&profiles, &owner, &input)
            })
            .await
            .unwrap_or_else(|_| json!({"ok":false,"message":"Browser profiles unavailable"}));
        }
        #[cfg(unix)]
        if let Some(operation) = super::preview_chat::operation(name) {
            let Some(tools) = self.preview.get() else {
                return json!({"ok":false,"message":"Preview service is not available"});
            };
            return super::preview_chat::execute(tools, operation, &input, ctx).await;
        }
        #[cfg(unix)]
        if let Some(runtime) = self.runtime.get().and_then(Weak::upgrade) {
            if matches!(name, "browser.observe" | "browser.extract") {
                return self.workflows.discover(name, &input, ctx, &runtime).await;
            }
            let Some(args) = input.as_object() else {
                return json!({"ok":false,"message":"Invalid browser arguments"});
            };
            let valid = args.iter().all(|(key, value)| match (name, key.as_str()) {
                ("browser.check", "selector") => value
                    .as_str()
                    .is_some_and(|s| (1..=1000).contains(&s.encode_utf16().count())),
                ("browser.check", "text") => value
                    .as_str()
                    .is_some_and(|s| s.encode_utf16().count() <= 4000),
                ("browser.check", _) => false,
                (_, "browserId") => value.is_string(),
                ("browser.network", _) => !value.is_null(),
                ("browser.inspect" | "browser.open", "selector") => {
                    value.as_str().is_some_and(|s| s.len() <= 4096)
                }
                ("browser.screenshot", "path") => value.as_str().is_some_and(|s| {
                    s.len() <= 4096
                        && (s.trim().is_empty() || s.trim().to_ascii_lowercase().ends_with(".png"))
                }),
                ("browser.type", "text") | ("browser.select", "value") => value
                    .as_str()
                    .is_some_and(|s| s.encode_utf16().count() <= 65536),
                ("browser.select" | "browser.type", "expected") => {
                    value.as_str().is_some_and(|s| s.len() <= 32768)
                }
                ("browser.scroll", "x" | "y") => value
                    .as_f64()
                    .is_some_and(|n| n.is_finite() && n.abs() <= i32::MAX as f64),
                ("browser.wait", "durationMs") => {
                    value.as_u64().is_some_and(|n| (1..=5000).contains(&n))
                }
                ("browser.wait", "timeoutMs") => {
                    value.as_u64().is_some_and(|n| (1..=60000).contains(&n))
                }
                ("browser.wait" | "browser.type" | "browser.select", "selector")
                | ("browser.navigate" | "browser.open", "url") => value
                    .as_str()
                    .is_some_and(|s| !s.trim().is_empty() && s.len() <= 4096),
                ("browser.snapshot", "maxElements") => {
                    value.as_u64().is_some_and(|n| (1..=30).contains(&n))
                }
                _ => false,
            });
            let invalid = || json!({"ok":false,"message":"Invalid browser arguments"});
            if !valid {
                return invalid();
            }
            let operation;
            let (message, action) = match name {
                "browser.scroll" => {
                    if !input["x"].is_number() || !input["y"].is_number() {
                        return invalid();
                    }
                    operation = json!({"kind":"scroll","x":input["x"],"y":input["y"]});
                    (
                        "Shared preview scrolled",
                        PageAction::Interact(&operation, &ctx.cancellation),
                    )
                }
                "browser.select" | "browser.type" => {
                    let (kind, key) = if name == "browser.type" {
                        ("fill", "text")
                    } else {
                        ("select", "value")
                    };
                    if !input["selector"].is_string() || !input[key].is_string() {
                        return invalid();
                    }
                    let expected = match input["expected"].as_str() {
                        None | Some("") => Value::Null,
                        Some(raw) => match field_identity(raw) {
                            Some(identity) => identity,
                            None => return invalid(),
                        },
                    };
                    operation = json!({"kind":kind,"value":input[key],"expected":expected});
                    (
                        "Shared preview field updated",
                        PageAction::Interact(&operation, &ctx.cancellation),
                    )
                }
                "browser.network" => {
                    if super::preview_network::Query::parse(&input).is_none() {
                        return invalid();
                    }
                    (
                        "Shared preview requests captured",
                        PageAction::Network(&ctx.cancellation),
                    )
                }
                "browser.snapshot" => ("Browser snapshot captured", PageAction::Read),
                #[cfg(target_os = "linux")]
                "browser.screenshot" => (
                    "Screenshot saved and displayed in chat",
                    PageAction::Screenshot(ctx),
                ),
                "browser.open" if input.get("url").is_none() => {
                    ("Browser inspection captured", PageAction::Read)
                }
                "browser.check" if input["selector"].is_string() => {
                    ("Browser check", PageAction::Read)
                }
                "browser.inspect" => ("Browser inspection captured", PageAction::Read),
                "browser.wait" => {
                    let action = match (input["durationMs"].as_u64(), input["selector"].as_str()) {
                        (Some(ms), None) => PageAction::Delay(ms),
                        (None, Some(_)) => PageAction::WaitForSelector(
                            input["timeoutMs"].as_u64().unwrap_or(10000),
                        ),
                        _ => return invalid(),
                    };
                    ("browser.wait executed", action)
                }
                "browser.navigate" | "browser.open" => {
                    let Some(url) = input["url"].as_str() else {
                        return invalid();
                    };
                    (
                        "Shared preview navigated",
                        PageAction::Navigate(url, &ctx.cancellation),
                    )
                }
                _ => return invalid(),
            };
            let read = runtime.agent_page(&ctx.user_id, &ctx.session_id, &input, action);
            let result = tokio::select! {
                biased;
                () = ctx.cancellation.wait_cancelled() => return cancelled(),
                result = async {
                    match action {
                        PageAction::WaitForSelector(ms) => tokio::time::timeout(std::time::Duration::from_millis(ms), read).await,
                        _ => Ok(read.await),
                    }
                } => match result {
                    Ok(page) => page,
                    Err(_) => return json!({"ok":false,"message":"Timed out waiting for a visible selector"}),
                },
            };
            if let Some(data) = result {
                if name == "browser.check" {
                    let target = &data["target"];
                    let matched = target["found"] == true
                        && input["text"].as_str().is_none_or(|text| {
                            target["text"].as_str().unwrap_or_default().contains(text)
                        });
                    let message = if matched {
                        "Expected browser result verified"
                    } else {
                        "Expected browser result missing; workflow stopped"
                    };
                    return json!({"ok":matched,"message":message,"data":{"matched":matched}});
                }
                if matches!(action, PageAction::Network(..)) {
                    let count = data["entries"].as_array().map_or(0, Vec::len);
                    let next = &data["nextSeq"];
                    return json!({"ok":true,"message":format!("{count} network request(s) captured (nextSeq={next})"),"data":data});
                }
                return json!({"ok":true,"message":message,"data":data});
            }
            #[cfg(target_os = "linux")]
            if matches!(action, PageAction::Screenshot(..)) {
                return json!({"ok":false,"message":"Could not save screenshot. Check preview sharing, privacy and the new PNG path inside the project."});
            }
            if matches!(action, PageAction::Interact(..)) {
                return json!({"ok":false,"message":"Preview action unavailable. Check sharing, privacy and the current target before retrying."});
            }
            if matches!(action, PageAction::Navigate(..)) {
                return json!({"ok":false,"message":"Cannot navigate this preview. Check sharing, privacy and the approved local origin before retrying."});
            }
        }
        json!({"ok":false,"message":"A shared, non-secret preview is required for this session."})
    }
}

/// Keep captured bytes out of tool results and retain the authorized project
/// descriptor across the browser call. A replaced project cannot receive them.
#[cfg(target_os = "linux")]
pub(super) async fn task_image(
    runtime: &super::preview_mount::PreviewRuntime,
    ctx: &ToolExecutionContext,
) -> Option<Vec<u8>> {
    let frame = recording::frame(runtime, ctx).await?;
    (!ctx.cancellation.is_cancelled()
        && !frame.revoked.is_cancelled()
        && !frame.closed.is_cancelled()
        && frame.origin.is_current()
        && frame.screenshot.bytes.len() <= 4 * 1024 * 1024)
        .then_some(frame.screenshot.bytes)
}

#[cfg(target_os = "linux")]
pub(super) struct RecordedFrame {
    pub(super) screenshot: PendingScreenshot,
    pub(super) browser_id: String,
    pub(super) origin: crate::services::preview_host::ReadyPreviewOrigin,
    pub(super) revoked: crate::execution::process_runner::ProcessCancellation,
    pub(super) closed: crate::execution::process_runner::ProcessCancellation,
}

#[cfg(target_os = "linux")]
pub(super) struct PendingScreenshot {
    root: super::preview_authority::PinnedLocalWorkspace,
    relative: std::path::PathBuf,
    bytes: Vec<u8>,
    cancellation: crate::execution::process_runner::ProcessCancellation,
}

#[cfg(target_os = "linux")]
impl PendingScreenshot {
    pub(super) async fn capture(
        scope: &super::preview_authority::LocalPreviewScope,
        browser: &super::preview_managed::ManagedPreviewMetrics,
        input: &Value,
        ctx: &ToolExecutionContext,
    ) -> Option<Self> {
        use base64::{Engine as _, engine::general_purpose::STANDARD};
        let pin = || {
            scope.pin(
                ctx.user_id.clone(),
                ctx.session_id.clone(),
                ctx.project_root.clone(),
            )
        };
        let root = pin().await.ok()?;
        let requested = input["path"]
            .as_str()
            .map(str::trim)
            .filter(|path| !path.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| format!(".jait/shots/browser-{}.png", uuid::Uuid::new_v4()));
        let relative = super::chat_tools::relative(&root.path, &requested).ok()?;
        if ctx.cancellation.is_cancelled() {
            return None;
        }
        let encoded = browser.screenshot().await?;
        let bytes = tokio::task::spawn_blocking(move || STANDARD.decode(encoded))
            .await
            .ok()?
            .ok()?;
        if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") || !root.matches(&pin().await.ok()?).ok()? {
            return None;
        }
        Some(Self {
            root,
            relative,
            bytes,
            cancellation: ctx.cancellation.clone(),
        })
    }

    pub(super) async fn save(
        self,
        browser_id: String,
        origin: crate::services::preview_host::ReadyPreviewOrigin,
        revoked: crate::execution::process_runner::ProcessCancellation,
        closed: crate::execution::process_runner::ProcessCancellation,
    ) -> Option<Value> {
        tokio::task::spawn_blocking(move || {
            if self.cancellation.is_cancelled()
                || revoked.is_cancelled()
                || closed.is_cancelled()
                || !origin.is_current()
            {
                return None;
            }
            self.root
                .directory
                .write_new_private(&self.relative, &self.bytes)
                .ok()?;
            let path = self.root.path.join(self.relative);
            Some(json!({"browserId":browser_id,"result":{"path":path,"capturePath":path}}))
        })
        .await
        .ok()?
    }
}

#[cfg(unix)]
impl BrowserTools {
    pub(crate) fn operation(&self) -> crate::security::consent_executor::BrowserOperation {
        use crate::security::consent_executor::ToolResult;
        let tools = self.clone();
        Arc::new(move |executor, name, input, ctx, caller| {
            let tools = tools.clone();
            Box::pin(async move {
                if name == "browser.task"
                    && let Some(runtime) = tools.runtime.get().and_then(Weak::upgrade)
                {
                    return Ok(tools
                        .workflows
                        .task(executor, runtime, input, ctx, caller)
                        .await);
                }
                if name == "browser.workflow.run" {
                    return Ok(tools.workflows.run(executor, input, ctx).await);
                }
                #[cfg(target_os = "linux")]
                if name == "browser.record"
                    && let Some(runtime) = tools.runtime.get().and_then(Weak::upgrade)
                {
                    let value = tools
                        .recordings
                        .execute(
                            runtime,
                            input.clone(),
                            ctx,
                            caller,
                            executor.recording_authority(),
                        )
                        .await;
                    return serde_json::from_value(value)
                        .map_err(|_| "Invalid browser result".to_owned());
                }

                Ok(ToolResult::message(false, "Shared browser unavailable"))
            })
        })
    }

    pub(crate) fn click_reviewer(&self) -> crate::security::consent_executor::ClickReviewer {
        let settings = self.clone();
        Arc::new(move |input, ctx| {
            let tools = settings.clone();
            Box::pin(async move { tools.review_click(input, ctx).await })
        })
    }

    async fn review_click(
        &self,
        input: &Value,
        ctx: &ToolExecutionContext,
    ) -> Option<crate::security::consent_executor::ReviewedClick> {
        use crate::security::consent_executor::{ReviewedClick, ToolResult};
        let runtime = self.runtime.get().and_then(Weak::upgrade)?;
        let operation = click_operation(input)?;
        let pinned = OnceLock::new();
        let captured = runtime
            .agent_page(
                &ctx.user_id,
                &ctx.session_id,
                input,
                PageAction::ReviewClick(&operation, &ctx.cancellation, &pinned),
            )
            .await?;
        let revoked = pinned.into_inner()?;
        let review = &captured["review"];
        let selector = review["selector"]
            .as_str()
            .filter(|s| !s.is_empty() && s.len() <= 4096)?;
        let button = review["label"]
            .as_str()
            .filter(|s| !s.is_empty() && s.len() <= 800)?;
        let page = url::Url::parse(review["documentUrl"].as_str()?).ok()?;
        let destination = url::Url::parse(review["destination"].as_str()?).ok()?;
        if !matches!(page.scheme(), "http" | "https")
            || page.origin() != destination.origin()
            || !destination.username().is_empty()
            || destination.password().is_some()
            || destination.query().is_some()
            || destination.fragment().is_some()
        {
            return None;
        }
        let kind = review["kind"].as_str()?;
        let summary = match kind {
            "submit" => "Submit the reviewed form",
            "link" => "Open the reviewed link",
            "control" => "Click the reviewed control",
            _ => return None,
        };
        let preview=json!({"action":button,"destination":destination.as_str(),"method":review["method"],"fields":review["fields"]}).as_object()?.clone();
        let target = json!({"browserId":captured["browserId"].as_str()?,"selector":selector});
        let click = json!({"kind":"click","review":review,"ticket":operation["ticket"]});
        let token = revoked.clone();
        Some(ReviewedClick {
            summary: summary.into(),
            preview,
            navigates: kind != "control",
            revoked,
            effect: Arc::new(move |_, _, context, permit| {
                let (runtime, click, target, token) = (
                    runtime.clone(),
                    click.clone(),
                    target.clone(),
                    token.clone(),
                );
                Box::pin(async move {
                    let _permit = permit;
                    let data = runtime
                        .agent_page(
                            &context.user_id,
                            &context.session_id,
                            &target,
                            PageAction::Click(&click, &context.cancellation, &token),
                        )
                        .await;
                    Ok(match data {
                        Some(value) => ToolResult {
                            ok: true,
                            message: "Clicked the reviewed control".into(),
                            data: Some(value),
                        },
                        None => ToolResult::message(
                            false,
                            "The reviewed control or sharing grant changed. Check the current page before retrying.",
                        ),
                    })
                })
            }),
        })
    }
}

#[cfg(unix)]
fn click_operation(input: &Value) -> Option<Value> {
    let args = input.as_object()?;
    if !args.iter().all(|(field, value)| {
        let limit = match field.as_str() {
            "browserId" => 256,
            "selector" => 4096,
            "target" => 500,
            "expected" => 8192,
            _ => return false,
        };
        value
            .as_str()
            .is_some_and(|s| !s.trim().is_empty() && s.len() <= limit)
    }) || args.contains_key("selector") == args.contains_key("target")
    {
        return None;
    }
    let expected = match input.get("expected") {
        Some(value) if args.contains_key("selector") => field_identity(value.as_str()?)?,
        Some(_) => return None,
        None => Value::Null,
    };
    Some(
        json!({"kind":"reviewClick","ticket":uuid::Uuid::new_v4().to_string(),"target":input["target"],"expected":expected}),
    )
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn click_arguments_cannot_supply_a_review_or_reuse_a_ticket() {
        let selector = json!({"selector":"#save","expected":identity().to_string()});
        let resolved = click_operation(&selector).unwrap();
        assert_eq!(resolved["expected"], identity());
        assert_ne!(
            click_operation(&selector).unwrap()["ticket"],
            resolved["ticket"]
        );
        assert!(click_operation(&json!({"target":"Save draft"})).is_some());
        for input in [
            json!({}),
            json!({"selector":" "}),
            json!({"selector":"#save","review":{}}),
            json!({"selector":"#save","ticket":"fake"}),
            json!({"selector":"#save","target":"Save"}),
            json!({"target":"Save","expected":identity().to_string()}),
            json!({"target":"a".repeat(501)}),
            json!({"selector":"#save","expected":"{}"}),
            json!({"selector":"b","browserId":true}),
        ] {
            assert!(click_operation(&input).is_none(), "{input}");
        }
    }

    fn identity() -> Value {
        json!({
            "documentUrl": "http://localhost:3000/settings",
            "documentTimeOrigin": 1777777777777.25_f64,
            "tagName": "input", "name": "Label", "text": "", "inputType": "text"
        })
    }

    #[test]
    fn field_identity_requires_a_complete_bounded_snapshot() {
        let expected = identity();
        assert_eq!(
            field_identity(&expected.to_string()),
            Some(expected.clone())
        );
        for key in [
            "documentUrl",
            "documentTimeOrigin",
            "tagName",
            "name",
            "text",
        ] {
            let mut missing = expected.clone();
            missing.as_object_mut().unwrap().remove(key);
            assert!(field_identity(&missing.to_string()).is_none(), "{key}");
        }
        for (key, value) in [
            ("documentUrl", json!("")),
            ("documentTimeOrigin", json!("1")),
            ("tagName", json!("")),
            ("text", json!(false)),
            ("inputType", Value::Null),
            ("unknown", json!("extra")),
            ("name", json!("🌎".repeat(101))),
        ] {
            let mut invalid = expected.clone();
            invalid[key] = value;
            assert!(field_identity(&invalid.to_string()).is_none(), "{key}");
        }
        assert!(field_identity("null").is_none());
        assert!(field_identity("{").is_none());
    }

    #[test]
    fn select_identity_accepts_only_an_exact_option_pair() {
        let mut expected = identity();
        expected.as_object_mut().unwrap().remove("inputType");
        expected["tagName"] = json!("select");
        expected["option"] = json!({"value":"a", "label":"🌎".repeat(100)});
        assert_eq!(
            field_identity(&expected.to_string()),
            Some(expected.clone())
        );
        for invalid in [
            json!({"value":"a"}),
            json!({"label":"A", "other":"a"}),
            json!({"value":"a", "label":"A", "selected":true}),
            json!({"value":"a", "label":"a".repeat(201)}),
            Value::Null,
        ] {
            expected["option"] = invalid;
            assert!(field_identity(&expected.to_string()).is_none());
        }
    }
}
