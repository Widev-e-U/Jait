//! Consent-controlled private file updates for gateway-local Linux sessions.
//! The model supplies a label and a destination. Only the authenticated
//! secret-input response can supply the value.
mod edit;
use super::external_mcp::Hub;
use crate::{
    routes::auth::AuthState,
    security::consent_executor::{ExecutionOrigin, ToolExecutionContext},
    services::{
        input_requests::{SecretInput, SecretInputService, valid_file_secret},
        user_secrets::UserSecretService,
        users::UserService,
    },
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    sync::{Arc, LazyLock},
};
use tokio::sync::Semaphore;

pub(super) const NAME: &str = "file.write_secret";
const TYPE: &str = "api-key";

pub(super) fn definition() -> Value {
    json!({
        "name":NAME,
        "description":"Ask the user privately for an API key or approval to use a saved key. Write to a new project file, a JSON string field, a unique marker, or an existing HTTPS MCP server header. Never ask for the key in chat or read its destination back.",
        "tier":"standard","category":"filesystem","source":"builtin","risk":"high","defaultConsentLevel":"dangerous",
        "parameters":{"type":"object","required":["vaultKey"],"additionalProperties":false,"properties":{
            "vaultKey":{"type":"string","description":"Non-secret label for the key."},
            "path":{"type":"string","description":"Local project destination in an existing directory."},
            "jsonPointer":{"type":"string","description":"JSON string field such as /headers/x-api-key."},
            "marker":{"type":"string","description":"Unique non-secret placeholder."},
            "mcpServerId":{"type":"string","description":"Existing HTTPS MCP server ID."},
            "mcpHeader":{"type":"string","description":"HTTP header name."}
        }},
        "discovery":{"aliases":["vault","save API key to file","secure secret input","configure MCP API key","authenticate MCP server"]}
    })
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Input {
    vault_key: String,
    path: Option<String>,
    json_pointer: Option<String>,
    marker: Option<String>,
    mcp_server_id: Option<String>,
    mcp_header: Option<String>,
}

impl Input {
    fn parse(value: Value) -> Option<Self> {
        static UNSAFE: LazyLock<regex::Regex> =
            LazyLock::new(|| regex::Regex::new(r"\p{C}").unwrap());
        for v in value.as_object()?.values() {
            let text = v.as_str()?;
            if text.is_empty()
                || text.encode_utf16().take(513).count() > 512
                || UNSAFE.is_match(text)
            {
                return None;
            }
        }
        let input: Self = serde_json::from_value(value).ok()?;
        if crate::text::js_trim(&input.vault_key) != input.vault_key {
            return None;
        }
        if let Some(pointer) = &input.json_pointer
            && (!pointer.starts_with('/')
                || input.marker.is_some()
                || pointer
                    .split('~')
                    .skip(1)
                    .any(|s| !s.starts_with(['0', '1'])))
        {
            return None;
        }
        match (&input.path, &input.mcp_server_id, &input.mcp_header) {
            (Some(_), None, None) => Some(input),
            (None, Some(_), Some(_)) if input.json_pointer.is_none() && input.marker.is_none() => {
                Some(input)
            }
            _ => None,
        }
    }
}

#[derive(Clone)]
pub(crate) struct SecretFiles {
    auth: AuthState,
    default_root: PathBuf,
    prompts: SecretInputService,
    vault: UserSecretService,
    hub: Hub,
    slots: Arc<Semaphore>,
}

// A dropped registry call must not leave a usable private prompt behind.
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

fn failed() -> Value {
    // A JSON or I/O error can contain the file contents.
    json!({"ok":false,"message":"The private write failed. Check the destination, field or marker and whether the file changed during approval."})
}

impl SecretFiles {
    pub fn new(
        auth: AuthState,
        default_root: PathBuf,
        prompts: SecretInputService,
        vault: UserSecretService,
        hub: Hub,
    ) -> Self {
        Self {
            auth,
            default_root,
            prompts,
            vault,
            hub,
            slots: Arc::new(Semaphore::new(8)),
        }
    }

    async fn authorized(&self, ctx: &ToolExecutionContext, mcp: bool) -> bool {
        if ctx.cancellation.is_cancelled()
            || !matches!(ctx.origin, ExecutionOrigin::Agent | ExecutionOrigin::User)
            || ctx.session_id.starts_with("channel:")
            || !ctx.project_root.is_absolute()
        {
            return false;
        }
        let owner = ctx.user_id.clone();
        let allowed = self
            .auth
            .with_database(move |db| {
                let users = UserService::new(db);
                if users.find_by_id(&owner)?.is_none() || (mcp && !users.is_owner(&owner)?) {
                    return Ok(false);
                }
                let disabled = users
                    .get_settings(&owner)?
                    .disabled_tools
                    .into_iter()
                    .collect();
                Ok(!crate::tools::tool_names::is_tool_disabled(NAME, &disabled))
            })
            .await
            .unwrap_or(false);
        allowed
            && super::chat_tools::session_effect_authority(
                self.auth.clone(),
                self.default_root.clone(),
            )(ctx)
            .await
            .is_ok()
    }

    pub async fn execute(&self, raw: Value, ctx: &ToolExecutionContext) -> Value {
        let Some(input) = Input::parse(raw) else {
            return json!({"ok":false,"message":"Specify a vault key name and one supported file destination."});
        };
        let Ok(_slot) = self.slots.try_acquire() else {
            return failed();
        };
        let mcp = input.mcp_server_id.clone();
        if !self.authorized(ctx, mcp.is_some()).await {
            return failed();
        }
        let owner = ctx.user_id.clone();
        let vault = self.vault.clone();
        let key = input.vault_key.clone();
        let Ok(saved_secret_id) = self
            .auth
            .with_database(move |db| {
                Ok(vault
                    .list(db, Some(&owner), Some(TYPE))?
                    .into_iter()
                    .find(|r| r.key == key)
                    .map(|r| r.id))
            })
            .await
        else {
            return failed();
        };
        let vault_key = input.vault_key.clone();
        let root = ctx.project_root.clone();
        let config = self.hub.private_config_path();
        let Ok(Some(target)) =
            tokio::task::spawn_blocking(move || edit::Target::prepare(&input, &root, config)).await
        else {
            return failed();
        };
        if ctx.cancellation.is_cancelled() {
            return failed();
        }
        let Ok(request) = self.prompts.request_secret(SecretInput {
            session_id: ctx.session_id.clone(),
            user_id: Some(ctx.user_id.clone()),
            title: "Write an API key to a file".into(),
            requested_by: Some(NAME.into()),
            prompt: target.prompt.clone(),
            rememberable: Some(true),
            remember_label: Some(vault_key.clone()),
            secret_type: Some(TYPE.into()),
            secret_key: Some(vault_key),
            saved_secret_id,
            ..Default::default()
        }) else {
            return failed();
        };
        let pending = Pending {
            prompts: &self.prompts,
            owner: &ctx.user_id,
            id: request.id,
        };
        let answer = tokio::select! {biased;
            ()=ctx.cancellation.wait_cancelled()=>None,
            result=request.result=>result.ok().flatten()
        };
        drop(pending);
        let Some(Value::String(secret)) = answer else {
            return json!({"ok":false,"message":"No key was written."});
        };
        if !valid_file_secret(&secret) {
            return failed();
        }
        // Serialize the short commit phase only. Never hold the gateway
        // configuration lock while waiting for the owner.
        let guard = tokio::select! {biased;
            ()=ctx.cancellation.wait_cancelled()=>return failed(),
            guard=self.hub.settings_guard()=>guard
        };
        if !self.authorized(ctx, mcp.is_some()).await {
            return failed();
        }
        let stop = ctx.cancellation.clone();
        let hub = self.hub.clone();
        let is_mcp = mcp.is_some();
        let result = tokio::task::spawn_blocking(move || {
            let _guard = guard;
            target.commit(secret, &stop)?;
            if let Some(id) = mcp {
                hub.header_changed(&id);
            }
            Some(())
        })
        .await;
        if !matches!(result, Ok(Some(()))) {
            return failed();
        }
        let message = if is_mcp {
            "Updated the MCP header in Jait’s configuration. Restart the gateway to apply it."
        } else {
            "Wrote the API key with owner-only permissions. Verify through the application consuming the file."
        };
        json!({"ok":true,"message":message})
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn secret_file_accepts_only_metadata_for_one_destination() {
        let parse = |v: Value| Input::parse(v).is_some();
        assert!(parse(
            json!({"path":"entry","vaultKey":"example","jsonPointer":"/a~1b/~0key"})
        ));
        assert!(parse(
            json!({"mcpServerId":"demo","mcpHeader":"X-Key","vaultKey":"example"})
        ));
        for item in [
            json!({"path":"test","vaultKey":"example","value":"forbidden"}),
            json!({"path":"test","vaultKey":" example"}),
            json!({"path":"test","vaultKey":"label\u{202e}"}),
            json!({"path":"test","vaultKey":"example","jsonPointer":"/~2"}),
            json!({"path":"test","vaultKey":"example","jsonPointer":"/ok","marker":"xyz"}),
            json!({"path":"test","vaultKey":"example","mcpHeader":"X-Key"}),
            json!({"path":"test","vaultKey":"example","marker":null}),
            json!({"vaultKey":"example","mcpServerId":"server"}),
        ] {
            assert!(!parse(item));
        }
    }
}
