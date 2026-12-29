//! Resolve provider accounts on the owner's authenticated devices. Device ids
//! supplied by HTTP clients never decide where a credential or request goes.
use super::{ProviderRoutes, Response, account_node, fail, ok_json, redact_text, redact_value};
use crate::{
    providers::remote_cli::normalize_codex_models,
    services::provider_updates::{UpdateStatus, supports_provider_update},
    ws::FilesystemRequestError,
};
use futures_util::{StreamExt, stream};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::time::Instant;

const UPDATE_STATUS_TTL: Duration = Duration::from_secs(6 * 60 * 60);
const UPDATE_STATUS_RETRY: Duration = Duration::from_secs(60);

// A CLI version is shared by the owner's accounts of this type on this device.
type UpdateKey = (String, String, String);
type UpdateEntries = Arc<Mutex<HashMap<UpdateKey, Arc<CachedUpdate>>>>;

#[derive(Clone, Default)]
pub(crate) struct RemoteUpdates(Option<UpdateEntries>);

struct CachedUpdate {
    status: Option<UpdateStatus>,
    // None means a refresh is already pending.
    next_check: Option<Instant>,
}

impl RemoteUpdates {
    pub(crate) fn new(enabled: bool) -> Self {
        Self(enabled.then(UpdateEntries::default))
    }

    fn get_or_reserve(&self, key: &UpdateKey) -> Option<(Arc<CachedUpdate>, bool)> {
        let mut entries = self.0.as_ref()?.lock().unwrap();
        if let Some(entry) = entries.get(key)
            && entry
                .next_check
                .is_none_or(|next_check| Instant::now() < next_check)
        {
            return Some((entry.clone(), false));
        }
        let pending = Arc::new(CachedUpdate {
            status: entries.get(key).and_then(|entry| entry.status.clone()),
            next_check: None,
        });
        entries.insert(key.clone(), pending.clone());
        Some((pending, true))
    }

    fn finish_refresh(
        &self,
        key: &UpdateKey,
        pending: &Arc<CachedUpdate>,
        status: Option<UpdateStatus>,
    ) {
        let Some(entries) = &self.0 else { return };
        let mut entries = entries.lock().unwrap();
        if let Some(entry) = entries.get_mut(key)
            && Arc::ptr_eq(entry, pending)
        {
            let interval = if status.is_some() {
                UPDATE_STATUS_TTL
            } else {
                UPDATE_STATUS_RETRY
            };
            *entry = Arc::new(CachedUpdate {
                status: status.or_else(|| pending.status.clone()),
                next_check: Some(Instant::now() + interval),
            });
        }
    }

    pub(super) fn record_explicit(&self, owner: &str, account: &Value, result: &Value) {
        let (Some(entries), Some(key), Ok(status)) = (
            &self.0,
            update_key(owner, account),
            serde_json::from_value::<UpdateStatus>(result.clone()),
        ) else {
            return;
        };
        // Replacing the pending entry fences off replies to the older refresh.
        entries.lock().unwrap().insert(
            key,
            Arc::new(CachedUpdate {
                status: Some(status),
                next_check: Some(Instant::now() + UPDATE_STATUS_TTL),
            }),
        );
    }
}

fn update_key(owner: &str, account: &Value) -> Option<UpdateKey> {
    let provider_type = account["providerType"]
        .as_str()
        .filter(|kind| supports_provider_update(kind))?;
    Some((
        owner.to_owned(),
        account["nodeId"].as_str()?.to_owned(),
        provider_type.to_owned(),
    ))
}

fn cached_update(state: &ProviderRoutes, user: &str, account: &Value) -> Option<UpdateStatus> {
    let key = update_key(user, account)?;
    let (entry, refresh) = state.remote_updates.get_or_reserve(&key)?;
    if refresh {
        let pending = entry.clone();
        let state = state.clone();
        let user = user.to_owned();
        let account = account.clone();
        tokio::spawn(async move {
            let status = request(&state, &user, &account, "update-status", None)
                .await
                .ok()
                .and_then(|value| serde_json::from_value::<UpdateStatus>(value).ok());
            state.remote_updates.finish_refresh(&key, &pending, status);
        });
    }
    entry.status.clone()
}

pub(super) fn owner_account(state: &ProviderRoutes, user: &str, account: &Value) -> bool {
    let Some(id) = account["id"]
        .as_str()
        .filter(|id| !id.is_empty() && *id != "jait")
    else {
        return false;
    };
    if account["userId"] != user || account["providerType"].as_str().is_none_or(str::is_empty) {
        return false;
    }
    state
        .providers
        .as_ref()
        .and_then(|runtime| runtime.info(id, user))
        .is_none_or(|entry| {
            entry["ownerUserId"] == user
                && entry["nodeId"] == account["nodeId"]
                && entry["providerType"] == account["providerType"]
        })
}

