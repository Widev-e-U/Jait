//! Owner-scoped tools from a reviewed startup manual.
use super::super::MAX_URL_BYTES;
use super::{ListingOutcome, Selector, local_target, owner_header_key};
use crate::{
    execution::process_runner::ProcessCancellation,
    routes::auth::AuthState,
    runtime::utcp::discovery::{
        Discovery, Review, Target, tool_definition, vault::redact_response,
    },
    security::consent_executor::{ExecutionOrigin, ToolExecutionContext},
};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
};

#[derive(PartialEq, Eq)]
enum Revocation {
    ManualChanged,
    ReviewRequired,
}

pub(crate) struct ActiveManual {
    selector: Selector,
    dir: PathBuf,
    target: Target,
    discovery_url: url::Url,
    snapshot: Value,
    vault: Option<AuthState>,
    revoked: OnceLock<Revocation>,
    running: tokio::sync::Mutex<()>,
}

impl ActiveManual {
    pub(super) fn activate(
        dir: &Path,
        selector: Selector,
        target: Target,
        discovery_url: url::Url,
        snapshot: &Value,
        descriptors: &[Value],
        vault: Option<(&AuthState, &str)>,
    ) -> Option<ListingOutcome> {
        if descriptors.is_empty() {
            return None;
        }
        let manual = Arc::new(Self {
            selector,
            dir: dir.to_owned(),
            target,
            discovery_url,
            snapshot: snapshot.clone(),
            vault: vault.map(|(auth, _)| auth.clone()),
            revoked: OnceLock::new(),
            running: tokio::sync::Mutex::new(()),
        });
        let tools = descriptors
            .iter()
            .map(|descriptor| {
                ActiveTool::new(&manual, descriptor, vault.map(|(_, key)| key)).map(Arc::new)
            })
            .collect::<Option<Vec<_>>>()?;
        Some(ListingOutcome::Active { manual, tools })
    }

    pub(in crate::runtime) fn owner(&self) -> &str {
        &self.selector.owner_id
    }

    pub(in crate::runtime) fn is_revoked(&self) -> bool {
        self.revoked.get().is_some()
    }

    pub(in crate::runtime) fn review_required(&self) -> bool {
        self.revoked.get() == Some(&Revocation::ReviewRequired)
    }

    pub(in crate::runtime) fn current(&self) -> bool {
        if self.is_revoked() {
            return false;
        }
        let current = super::read(&self.dir)
            .ok()
            .flatten()
            .is_some_and(|doc| self.selector.select(&doc) == Some(&self.snapshot));
        if !current {
            let _ = self.revoked.set(Revocation::ManualChanged);
        }
        current && !self.is_revoked()
    }

    async fn reload_current(self: &Arc<Self>, stop: &ProcessCancellation) -> bool {
        let manual = self.clone();
        tokio::select! {
            biased;
            _ = stop.wait_cancelled() => false,
            current = tokio::task::spawn_blocking(move || manual.current()) => current.unwrap_or(false),
        }
    }
}

struct QueryParameter {
    name: String,
    required: bool,
}

pub(crate) struct ActiveTool {
    pub(in crate::runtime) manual: Arc<ActiveManual>,
    endpoint: url::Url,
    query_parameter: Option<QueryParameter>,
    pub(in crate::runtime) definition: Value,
}

impl ActiveTool {
    fn new(
        manual: &Arc<ActiveManual>,
        descriptor: &Value,
        vault_key: Option<&str>,
    ) -> Option<Self> {
        let raw = descriptor["tool_call_template"]["url"].as_str()?;
        // Preserve the approved origin and the exact socket for local selections.
        let endpoint = url::Url::parse(raw).ok()?;
        if endpoint.origin() != manual.discovery_url.origin()
            || endpoint == manual.discovery_url
            || matches!(manual.target, Target::Local(socket) if local_target(raw) != Some(socket))
        {
            return None;
        }
        let definition = tool_definition(&manual.snapshot, descriptor)?;
        let name = definition["name"].as_str()?;
        let parameters = &definition["parameters"];
        if name.len() > 256
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
        {
            return None;
        }
        let properties = parameters["properties"].as_object()?;
        let required = parameters["required"].as_array()?.as_slice();
        let query_parameter = match (properties.len(), required) {
            (0, []) if parameters == &json!({"type":"object","properties":{},"required":[]}) => {
                None
            }
            // The public OpenAPI converter supplies the reviewed query schema.
            (1, required) if matches!(manual.target, Target::Public) => {
                let (name, property) = properties.iter().next()?;
                if property["type"] != "string" {
                    return None;
                }
                let required = match required {
                    [] => false,
                    [field] if field.as_str() == Some(name.as_str()) => true,
                    _ => return None,
                };
                Some(QueryParameter {
                    name: name.clone(),
                    required,
                })
            }
            _ => return None,
        };
        if let Some(key) = vault_key {
            let mut redacted = definition.clone();
            if !redact_response(&mut redacted, key) || redacted != definition {
                return None;
            }
        }
        Some(Self {
            manual: manual.clone(),
            endpoint,
            query_parameter,
            definition,
        })
    }

