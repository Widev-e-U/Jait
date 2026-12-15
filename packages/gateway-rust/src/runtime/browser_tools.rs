//! Chat access to the owner's profile store and explicitly shared previews.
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
    Navigate(
        &'a str,
        &'a crate::execution::process_runner::ProcessCancellation,
    ),
    Delay(u64),
    WaitForSelector(u64),
}

#[derive(Clone)]
pub(crate) struct BrowserTools {
    pub profiles: BrowserProfiles,
    #[cfg(unix)]
    runtime: Arc<OnceLock<Weak<super::preview_mount::PreviewRuntime>>>,
}

pub(crate) fn definitions() -> Vec<Value> {
    let profiles = crate::routes::browser_profiles::tool_definition();
    #[cfg(not(unix))]
    return vec![profiles];
    #[cfg(unix)]
    vec![
        profiles,
        json!({"name":"browser.navigate","category":"browser","tier":"standard","source":"builtin",
            "description":"Navigate the shared preview within its approved local origin and read the resulting page.",
            "parameters":{"type":"object","additionalProperties":false,"required":["url"],"properties":{"browserId":{"type":"string"},"url":{"type":"string","maxLength":4096}}}}),
        json!({"name":"browser.snapshot","category":"browser","tier":"standard","source":"builtin",
            "description":"Read a text snapshot of the managed preview shared with this chat.",
            "parameters":{"type":"object","additionalProperties":false,"properties":{"browserId":{"type":"string"},"maxElements":{"type":"integer","minimum":1,"maximum":30}}}}),
        json!({"name":"browser.wait","category":"browser","tier":"standard","source":"builtin",
            "description":"Wait for a visible CSS selector or a short delay in the shared preview, then return a snapshot.",
            "parameters":{"type":"object","additionalProperties":false,"properties":{
                "browserId":{"type":"string"},"selector":{"type":"string","maxLength":4096},
                "timeoutMs":{"type":"integer","minimum":1,"maximum":60000,"default":10000},
                "durationMs":{"type":"integer","minimum":1,"maximum":5000}}}}),
        json!({"name":"browser.inspect","category":"browser","tier":"standard","source":"builtin",
            "description":"Inspect the shared preview and optionally diagnose a selector.",
            "parameters":{"type":"object","additionalProperties":false,"properties":{"browserId":{"type":"string"},"selector":{"type":"string"}}}}),
    ]
}

impl BrowserTools {
    pub fn new(profiles: BrowserProfiles) -> Self {
        Self {
            profiles,
            #[cfg(unix)]
            runtime: Default::default(),
        }
    }

    #[cfg(unix)]
    pub fn attach(&self, runtime: &Arc<super::preview_mount::PreviewRuntime>) {
        self.runtime
            .set(Arc::downgrade(runtime))
            .expect("preview runtime is attached once");
    }

    pub async fn execute(&self, name: &str, input: Value, ctx: &ToolExecutionContext) -> Value {
        let cancelled = || json!({"ok":false,"message":"Cancelled"});
        if ctx.cancellation.is_cancelled() {
            return cancelled();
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
        if let Some(runtime) = self.runtime.get().and_then(Weak::upgrade) {
            let Some(args) = input.as_object() else {
                return json!({"ok":false,"message":"Invalid browser arguments"});
            };
            let valid = args.iter().all(|(key, value)| match (name, key.as_str()) {
                (_, "browserId") => value.is_string(),
                ("browser.inspect", "selector") => value.as_str().is_some_and(|s| s.len() <= 4096),
                ("browser.wait", "durationMs") => {
                    value.as_u64().is_some_and(|n| (1..=5000).contains(&n))
                }
                ("browser.wait", "timeoutMs") => {
                    value.as_u64().is_some_and(|n| (1..=60000).contains(&n))
                }
                ("browser.wait", "selector") | ("browser.navigate", "url") => value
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
            let (message, action) = match name {
                "browser.snapshot" => ("Browser snapshot captured", PageAction::Read),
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
                "browser.navigate" => {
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
                return json!({"ok":true,"message":message,"data":data});
            }
            if matches!(action, PageAction::Navigate(..)) {
                return json!({"ok":false,"message":"Cannot navigate this preview. Check sharing, privacy and the approved local origin before retrying."});
            }
        }
        json!({"ok":false,"message":"A shared, non-secret preview is required for this session."})
    }
}
