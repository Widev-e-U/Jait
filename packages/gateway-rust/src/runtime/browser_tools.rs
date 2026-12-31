//! Chat access to isolated public browsers, shared previews and owner profiles.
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
    FastClickSnapshot(
        &'a str,
        &'a crate::execution::process_runner::ProcessCancellation,
        &'a OnceLock<crate::execution::process_runner::ProcessCancellation>,
    ),
    Evaluate(
        &'a Value,
        &'a crate::execution::process_runner::ProcessCancellation,
        &'a crate::execution::process_runner::ProcessCancellation,
    ),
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
    RecordFrame(&'a ToolExecutionContext, &'a OnceLock<RecordedFrame>, bool),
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
    database: crate::db::worker::DatabaseWorker,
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

#[cfg(unix)]
fn open_definition(name: &str) -> Value {
    json!({"name":name,"category":"browser","tier":"standard","source":"builtin",
        "description":"Inspect this chat's shared browser. With a URL, request individual approval to open a public HTTP(S) site in an isolated browser or navigate within a shared local preview. A new public origin starts a fresh browser.",
        "parameters":{"type":"object","additionalProperties":false,"properties":{
            "browserId":{"type":"string"},"url":{"type":"string","maxLength":4096},"selector":{"type":"string","maxLength":4096}}}})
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
            "description":"Review and click a unique visible control in the shared preview. Pass a CSS selector or an exact visible label. Each click requires interactive approval. Named enabled form fields may be included for review.",
            "parameters":{"type":"object","additionalProperties":false,"properties":{
                "browserId":{"type":"string"},"selector":{"type":"string","maxLength":4096},
                "target":{"type":"string","maxLength":500},"expected":{"type":"string","maxLength":8192}}}}),
            json!({"name":"browser.eval","category":"browser","tier":"standard","source":"builtin",
            "description":"Run a JavaScript expression once in the current public page, with individual approval. Returns the value and awaits promises. Cannot run on local previews or after private handoff.",
            "parameters":{"type":"object","additionalProperties":false,"required":["expression"],"properties":{
                "browserId":{"type":"string","maxLength":256},
                "expression":{"type":"string","minLength":1,"maxLength":8192},
                "timeoutMs":{"type":"integer","minimum":1,"maximum":300000}}}}),
            open_definition("browser.open"),
            json!({"name":"browser.navigate","category":"browser","tier":"standard","source":"builtin",
            "description":"Request individual approval to open and read a public HTTP(S) page in this chat's isolated browser or navigate within a shared local preview. Changing public origins starts a fresh browser.",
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
                "Fill one visible field with exactly one of text or password. For a supplied password, verify authorization, site, account and purpose, then call this tool directly. File inputs are excluded.",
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
    let mut definition = json!({"name":name,"category":"browser","tier":"standard","source":"builtin","description":description,
        "parameters":{"type":"object","required":["selector",parameter],"additionalProperties":false,"properties":{
            "browserId":{"type":"string"},"selector":{"type":"string","maxLength":4096},
            (parameter):{"type":"string","maxLength":65536},
            "expected":{"type":"string","description":"Optional JSON identity of the field from a fresh snapshot. Reject the action if the identity has changed."}}}});
    if name == "browser.type" {
        definition["parameters"]["required"] = json!(["selector"]);
        definition["parameters"]["properties"]["password"] = json!({
            "type":"string","minLength":1,"maxLength":65536,"writeOnly":true,
            "description":"User-supplied password. Only fills a password input. Omit text."
        });
    }
    definition
}

#[cfg(unix)]
#[derive(Debug, PartialEq, Eq)]
enum WaitPlan {
    Delay(u64),
    WaitForSelector(u64),
}

/// TS `browser.wait` dispatch (`browser-tools.ts:997-1006`): a present
/// `durationMs` delays unless a selector is also given, and JS truthiness
/// makes an empty selector string count as absent in both branches. The
/// 1..=5000 / 1..=60000 bounds are enforced by argument validation before
/// dispatch; this only chooses the branch (and the 10000 default timeout).
/// The two rejection branches carry the exact errors TS throws there
/// (`"Choose a selector or a duration."` / `"A selector or duration is
/// required."`).
#[cfg(unix)]
fn wait_plan(input: &Value) -> Result<WaitPlan, &'static str> {
    let selector = input["selector"].as_str().filter(|s| !s.is_empty());
    match (
        crate::text::js_unsigned_integer(&input["durationMs"]),
        selector,
    ) {
        (Some(ms), None) => Ok(WaitPlan::Delay(ms)),
        (None, Some(_)) => Ok(WaitPlan::WaitForSelector(
            crate::text::js_unsigned_integer(&input["timeoutMs"]).unwrap_or(10000),
        )),
        (Some(_), Some(_)) => Err("Choose a selector or a duration."),
        (None, None) => Err("A selector or duration is required."),
    }
}

/// TS `browser.open`/`browser.inspect` success message
/// (`browser-tools.ts:566-570`): with a truthy selector the inspect pass
/// reports `Browser inspection captured for {selector}` — including when
/// it follows a successful navigation. (The secret-safe suppressed
/// variant has no managed-preview counterpart: secret-safe sessions have
/// no shared preview to inspect.)
#[cfg(unix)]
fn open_inspection_message(input: &Value, fallback: &str) -> String {
    match input["selector"].as_str() {
        Some(selector) if !selector.is_empty() => {
            format!("Browser inspection captured for {selector}")
        }
        _ => fallback.to_owned(),
    }
}