    pub(in crate::runtime) fn name(&self) -> &str {
        self.definition["name"]
            .as_str()
            .expect("validated tool name")
    }

    pub(in crate::runtime) fn allows(&self, context: &ToolExecutionContext) -> bool {
        self.manual.owner() == context.user_id
            && matches!(
                context.origin,
                ExecutionOrigin::User | ExecutionOrigin::Agent
            )
            && !context.session_id.starts_with("channel:")
    }

    fn request_url(&self, args: &Value) -> Option<url::Url> {
        let args = args.as_object()?;
        match &self.query_parameter {
            None if args.is_empty() => Some(self.endpoint.clone()),
            Some(parameter) if !parameter.required && args.is_empty() => {
                Some(self.endpoint.clone())
            }
            Some(parameter) if args.len() == 1 => {
                let value = args.get(&parameter.name)?.as_str()?;
                if value.len() > MAX_URL_BYTES {
                    return None;
                }
                let mut endpoint = self.endpoint.clone();
                endpoint
                    .query_pairs_mut()
                    .append_pair(&parameter.name, value);
                (endpoint.as_str().len() <= MAX_URL_BYTES).then_some(endpoint)
            }
            _ => None,
        }
    }

    pub(in crate::runtime) async fn execute(
        &self,
        args: Value,
        context: &ToolExecutionContext,
    ) -> Value {
        let failure = |message: &str| json!({"ok":false,"message":message});
        if !self.allows(context) {
            return failure("This UTCP tool requires the owner's local session");
        }
        let Some(endpoint) = self.request_url(&args) else {
            return failure(match &self.query_parameter {
                Some(parameter) if parameter.required => {
                    "This UTCP tool requires its declared query string"
                }
                Some(_) => "This UTCP tool accepts only its declared optional query string",
                None => "This UTCP tool requires the owner's local session and empty input",
            });
        };
        let manual = &self.manual;
        let Ok(_running) = manual.running.try_lock() else {
            return failure("The UTCP tool is already running");
        };
        let stop = &context.cancellation;
        if !manual.reload_current(stop).await {
            return failure("The UTCP manual is unavailable");
        }
        let api_key = if let Some(auth) = &manual.vault {
            let credential = tokio::select! {
                biased;
                _ = stop.wait_cancelled() => return failure("The UTCP call was cancelled"),
                key = owner_header_key(auth, &manual.snapshot, manual.owner()) => key,
            };
            if !manual.reload_current(stop).await {
                return failure("The UTCP manual is unavailable");
            }
            if credential.is_none() {
                return failure("UTCP credential unavailable");
            }
            credential
        } else {
            None
        };
        let discovery = match manual.target {
            Target::Local(socket) => Discovery::for_local_selection(&manual.snapshot, socket),
            Target::Public => Discovery::for_public_selection(&manual.snapshot),
        };
        let Some(mut discovery) = discovery else {
            return failure("The UTCP manual is unavailable");
        };
        let connection = tokio::select! {
            biased;
            _ = stop.wait_cancelled() => return failure("The UTCP call was cancelled"),
            connection = manual.target.connect(&manual.discovery_url) => connection,
        };
        let Some(connection) = connection else {
            return failure("UTCP discovery failed");
        };
        if matches!(manual.target, Target::Public) && !manual.reload_current(stop).await {
            return failure("The UTCP manual is unavailable");
        }
        let review = discovery
            .tools(
                manual.owner(),
                &connection,
                api_key.as_deref(),
                stop.wait_cancelled(),
            )
            .await;
        if !manual.reload_current(stop).await {
            return failure("The UTCP manual changed while connecting or the call was cancelled");
        }
        match review {
            Ok(_) => {}
            Err(Review::NeedsReview) => {
                let _ = manual.revoked.set(Revocation::ReviewRequired);
                return json!({"ok":false,
                    "message":"UTCP tool definitions changed; review the manual again before use",
                    "data":{"reviewRequired":true,"manualId":manual.selector.id}});
            }
            Err(_) => return failure("UTCP discovery failed"),
        }
        let body = tokio::select! {
            biased;
            _ = stop.wait_cancelled() => return failure("The UTCP call was cancelled"),
            response = discovery.get(&connection, endpoint, api_key.as_deref()) => response,
        };
        let Some(mut value) = body
            .as_deref()
            .and_then(|bytes| serde_json::from_slice::<Value>(bytes).ok())
        else {
            return failure("The UTCP tool did not return a valid JSON response");
        };
        if let Some(key) = api_key.as_deref()
            && !redact_response(&mut value, key)
        {
            return failure("The UTCP tool response could not be safely redacted");
        }
        let text = match &value {
            Value::String(text) => text.clone(),
            _ => value.to_string(),
        };
        let mut units = 0;
        let end = text.char_indices().find_map(|(index, ch)| {
            units += ch.len_utf16();
            (units > 30_000).then_some(index)
        });
        let message = match end {
            Some(end) => format!("{}\n[truncated]", &text[..end]),
            None if text.is_empty() => "UTCP tool completed".into(),
            None => text,
        };
        json!({"ok":true,"message":message,"data":value})
    }
}