fn same_account_binding(current: &Value, expected: &Value) -> bool {
    ["id", "userId", "nodeId", "providerType", "createdAt"]
        .iter()
        .all(|key| current[*key] == expected[*key])
}

fn installed(node: &Value, account: &Value) -> bool {
    node["providers"]
        .as_array()
        .is_some_and(|ids| ids.contains(&account["providerType"]))
}

pub(super) async fn request(
    state: &ProviderRoutes,
    user: &str,
    account: &Value,
    op: &str,
    input: Option<&str>,
) -> Result<Value, FilesystemRequestError> {
    let hub = state
        .ws_hub
        .lock()
        .ok()
        .and_then(|slot| slot.clone())
        .ok_or(FilesystemRequestError::Unavailable)?;
    let directory = state
        .directory
        .clone()
        .ok_or(FilesystemRequestError::Unavailable)?;
    request_account(&hub, &directory, user, account, op, input).await
}

pub(crate) async fn request_account(
    hub: &crate::ws::WsHub,
    directory: &std::sync::Arc<dyn super::ProviderDirectory>,
    user: &str,
    account: &Value,
    op: &str,
    input: Option<&str>,
) -> Result<Value, FilesystemRequestError> {
    let mut params = json!({"providerId":account["id"],"providerType":account["providerType"]});
    if let Some(input) = input {
        params["input"] = json!(input);
    }
    let directory = directory.clone();
    let owner = user.to_owned();
    let expected = account.clone();
    let check: crate::ws::ProviderDispatchCheck = std::sync::Arc::new(move || {
        let pending = directory.get_account(expected["id"].as_str().unwrap_or_default(), &owner);
        let expected = expected.clone();
        Box::pin(async move {
            pending
                .await
                .is_some_and(|current| same_account_binding(&current, &expected))
        })
    });
    let reply = hub
        .request_bound_provider_account(
            user,
            &account_node(Some(account)),
            op,
            params,
            check.clone(),
        )
        .await;
    if matches!(&reply, Ok(_) | Err(FilesystemRequestError::Remote(_))) && !check().await {
        return Err(FilesystemRequestError::Unavailable);
    }
    reply
}

/// Keep the remote device's raw CLI output, errors, and unexpected properties
/// outside the HTTP response, especially for code-entry operations.
pub(super) fn auth_error(error: FilesystemRequestError) -> Response {
    match error {
        FilesystemRequestError::Permission => fail(403, "Agent permission is required"),
        FilesystemRequestError::Disconnected | FilesystemRequestError::Unavailable => {
            fail(404, "The device hosting this provider is not connected")
        }
        FilesystemRequestError::Remote(_) => fail(500, "Remote provider authentication failed"),
        _ => fail(503, "Remote provider authentication is unavailable"),
    }
}