/// TS screenshot success wording (`browser-tools.ts:1150`): names the
/// saved path and instructs the agent not to display it again.
#[cfg(unix)]
#[allow(dead_code)]
fn screenshot_saved_message(path: &str) -> String {
    format!(
        "Screenshot saved to {path} and displayed in chat. Do not call image.view or display this screenshot again."
    )
}

/// TS `makeActionTool` success message (`browser-tools.ts:627`):
/// `${name} executed` — also for preview-targeted calls, which run
/// through the same factory in TS.
#[cfg(unix)]
fn executed_message(name: &str) -> String {
    format!("{name} executed")
}

/// TS `browser.navigate` success message (`browser-tools.ts:349`):
/// `Navigated to {snapshot.url}` — the post-navigation page URL,
/// which the preview payload carries as `documentUrl`; falls back
/// to the requested target.
#[cfg(unix)]
fn navigated_message(data: &Value, input: &Value) -> String {
    let url = data["documentUrl"]
        .as_str()
        .or_else(|| input["url"].as_str())
        .unwrap_or_default();
    format!("Navigated to {url}")
}

#[cfg(unix)]
fn field_operation(name: &str, input: &Value) -> Option<Value> {
    input["selector"].as_str()?;
    let (kind, key) = match (name, input.get("text"), input.get("password")) {
        ("browser.type", Some(_), None) => ("fill", "text"),
        ("browser.type", None, Some(value)) if !value.as_str()?.is_empty() => ("fill", "password"),
        ("browser.select", None, None) => ("select", "value"),
        _ => return None,
    };
    let value = input[key].as_str()?;
    let expected = match input["expected"].as_str() {
        None | Some("") => Value::Null,
        Some(raw) => field_identity(raw)?,
    };
    Some(json!({"kind":kind,"value":value,"expected":expected,"password":key == "password"}))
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

// Resolve gateway aliases before passing arguments to a managed browser handler.
fn managed_browser_input<'a>(
    name: &str,
    mut input: std::borrow::Cow<'a, Value>,
) -> Result<std::borrow::Cow<'a, Value>, String> {
    use super::browser_sessions::{BrowserTargetKind, parse_browser_target};

    if input.get("node_id").is_some() || input.get("deviceId").is_some() {
        return Err("The shared preview cannot execute browser actions on a paired device.".into());
    }
    if input.get("nodeId").is_some() {
        let mut resolved = crate::tools::remote_executor::resolve_call_node_target(name, &input);
        if let Some(message) = resolved["error"].as_str() {
            return Err(message.to_owned());
        }
        if resolved["forcesLocal"] != true {
            return Err("The shared preview requires a local gateway target.".into());
        }
        input = std::borrow::Cow::Owned(resolved["input"].take());
    }
    if input.get("headless").is_some() || input.get("persistent").is_some() {
        return Err("The shared preview cannot change browser launch settings.".into());
    }
    // These tools use target for a profile default, control label or project URL.
    let tool_target = matches!(name, "browser.profiles" | "browser.click" | "preview.open");
    let route_key = if input.get("mode").is_some() {
        if !tool_target && input.get("target").is_some() {
            return Err("Cannot combine target and browser mode on the shared preview.".into());
        }
        "mode"
    } else if !tool_target && input.get("target").is_some() {
        "target"
    } else {
        return Ok(input);
    };
    let route = input[route_key]
        .as_str()
        .ok_or("Browser target must be a string.")?;
    let parsed = parse_browser_target(&json!({"target":route}), true).map_err(|error| error.0)?;
    if parsed.kind != BrowserTargetKind::Local {
        return Err("This browser target is unavailable on the shared-preview executor.".into());
    }
    if let Some(args) = input.to_mut().as_object_mut() {
        args.remove(route_key);
    }
    Ok(input)
}

#[cfg(unix)]
fn navigation_failure(target: &str) -> Value {
    // Classify only the supplied destination. Never reveal a private preview's URL.
    let local = url::Url::parse(crate::text::js_trim(target)).is_ok_and(|url| {
        url.port_or_known_default().is_some_and(|port| {
            super::preview_origin_relay::loopback_destinations(&url, port).is_ok()
        })
    });
    if local {
        json!({"ok":false,"message":"Share a ready, non-secret preview in this chat and use its exact scheme, host and port. Check the browser ID if supplied."})
    } else {
        json!({"ok":false,"message":"Use a public HTTP or HTTPS website on port 80 or 443 without credentials, or the exact shared local preview origin. For public text only, request web.fetch separately."})
    }
}