pub(super) async fn auth_status(
    state: &ProviderRoutes,
    user: &str,
    account: &Value,
) -> Result<super::ProviderAuthStatus, FilesystemRequestError> {
    let value = request(state, user, account, "auth-status", None).await?;
    let authenticated = value["authenticated"].as_bool();
    Ok(super::ProviderAuthStatus {
        capabilities: crate::providers::provider_auth::ProviderAuthCapabilities {
            login: value["login"].as_bool().unwrap_or(true),
            logout: value["logout"]
                .as_bool()
                .unwrap_or(authenticated == Some(true)),
            device_code: value["deviceCode"].as_bool().unwrap_or(true),
        },
        authenticated,
        detail: value["detail"].as_str().map(redact_text),
        username: value["username"].as_str().map(redact_text),
        login_error: value["loginError"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(redact_text),
    })
}

pub(super) async fn command(
    state: &ProviderRoutes,
    user: &str,
    account: &Value,
    op: &str,
) -> Result<super::AuthResult, FilesystemRequestError> {
    let result = request(state, user, account, op, None).await?;
    let field = |key: &str| result[key].as_str().map(redact_text);
    let verification_uri = field("verificationUri").filter(|uri| {
        url::Url::parse(uri).is_ok_and(|url| {
            matches!(url.scheme(), "https" | "http")
                && url.host().is_some()
                && url.username().is_empty()
                && url.password().is_none()
        })
    });
    Ok(super::AuthResult {
        ok: result["ok"] == true,
        status: field("status").unwrap_or_else(|| "failed".to_owned()),
        provider_id: account["id"].as_str().unwrap_or_default().to_owned(),
        message: field("message").unwrap_or_default(),
        details: crate::providers::provider_auth::DeviceAuthDetails {
            verification_uri,
            user_code: field("userCode"),
            requires_code_input: result["requiresCodeInput"].as_bool(),
            input_prompt: field("inputPrompt"),
            terminal_id: None,
        },
        raw_output: None,
    })
}

pub(super) async fn login_input(
    state: &ProviderRoutes,
    user: &str,
    account: &Value,
    input: &str,
) -> Response {
    match request(state, user, account, "login-input", Some(input)).await {
        Ok(reply) if reply["ok"] == true || reply == true => ok_json(json!({"ok":true})),
        Ok(_) => fail(400, "Provider is not waiting for a code"),
        Err(error) => auth_error(error),
    }
}

async fn status(
    state: &ProviderRoutes,
    user: &str,
    node: &Value,
    account: &Value,
    definitions: &[Value],
) -> Value {
    let result = tokio::time::timeout(
        Duration::from_secs(8),
        request(state, user, account, "auth-status", None),
    )
    .await;
    let auth = match result {
        Ok(Ok(reply)) => reply,
        _ => json!({"authenticated":null,"detail":"Unable to check account"}),
    };
    let definition = definitions
        .iter()
        .find(|entry| entry["providerType"] == account["providerType"]);
    let kind = definition
        .and_then(|entry| entry["name"].as_str())
        .or_else(|| account["providerType"].as_str())
        .unwrap_or_default();
    let label = account["label"].as_str().unwrap_or_default();
    let mut status = json!({
        "id":account["id"], "providerType":account["providerType"],
        "name":format!("{kind}: {label}"),"installed":installed(node,account),
        "authenticated":auth["authenticated"].as_bool(),
        "detail":auth["detail"].as_str().map(redact_text),
    });
    if let Some(icon) = definition.and_then(|entry| entry["icon"].as_str()) {
        status["icon"] = json!(icon);
    }
    status
}

fn provider(node: &Value, status: &Value) -> Value {
    let name = node["name"].as_str().unwrap_or("device");
    let auth = status["authenticated"].as_bool();
    let reason = if status["installed"] != true {
        Some(format!("Not installed on {name}"))
    } else {
        match auth {
            Some(true) => None,
            Some(false) => Some(format!("Login required on {name}")),
            None => Some(
                status["detail"]
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| format!("Unable to check this account on {name}")),
            ),
        }
    };
    let mut row = json!({
        "id":status["id"], "name":status["name"], "providerType":status["providerType"],
        "nodeId":node["id"], "nodeName":node["name"], "installed":status["installed"],
        "description":status["detail"].as_str().map(str::to_owned).unwrap_or_else(|| format!("Runs on {name}")),
        "available":reason.is_none(),"modes":["full-access","supervised"],
        "auth":{"login":true,"logout":auth==Some(true),"deviceCode":true,"authenticated":auth,"detail":status["detail"]},
    });
    if let Some(reason) = reason {
        row["unavailableReason"] = json!(reason);
    }
    if let Some(icon) = status.get("icon") {
        row["icon"] = icon.clone();
    }
    if let Some(update) = status.get("update") {
        row["update"] = update.clone();
    }
    row
}

#[derive(Default)]
pub(super) struct ProbedProviders {
    nodes: Vec<Value>,
    accounts: Vec<Value>,
    statuses_by_node: Vec<Vec<(usize, Value)>>,
}

pub(super) async fn probe(state: &ProviderRoutes, user: &str) -> ProbedProviders {
    let nodes = state
        .nodes
        .filesystem_nodes(user.to_owned())
        .await
        .unwrap_or_default();
    if nodes.is_empty() {
        return ProbedProviders::default();
    }
    let (accounts, definitions) = match state.directory.as_ref() {
        Some(directory) => (
            directory.list_accounts(user).await.unwrap_or_default(),
            directory.refresh_types(),
        ),
        None => (Vec::new(), Vec::new()),
    };
    let mut requests = Vec::new();
    for (node_index, node) in nodes.iter().enumerate() {
        let definitions = &definitions;
        for (account_index, account) in accounts.iter().enumerate().filter(|(_, account)| {
            account["nodeId"] == node["id"] && owner_account(state, user, account)
        }) {
            let request_index = requests.len();
            requests.push(async move {
                let entry = status(state, user, node, account, definitions).await;
                (request_index, node_index, account_index, entry)
            });
        }
    }
    // Share the probe limit across devices and restore listing order after the replies.
    let mut probed: Vec<_> = stream::iter(requests).buffer_unordered(8).collect().await;
    probed.sort_unstable_by_key(|(request_index, _, _, _)| *request_index);
    let mut statuses_by_node = vec![Vec::new(); nodes.len()];
    for (_, node_index, account_index, entry) in probed {
        statuses_by_node[node_index].push((account_index, entry));
    }
    ProbedProviders {
        nodes,
        accounts,
        statuses_by_node,
    }
}