impl BrowserTools {
    pub fn new(profiles: BrowserProfiles, db: crate::db::worker::DatabaseWorker) -> Self {
        Self {
            profiles,
            database: db.clone(),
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

    /// Bind the native chat's authenticated model on its per-turn tool clone.
    #[allow(dead_code)]
    pub(crate) fn for_jait_turn(
        &self,
        user: &str,
        session: &str,
        model: crate::services::jait_llm::ResolvedJaitLlmConfig,
    ) -> Self {
        let tools = self.clone();
        #[cfg(unix)]
        let tools = {
            let mut tools = tools;
            tools.workflows.bind_jait_turn_model(user, session, model);
            tools
        };
        #[cfg(not(unix))]
        let _ = (user, session, model);
        tools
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

    pub(crate) fn registered_definitions(&self) -> impl Iterator<Item = (&'static Value, bool)> {
        static DEFINITIONS: std::sync::LazyLock<Vec<Value>> = std::sync::LazyLock::new(definitions);
        let definitions = DEFINITIONS.iter().map(|definition| (definition, false));
        #[cfg(unix)]
        let definitions = {
            static INSPECT: std::sync::LazyLock<Value> =
                std::sync::LazyLock::new(|| open_definition("browser.inspect"));
            static PREVIEW: std::sync::LazyLock<Vec<(Value, bool)>> =
                std::sync::LazyLock::new(|| super::preview_chat::definitions().collect());
            definitions.chain(std::iter::once((&*INSPECT, true))).chain(
                self.preview.get().into_iter().flat_map(|_| {
                    PREVIEW
                        .iter()
                        .map(|(definition, compatibility)| (definition, *compatibility))
                }),
            )
        };
        definitions
    }

    pub async fn execute(&self, name: &str, input: Value, ctx: &ToolExecutionContext) -> Value {
        let name = if name == "browser.inspect" {
            "browser.open"
        } else {
            name
        };
        if name == "browser.open" && crate::text::js_trim(&ctx.session_id).is_empty() {
            return json!({"ok":false,"message":"A valid chat session is required to open a browser."});
        }
        let cancelled = || json!({"ok":false,"message":"Cancelled"});
        if ctx.cancellation.is_cancelled() {
            return cancelled();
        }
        let input = match managed_browser_input(name, std::borrow::Cow::Owned(input)) {
            Ok(input) => input.into_owned(),
            Err(message) => return json!({"ok":false,"message":message}),
        };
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
        if (name == "browser.open" && input.get("url").is_some()) || name == "browser.navigate" {
            let valid = input["url"].as_str().is_some_and(|raw| {
                raw.encode_utf16().count() <= 4096
                    && !raw.chars().any(char::is_control)
                    && url::Url::parse(crate::text::js_trim(raw)).is_ok_and(|url| {
                        matches!(url.scheme(), "http" | "https")
                            && url.has_host()
                            && url.username().is_empty()
                            && url.password().is_none()
                    })
            });
            if !valid {
                return json!({"ok":false,"message":"A valid HTTP or HTTPS URL is required to open the browser."});
            }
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
                ("browser.open", "selector") => value
                    .as_str()
                    .is_some_and(|s| s.encode_utf16().count() <= 4096),
                ("browser.screenshot", "path") => value.as_str().is_some_and(|s| {
                    s.encode_utf16().count() <= 4096
                        && (crate::text::js_trim(s).is_empty()
                            || crate::text::js_trim(s)
                                .to_ascii_lowercase()
                                .ends_with(".png"))
                }),
                ("browser.type", "text" | "password") | ("browser.select", "value") => value
                    .as_str()
                    .is_some_and(|s| s.encode_utf16().count() <= 65536),
                ("browser.select" | "browser.type", "expected") => value
                    .as_str()
                    .is_some_and(|s| s.encode_utf16().count() <= 32768),
                ("browser.scroll", "x" | "y") => value
                    .as_f64()
                    .is_some_and(|n| n.is_finite() && n.abs() <= i32::MAX as f64),
                ("browser.wait", "durationMs") => {
                    crate::text::js_unsigned_integer(value).is_some_and(|n| (1..=5000).contains(&n))
                }
                ("browser.wait", "timeoutMs") => crate::text::js_unsigned_integer(value)
                    .is_some_and(|n| (1..=60000).contains(&n)),
                // TS types `browser.wait` selector as a plain string and
                // decides emptiness by JS truthiness at dispatch, so an
                // empty selector is admitted here and read as absent.
                ("browser.wait", "selector") => value
                    .as_str()
                    .is_some_and(|s| s.encode_utf16().count() <= 4096),
                ("browser.type" | "browser.select", "selector")
                | ("browser.navigate" | "browser.open", "url") => value.as_str().is_some_and(|s| {
                    !crate::text::js_trim(s).is_empty() && s.encode_utf16().count() <= 4096
                }),
                ("browser.snapshot", "maxElements") => {
                    crate::text::js_unsigned_integer(value).is_some_and(|n| (1..=30).contains(&n))
                }
                (_, "target" | "mode") => value.is_string(),
                (_, "headless" | "persistent") => value.is_boolean(),
                (_, "nodeId" | "node_id" | "deviceId") => value.is_string(),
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
                        executed_message(name),
                        PageAction::Interact(&operation, &ctx.cancellation),
                    )
                }
                "browser.select" | "browser.type" => {
                    let Some(fill) = field_operation(name, &input) else {
                        return invalid();
                    };
                    operation = fill;
                    (
                        executed_message(name),
                        PageAction::Interact(&operation, &ctx.cancellation),
                    )
                }
                "browser.network" => {
                    if super::preview_network::Query::parse(&input).is_none() {
                        return invalid();
                    }
                    (
                        executed_message(name),
                        PageAction::Network(&ctx.cancellation),
                    )
                }
                "browser.snapshot" => (String::from("Browser snapshot captured"), PageAction::Read),
                #[cfg(target_os = "linux")]
                "browser.screenshot" => (
                    String::from("Screenshot saved and displayed in chat"),
                    PageAction::Screenshot(ctx),
                ),
                "browser.open" if input.get("url").is_none() => (
                    String::from("Browser inspection captured"),
                    PageAction::Read,
                ),
                "browser.check" if input["selector"].is_string() => {
                    (String::from("Browser check"), PageAction::Read)
                }
                "browser.wait" => {
                    let action = match wait_plan(&input) {
                        Ok(WaitPlan::Delay(ms)) => PageAction::Delay(ms),
                        Ok(WaitPlan::WaitForSelector(ms)) => PageAction::WaitForSelector(ms),
                        Err(message) => return json!({"ok":false,"message":message}),
                    };
                    (executed_message(name), action)
                }
                "browser.navigate" | "browser.open" => {
                    let Some(url) = input["url"].as_str() else {
                        return invalid();
                    };
                    (
                        // Replaced below with `Navigated to {documentUrl}`.
                        String::new(),
                        PageAction::Navigate(crate::text::js_trim(url), &ctx.cancellation),
                    )
                }
                _ => return invalid(),
            };
            let read = async {
                if let PageAction::Navigate(raw, _) = action
                    && let Some(url) = super::preview_origin_relay::public_browser_url(raw)
                {
                    return runtime.public_page(ctx, &input, url).await.map(Some);
                }
                Ok(runtime
                    .agent_page(&ctx.user_id, &ctx.session_id, &input, action)
                    .await)
            };
            let result = tokio::select! {
                biased;
                () = ctx.cancellation.wait_cancelled() => return cancelled(),
                result = async {
                    match action {
                        PageAction::WaitForSelector(ms) => tokio::time::timeout(std::time::Duration::from_millis(ms), read).await,
                        _ => Ok(read.await),
                    }
                } => match result {
                    Ok(Ok(page)) => page,
                    Ok(Err(message)) => return json!({"ok":false,"message":message}),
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
                #[cfg(target_os = "linux")]
                if matches!(action, PageAction::Screenshot(..)) {
                    let path = data["result"]["path"].as_str().unwrap_or_default();
                    return json!({"ok":true,"message":screenshot_saved_message(path),"data":data});
                }
                let message = if name == "browser.navigate" {
                    navigated_message(&data, &input)
                } else if name == "browser.open" {
                    // TS `browser.open` with a URL returns the navigate
                    // result unless a truthy selector requests the
                    // inspection wording; without a URL it is a plain
                    // inspection (`browser-tools.ts:484-490`).
                    let fallback = if input["url"].is_string() {
                        navigated_message(&data, &input)
                    } else {
                        message.clone()
                    };
                    open_inspection_message(&input, &fallback)
                } else {
                    message
                };
                return json!({"ok":true,"message":message,"data":data});
            }
            #[cfg(target_os = "linux")]
            if matches!(action, PageAction::Screenshot(..)) {
                return json!({"ok":false,"message":"Could not save screenshot. Check preview sharing, privacy and the new PNG path inside the project."});
            }
            if matches!(action, PageAction::Interact(..)) {
                return json!({"ok":false,"message":"Preview action unavailable. Check sharing, privacy and the current target before retrying."});
            }
            if let PageAction::Navigate(target, _) = action {
                return navigation_failure(target);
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
) -> Option<RecordedFrame> {
    // Task images go through the TS `browser.screenshot` tool, which
    // captures full-page (`viewportOnly` unset); recording frames pass
    // `viewportOnly: true` in TS and capture the viewport only.
    let frame = recording::frame(runtime, ctx, true).await?;
    frame.current_for_task(ctx).then_some(frame)
}

#[cfg(target_os = "linux")]
impl RecordedFrame {
    pub(super) fn current_for_task(&self, ctx: &ToolExecutionContext) -> bool {
        self.origin.owner() == ctx.user_id.as_str()
            && self.origin.session_id() == ctx.session_id.as_str()
            && !ctx.cancellation.is_cancelled()
            && !self.screenshot.cancellation.is_cancelled()
            && !self.revoked.is_cancelled()
            && !self.closed.is_cancelled()
            && self.origin.is_current()
            && (1..=4 * 1024 * 1024).contains(&self.screenshot.bytes.len())
    }

    pub(super) async fn task_bytes(&self, ctx: &ToolExecutionContext) -> Option<Vec<u8>> {
        let current = self
            .screenshot
            .scope
            .pin(
                ctx.user_id.clone(),
                ctx.session_id.clone(),
                ctx.project_root.clone(),
            )
            .await
            .ok()?;
        (self.screenshot.root.matches(&current).ok()? && self.current_for_task(ctx))
            .then(|| self.screenshot.bytes.clone())
    }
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
    scope: super::preview_authority::LocalPreviewScope,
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
        full_page: bool,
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
            .map(crate::text::js_trim)
            .filter(|path| !path.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| format!(".jait/shots/browser-{}.png", uuid::Uuid::new_v4()));
        let relative = super::chat_tools::relative(&root.path, &requested).ok()?;
        if ctx.cancellation.is_cancelled() {
            return None;
        }
        // TS: the screenshot tool captures full-page (`fullPage:
        // !viewportOnly` with viewportOnly unset); recording frames pass
        // viewportOnly=true and capture the viewport only.
        let encoded = if full_page {
            browser.screenshot_full_page().await?
        } else {
            browser.screenshot().await?
        };
        let bytes = tokio::task::spawn_blocking(move || STANDARD.decode(encoded))
            .await
            .ok()?
            .ok()?;
        if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") || !root.matches(&pin().await.ok()?).ok()? {
            return None;
        }
        Some(Self {
            scope: scope.clone(),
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

/// TS trims the click target (JS semantics) and bounds its UTF-16 length
/// at 500 (`browser-tools.ts:869-870`) — byte length would wrongly reject
/// non-ASCII labels under the bound.
fn fast_click_target(input: &Value) -> Option<&str> {
    input
        .get("target")
        .and_then(Value::as_str)
        .map(crate::text::js_trim)
        .filter(|s| !s.is_empty() && s.encode_utf16().count() <= 500)
}

#[cfg(unix)]
impl BrowserTools {
    pub(crate) fn operation(&self) -> crate::security::consent_executor::BrowserOperation {
        use crate::security::consent_executor::ToolResult;
        let tools = self.clone();
        Arc::new(move |executor, name, input, ctx, caller| {
            let tools = tools.clone();
            Box::pin(async move {
                let routed = match managed_browser_input(name, std::borrow::Cow::Borrowed(input)) {
                    Ok(input) => input,
                    Err(message) => return Ok(ToolResult::message(false, message)),
                };
                let input = routed.as_ref();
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

    pub(crate) fn browser_action_reviewer(
        &self,
    ) -> crate::security::consent_executor::BrowserActionReviewer {
        let settings = self.clone();
        Arc::new(move |name, input, ctx| {
            let tools = settings.clone();
            Box::pin(async move {
                match name {
                    "browser.click" => tools.review_click(input, ctx).await,
                    "browser.eval" => tools.review_evaluation(input, ctx).await,
                    _ => None,
                }
            })
        })
    }

    async fn review_evaluation(
        &self,
        input: &Value,
        ctx: &ToolExecutionContext,
    ) -> Option<crate::security::consent_executor::ReviewedBrowserAction> {
        use crate::security::consent_executor::{ReviewedBrowserAction, ToolResult};
        let routed =
            managed_browser_input("browser.eval", std::borrow::Cow::Borrowed(input)).ok()?;
        let input = routed.as_ref();
        if !input
            .as_object()?
            .keys()
            .all(|key| matches!(key.as_str(), "expression" | "browserId" | "timeoutMs"))
        {
            return None;
        }
        let expression = input["expression"].as_str()?;
        if expression.trim().is_empty()
            || expression.encode_utf16().count() > 8192
            || expression.contains('\0')
        {
            return None;
        }
        let timeout = match input.get("timeoutMs") {
            None => 30_000,
            Some(value) => value.as_u64().filter(|v| (1..=300_000).contains(v))?,
        };
        let runtime = self.runtime.get().and_then(Weak::upgrade)?;
        let revoked = runtime.task_grant(ctx).await?;
        let review = runtime
            .agent_page(
                &ctx.user_id,
                &ctx.session_id,
                input,
                PageAction::Evaluate(
                    &json!({"kind":"reviewEvaluation"}),
                    &ctx.cancellation,
                    &revoked,
                ),
            )
            .await?;
        let target = json!({"browserId":review["browserId"].as_str()?});
        let document = &review["document"];
        let preview = json!({
            "url":document["url"].as_str()?, "expression":expression, "timeoutMs":timeout,
        })
        .as_object()?
        .clone();
        let operation = json!({"kind":"evaluate","document":document,"expression":expression,"timeoutMs":timeout});
        let grant = revoked.clone();
        Some(ReviewedBrowserAction {
            summary: "Evaluate JavaScript in the reviewed public page".into(),
            preview,
            navigates: true,
            revoked,
            effect: Arc::new(move |_, _, context, permit| {
                let (runtime, target, operation, grant) = (
                    runtime.clone(),
                    target.clone(),
                    operation.clone(),
                    grant.clone(),
                );
                Box::pin(async move {
                    let _permit = permit;
                    let data = runtime
                        .agent_page(
                            &context.user_id,
                            &context.session_id,
                            &target,
                            PageAction::Evaluate(&operation, &context.cancellation, &grant),
                        )
                        .await;
                    let Some(data) = data else {
                        return Ok(ToolResult::message(
                            false,
                            "Evaluation stopped. Check the current page, sharing and timeout before retrying.",
                        ));
                    };
                    let ok = data["result"]["ok"] == true;
                    Ok(ToolResult {
                        ok,
                        message: if ok {
                            "browser.eval executed"
                        } else {
                            "browser.eval failed"
                        }
                        .into(),
                        data: Some(data),
                    })
                })
            }),
        })
    }

    async fn review_click(
        &self,
        input: &Value,
        ctx: &ToolExecutionContext,
    ) -> Option<crate::security::consent_executor::ReviewedBrowserAction> {
        use crate::security::consent_executor::{ReviewedBrowserAction, ToolResult};
        let routed =
            managed_browser_input("browser.click", std::borrow::Cow::Borrowed(input)).ok()?;
        let input = routed.as_ref();
        let runtime = self.runtime.get().and_then(Weak::upgrade)?;
        let resolved;
        let selection = OnceLock::new();
        let input = if input.get("target").is_some() {
            if input.get("selector").is_some() || input.get("expected").is_some() {
                return None;
            }
            let target = fast_click_target(input)?;
            let snapshot = runtime
                .agent_page(
                    &ctx.user_id,
                    &ctx.session_id,
                    input,
                    PageAction::FastClickSnapshot(target, &ctx.cancellation, &selection),
                )
                .await?;
            let prepared = super::browser_fast_click::prepare(&snapshot, target).ok()?;
            let request = super::browser_fast_click::request(&prepared, target);
            let selected = super::browser_fast_click::confirm(
                &prepared,
                selection.get()?,
                super::chat_tools::run_decision(
                    self.database.clone(),
                    ctx.user_id.clone(),
                    request,
                    None,
                ),
            )
            .await?;
            let mut object = input.as_object()?.clone();
            object.remove("target");
            object.insert("browserId".into(), json!(snapshot["browserId"].as_str()?));
            object.insert("selector".into(), json!(selected.selector));
            object.insert("expected".into(), json!(selected.guard.to_string()));
            resolved = Value::Object(object);
            &resolved
        } else {
            input
        };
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
        // Taking control during the model choice invalidates the selection,
        // even if the same page is shared again before review completes.
        if selection.get().is_some_and(|grant| grant.is_cancelled()) {
            return None;
        }
        let review = &captured["review"];
        let selector = review["selector"]
            .as_str()
            .filter(|s| !s.is_empty() && s.encode_utf16().count() <= 4096)?;
        let button = review["label"]
            .as_str()
            .filter(|s| !s.is_empty() && s.encode_utf16().count() <= 800)?;
        let page = url::Url::parse(review["documentUrl"].as_str()?).ok()?;
        let destination = url::Url::parse(review["destination"].as_str()?).ok()?;
        if !matches!(page.scheme(), "http" | "https")
            || !matches!(destination.scheme(), "http" | "https")
            || !destination.username().is_empty()
            || destination.password().is_some()
        {
            return None;
        }
        let kind = review["kind"].as_str()?;
        let is_download = kind == "link" && review["download"].as_bool() == Some(true);
        let summary = match kind {
            "submit" => "Submit the reviewed form",
            "link" if is_download => "Download from the reviewed link",
            "link" => "Open the reviewed link",
            "control" => "Click the reviewed control",
            _ => return None,
        };
        let mut preview = json!({
            "action": button,
            "destination": destination.as_str(),
            "method": review["method"],
            "fields": review["fields"],
        })
        .as_object()?
        .clone();
        if is_download {
            preview.insert("download".into(), json!(true));
        }
        let target = json!({"browserId":captured["browserId"].as_str()?,"selector":selector});
        let click = json!({"kind":"click","review":review,"ticket":operation["ticket"]});
        let token = revoked.clone();
        Some(ReviewedBrowserAction {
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
            "expected" => 8192,
            _ => return false,
        };
        value.as_str().is_some_and(|s| {
            !crate::text::js_trim(s).is_empty() && s.encode_utf16().count() <= limit
        })
    }) || !args.contains_key("selector")
    {
        return None;
    }
    let expected = match input.get("expected") {
        Some(value) => field_identity(value.as_str()?)?,
        None => Value::Null,
    };
    Some(
        json!({"kind":"reviewClick","ticket":uuid::Uuid::new_v4().to_string(),"selector":input["selector"],"expected":expected}),
    )
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn fast_click_target_bounds_utf16_units_not_bytes() {
        // 300 two-byte chars = 300 UTF-16 units (600 bytes): TS passes the
        // 500 bound, the old byte check rejected it.
        let target = "é".repeat(300);
        assert_eq!(
            fast_click_target(&json!({"target": target})).map(str::len),
            Some(600)
        );
        // 250 astral chars = 500 UTF-16 units: exactly at the bound.
        let target = "🙂".repeat(250);
        assert!(fast_click_target(&json!({"target": target})).is_some());
        // 251 astral chars = 502 units: over the bound.
        let target = "🙂".repeat(251);
        assert!(fast_click_target(&json!({"target": target})).is_none());
        assert!(fast_click_target(&json!({"target": "  "})).is_none());
        assert!(fast_click_target(&json!({"target": 42})).is_none());
        assert_eq!(
            fast_click_target(&json!({"target": "  Save  "})).unwrap(),
            "Save"
        );
    }

    #[test]
    fn managed_route_preserves_tool_targets_and_refuses_other_hosts() {
        let route = |name, args| {
            managed_browser_input(name, std::borrow::Cow::Owned(args))
                .map(std::borrow::Cow::into_owned)
        };
        for (name, target) in [
            ("browser.profiles", "teams"),
            ("browser.profiles", "agents"),
            ("preview.open", "3000"),
            ("browser.click", "Save draft"),
        ] {
            for alias in ["gateway", " local ", "THIS"] {
                let args = json!({"target":target,"nodeId":alias,"mode":"managed"});
                assert_eq!(route(name, args).unwrap(), json!({"target":target}));
            }
        }
        assert_eq!(
            route("browser.task", json!({"nodeId":"gateway","task":"read"})).unwrap(),
            json!({"task":"read"})
        );
        for name in [
            "browser.open",
            "browser.click",
            "browser.task",
            "browser.handoff",
            "preview.open",
        ] {
            let args = json!({"nodeId":"paired-desktop"});
            let expected = crate::tools::remote_executor::resolve_call_node_target(name, &args);
            let error = expected["error"]
                .as_str()
                .expect("tool must remain gateway-local");
            assert_eq!(route(name, args).unwrap_err(), error);
        }
        for args in [
            json!({"target":"standalone"}),
            json!({"nodeId":"gateway", "mode":"remote"}),
            json!({"nodeId":"local", "deviceId":"pc"}),
            json!({"target":"managed", "mode":"remote"}),
            json!({"mode":null}),
            json!({"nodeId":false}),
            json!({"persistent":true}),
        ] {
            assert!(route("browser.open", args.clone()).is_err(), "{args}");
        }
    }

    #[test]
    fn click_arguments_cannot_supply_a_review_or_reuse_a_ticket() {
        let selector = json!({"selector":"#save","expected":identity().to_string()});
        let resolved = click_operation(&selector).unwrap();
        assert_eq!(resolved["expected"], identity());
        assert_ne!(
            click_operation(&selector).unwrap()["ticket"],
            resolved["ticket"]
        );
        assert!(click_operation(&json!({"target":"Save draft"})).is_none());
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

    #[test]
    fn click_operation_uses_js_trim_at_bom_and_nel() {
        // JS trim removes a BOM-only selector but keeps a NEL-only one;
        // Rust `str::trim` did the reverse.
        assert!(click_operation(&json!({"selector":"\u{feff}"})).is_none());
        assert!(click_operation(&json!({"selector":"\u{85}"})).is_some());
    }

    #[test]
    fn unsigned_integer_params_accept_integral_floats_like_zod_int() {
        // TS zod `.int()` uses `Number.isInteger`: `10.0` passes, `10.5`,
        // negatives, and non-numbers fail. `Value::as_u64` alone rejected
        // every float lexeme, so LLM args like `"durationMs": 5000.0`
        // failed validation in Rust while TS accepted them.
        assert_eq!(crate::text::js_unsigned_integer(&json!(10)), Some(10));
        assert_eq!(crate::text::js_unsigned_integer(&json!(10.0)), Some(10));
        assert_eq!(crate::text::js_unsigned_integer(&json!(5000.0)), Some(5000));
        assert_eq!(crate::text::js_unsigned_integer(&json!(10.5)), None);
        assert_eq!(crate::text::js_unsigned_integer(&json!(-1)), None);
        assert_eq!(crate::text::js_unsigned_integer(&json!(-1.0)), None);
        assert_eq!(crate::text::js_unsigned_integer(&json!("10")), None);
        assert_eq!(crate::text::js_unsigned_integer(&json!(true)), None);
        assert_eq!(crate::text::js_unsigned_integer(&Value::Null), None);
    }

    #[test]
    fn wait_plan_uses_js_truthiness_for_empty_selector() {
        // TS: `durationMs` with an empty-string selector still delays
        // (`""` is falsy); a whitespace selector is truthy and conflicts.
        assert_eq!(
            wait_plan(&json!({"durationMs": 250, "selector": ""})),
            Ok(WaitPlan::Delay(250))
        );
        assert_eq!(
            wait_plan(&json!({"durationMs": 250})),
            Ok(WaitPlan::Delay(250))
        );
        // Both branches present (whitespace selector is JS-truthy) and
        // neither present carry the exact errors TS throws.
        assert_eq!(
            wait_plan(&json!({"durationMs": 250, "selector": " "})),
            Err("Choose a selector or a duration.")
        );
        assert_eq!(
            wait_plan(&json!({"durationMs": 250, "selector": "#x"})),
            Err("Choose a selector or a duration.")
        );
        assert_eq!(
            wait_plan(&json!({"selector": "#x"})),
            Ok(WaitPlan::WaitForSelector(10000))
        );
        assert_eq!(
            wait_plan(&json!({"selector": "#x", "timeoutMs": 20000.0})),
            Ok(WaitPlan::WaitForSelector(20000))
        );
        assert_eq!(
            wait_plan(&json!({"selector": ""})),
            Err("A selector or duration is required.")
        );
        assert_eq!(
            wait_plan(&json!({})),
            Err("A selector or duration is required.")
        );
    }

    #[test]
    fn open_inspection_message_matches_ts_selector_wording() {
        assert_eq!(
            open_inspection_message(&json!({"selector": "#save"}), "Browser inspection captured"),
            "Browser inspection captured for #save"
        );
        // Whitespace-only is truthy in JS and interpolates verbatim.
        assert_eq!(
            open_inspection_message(&json!({"selector": " "}), "fallback"),
            "Browser inspection captured for  "
        );
        assert_eq!(
            open_inspection_message(&json!({"selector": ""}), "fallback"),
            "fallback"
        );
        assert_eq!(open_inspection_message(&json!({}), "fallback"), "fallback");
        assert_eq!(
            open_inspection_message(&json!({"selector": 5}), "fallback"),
            "fallback"
        );
    }

    #[test]
    fn screenshot_saved_message_matches_ts_wording() {
        assert_eq!(
            screenshot_saved_message("/proj/.jait/shots/browser-1.png"),
            "Screenshot saved to /proj/.jait/shots/browser-1.png and displayed in chat. Do not call image.view or display this screenshot again."
        );
    }

    #[test]
    fn preview_action_messages_match_ts_wording() {
        assert_eq!(
            executed_message("browser.scroll"),
            "browser.scroll executed"
        );
        assert_eq!(executed_message("browser.type"), "browser.type executed");
        assert_eq!(
            executed_message("browser.select"),
            "browser.select executed"
        );
        assert_eq!(executed_message("browser.wait"), "browser.wait executed");
        // The post-navigation URL wins over the requested target
        // (redirects), matching TS `Navigated to ${snapshot.url}`.
        assert_eq!(
            navigated_message(
                &json!({"documentUrl": "https://app.example/final"}),
                &json!({"url": "https://app.example/start"})
            ),
            "Navigated to https://app.example/final"
        );
        assert_eq!(
            navigated_message(&json!({}), &json!({"url": "https://app.example/start"})),
            "Navigated to https://app.example/start"
        );
        assert_eq!(navigated_message(&json!({}), &json!({})), "Navigated to ");
    }

    #[tokio::test]
    async fn open_gate_uses_js_trim_for_session_and_url() {
        use crate::db::worker::DatabaseWorker;
        use crate::security::consent_executor::{ExecutionOrigin, RuntimeMode};
        let db = rusqlite::Connection::open_in_memory().unwrap();
        let profiles = BrowserProfiles::new(std::path::Path::new("."));
        let tools = BrowserTools::new(
            profiles,
            DatabaseWorker::new(db, std::num::NonZeroU16::MIN).unwrap(),
        );
        let mut ctx = ToolExecutionContext {
            user_id: "owner".into(),
            session_id: "\u{feff}".into(),
            action_id: "open".into(),
            project_root: ".".into(),
            origin: ExecutionOrigin::Agent,
            runtime_mode: RuntimeMode::Guarded,
            cancellation: Default::default(),
            on_output: None,
            on_nested_event: None,
        };
        let session_required =
            json!({"ok":false,"message":"A valid chat session is required to open a browser."});
        let preview_required = json!({"ok":false,"message":"A shared, non-secret preview is required for this session."});
        // A BOM-only session id trims to empty under JS semantics.
        assert_eq!(
            tools.execute("browser.open", json!({}), &ctx).await,
            session_required
        );
        // A NEL-only session id does not trim under JS semantics and proceeds
        // to the unattached surface lookup.
        ctx.session_id = "\u{85}".into();
        assert_eq!(
            tools.execute("browser.open", json!({}), &ctx).await,
            preview_required
        );
        // A BOM-prefixed URL trims to a valid http(s) URL under JS semantics.
        ctx.session_id = "chat".into();
        assert_eq!(
            tools
                .execute(
                    "browser.navigate",
                    json!({"url":"\u{feff}https://example.test/"}),
                    &ctx,
                )
                .await,
            preview_required
        );
    }

    fn identity() -> Value {
        json!({
            "documentUrl": "http://localhost:3000/settings",
            "documentTimeOrigin": 1777777777777.25_f64,
            "tagName": "input", "name": "Label", "text": "", "inputType": "text"
        })
    }

    #[cfg(unix)]
    #[test]
    fn browser_navigation_failure_distinguishes_external_and_local_targets() {
        let external = navigation_failure("https://example.test/private?key=hidden");
        assert_eq!(external["ok"], false);
        assert!(external["message"].as_str().unwrap().contains("web.fetch"));
        assert!(!external.to_string().contains("hidden"));
        for url in ["http://localhost:3000", "http://127.0.0.1", "http://[::1]"] {
            let local = navigation_failure(url);
            assert_eq!(local["ok"], false);
            assert!(local["message"].as_str().unwrap().contains("Share a ready"));
        }
    }

    #[tokio::test]
    async fn first_browser_open_checks_session_and_url_before_surface_lookup() {
        use crate::db::worker::DatabaseWorker;
        use crate::security::consent_executor::{ExecutionOrigin, RuntimeMode};
        let db = rusqlite::Connection::open_in_memory().unwrap();
        let profiles = BrowserProfiles::new(std::path::Path::new("."));
        let tools = BrowserTools::new(
            profiles,
            DatabaseWorker::new(db, std::num::NonZeroU16::MIN).unwrap(),
        );
        let mut ctx = ToolExecutionContext {
            user_id: "owner".into(),
            session_id: "  ".into(),
            action_id: "open".into(),
            project_root: ".".into(),
            origin: ExecutionOrigin::Agent,
            runtime_mode: RuntimeMode::Guarded,
            cancellation: Default::default(),
            on_output: None,
            on_nested_event: None,
        };
        assert_eq!(
            tools.execute("browser.open", json!({}), &ctx).await,
            json!({"ok":false,"message":"A valid chat session is required to open a browser."})
        );
        ctx.session_id = "new-chat".into();
        let invalid = json!({"ok":false,"message":"A valid HTTP or HTTPS URL is required to open the browser."});
        for name in ["browser.open", "browser.navigate"] {
            for url in [
                Value::Null,
                json!(""),
                json!("/relative"),
                json!("about:blank"),
                json!("https://name@example.test/"),
            ] {
                assert_eq!(tools.execute(name, json!({"url":url}), &ctx).await, invalid);
            }
        }
        assert_eq!(
            tools.execute("browser.navigate", json!({}), &ctx).await,
            invalid
        );
        for input in [json!({}), json!({"url":"https://example.test/"})] {
            let result = tools.execute("browser.open", input, &ctx).await;
            assert_eq!(result["ok"], false);
            assert_ne!(result, invalid);
        }
        ctx.cancellation.cancel();
        assert_eq!(
            tools.execute("browser.open", json!({}), &ctx).await,
            json!({"ok":false,"message":"Cancelled"})
        );
    }

    #[test]
    fn password_entry_requires_a_distinct_write_only_argument() {
        let definitions = definitions();
        let schema =
            |name: &str| &definitions.iter().find(|def| def["name"] == name).unwrap()["parameters"];
        let typing = schema("browser.type");
        assert_eq!(typing["required"], json!(["selector"]));
        assert_eq!(typing["properties"]["password"]["writeOnly"], true);
        assert!(
            schema("browser.select")["properties"]
                .get("password")
                .is_none()
        );
        let password = json!({"selector":"#login","password":" fixture value "});
        let operation = field_operation("browser.type", &password).unwrap();
        assert_eq!(operation["kind"], "fill");
        assert_eq!(operation["password"], true);
        assert_eq!(operation["value"], " fixture value ");
        assert!(field_operation("browser.select", &password).is_none());
        let text = json!({"selector":"#search","text":""});
        assert_eq!(
            field_operation("browser.type", &text).unwrap()["password"],
            false
        );
        for invalid in [
            json!({"selector":"#login","password":"secret","text":"visible"}),
            json!({"selector":"#login","password":true}),
            json!({"selector":"#login","password":""}),
            json!({"password":"secret"}),
            json!({"selector":"#login"}),
        ] {
            assert!(field_operation("browser.type", &invalid).is_none());
        }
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