pub(super) fn append_listing(
    state: &ProviderRoutes,
    user: &str,
    probed: ProbedProviders,
    accounts: &[Value],
    providers: &mut Vec<Value>,
) -> Vec<Value> {
    let listed: HashMap<_, _> = accounts
        .iter()
        .filter_map(|account| account["id"].as_str().map(|id| (id, account)))
        .collect();
    let mut groups = Vec::new();
    for (node, statuses) in probed.nodes.into_iter().zip(probed.statuses_by_node) {
        let mut available = vec![json!("jait")];
        let mut visible_statuses = Vec::new();
        for (account_index, mut entry) in statuses {
            // A status can settle before another gateway or paired probe finishes.
            let Some(account) = entry["id"]
                .as_str()
                .and_then(|id| listed.get(id))
                .filter(|latest| same_account_binding(latest, &probed.accounts[account_index]))
            else {
                continue;
            };
            if let Some(update) = cached_update(state, user, account) {
                entry["update"] = json!(update);
            }
            let row = provider(&node, &entry);
            if row["available"] == true {
                available.push(row["id"].clone());
            }
            providers.push(redact_value(&row));
            visible_statuses.push(entry);
        }
        groups.push(redact_value(
            &json!({"nodeId":node["id"],"nodeName":node["name"],"platform":node["platform"],
            "availableProviderTypes":node["providers"].as_array().cloned().unwrap_or_default(),
            "providers":available,"providerStatuses":visible_statuses}),
        ));
    }
    groups
}

pub(super) async fn account(state: &ProviderRoutes, user: &str, id: &str) -> Option<Value> {
    if id == "jait" {
        return None;
    }
    let account = state.directory.as_ref()?.get_account(id, user).await?;
    (owner_account(state, user, &account) && account_node(Some(&account)) != "gateway")
        .then_some(account)
}

pub(super) async fn models(state: &ProviderRoutes, user: &str, account: &Value) -> Response {
    let nodes = state
        .nodes
        .filesystem_nodes(user.to_owned())
        .await
        .unwrap_or_default();
    let Some(node) = nodes
        .into_iter()
        .find(|node| node["id"] == account["nodeId"])
    else {
        return fail(404, "The device hosting this provider is not connected");
    };
    if !installed(&node, account) {
        return fail(409, "Provider is unavailable on this device");
    }
    match request(state, user, account, "list-models", None).await {
        Ok(value) => {
            let models = if account["providerType"] == "codex" {
                normalize_codex_models(&value)
            } else if value.is_array() {
                value
            } else {
                json!([])
            };
            ok_json(json!({"models":redact_value(&models)}))
        }
        Err(FilesystemRequestError::Permission) => fail(403, "Agent permission is required"),
        Err(FilesystemRequestError::Remote(error)) => fail(500, redact_text(&error)),
        Err(_) => fail(503, "Remote provider is unavailable"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn late_refresh_keeps_the_explicit_update() {
        let updates = RemoteUpdates::new(true);
        let account = json!({"nodeId":"paired", "providerType":"codex"});
        let key = update_key("owner", &account).unwrap();
        let (pending, refresh) = updates.get_or_reserve(&key).unwrap();
        assert!(refresh && pending.status.is_none());
        assert!(!updates.get_or_reserve(&key).unwrap().1);

        let old = UpdateStatus {
            current_version: "1.2.0".into(),
            latest_version: "1.3.0".into(),
            update_available: true,
            checked_at: "2026-12-21T12:00:00Z".into(),
        };
        let updated = UpdateStatus {
            current_version: "1.3.0".into(),
            update_available: false,
            checked_at: "2026-12-21T12:01:00Z".into(),
            ..old.clone()
        };
        updates.record_explicit("owner", &account, &json!(&updated));
        updates.finish_refresh(&key, &pending, Some(old));
        let (entry, refresh) = updates.get_or_reserve(&key).unwrap();
        assert!(!refresh);
        assert_eq!(entry.status, Some(updated));
    }
}
