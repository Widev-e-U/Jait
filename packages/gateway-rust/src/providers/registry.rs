//! Provider registration, ownership visibility and MCP endpoint construction.
//! Adapter process execution is supplied by concrete native adapters.
use super::contracts::{ProviderAuthStatus, ProviderFuture, RuntimeMode};
use super::jait_mcp::{
    JAIT_CORE_MCP_SERVER_NAME, JAIT_DEFERRED_MCP_SERVER_NAME, OMNIROUTE_MCP_SERVER_NAME,
};
use super::provider_auth::AuthResult;
use crate::text::js_trim;
use futures_util::{future::BoxFuture, future::join_all};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};
/// Shared by supervised workflow workers and isolated title requests. Only
/// a visible, local adapter can provide a command, environment or account.
pub(crate) struct SupervisedLaunch {
    pub adapter: Arc<dyn ProviderAdapter>,
    pub launch: super::acp_adapter::AcpLaunch,
    pub stamp: [u8; 32],
}
pub(crate) fn local_acp_launch(
    adapter: &dyn ProviderAdapter,
    owner: &str,
    mode: RuntimeMode,
) -> Option<super::acp_adapter::AcpLaunch> {
    if adapter
        .owner_user_id()
        .is_some_and(|user| !user.is_empty() && user != owner)
        || adapter
            .execution_node_id()
            .is_some_and(|n| !n.is_empty() && n != "gateway")
        || !adapter.info()["modes"]
            .as_array()?
            .iter()
            .any(|m| m == mode.as_str())
    {
        return None;
    }
    let launch = adapter.acp_launch()?;
    let config = &launch.config;
    if config.id != adapter.id()
        || config
            .execution_node_id
            .as_ref()
            .is_some_and(|n| !n.is_empty() && n != "gateway")
    {
        return None;
    }
    if let Some(scope) = &launch.account {
        if !cfg!(target_os = "linux") || adapter.owner_user_id() != Some(owner) {
            return None;
        }
        scope.verify().ok()?;
    }
    Some(launch)
}
pub(crate) fn supervised_launch(
    registry: &ProviderRegistry,
    owner: &str,
    id: &str,
) -> Option<SupervisedLaunch> {
    let adapter = registry.get_for_user(id, owner)?;
    if adapter
        .execution_node_id()
        .is_some_and(|n| !n.is_empty() && n != "gateway")
        || !adapter.info()["modes"]
            .as_array()?
            .iter()
            .any(|m| m == "supervised")
    {
        return None;
    }
    let launch = adapter.acp_launch()?;
    let config = &launch.config;
    if config.id != id
        || config
            .execution_node_id
            .as_ref()
            .is_some_and(|n| !n.is_empty() && n != "gateway")
    {
        return None;
    }
    if let Some(scope) = &launch.account {
        if !cfg!(target_os = "linux") || adapter.owner_user_id() != Some(owner) {
            return None;
        }
        scope.verify().ok()?;
    }
    // Private account environments come from a randomized HashMap. Persist
    // the same fingerprint across restarts without storing any credentials.
    let mut env = launch.env.clone();
    env.sort_by(|a, b| a.0.cmp(&b.0));
    use sha2::{Digest, Sha256};
    let stamp = Sha256::digest(
        json!([
            id,
            adapter.owner_user_id(),
            config.provider_type,
            config.command,
            config.args,
            launch.account.is_some(),
            env
        ])
        .to_string(),
    )
    .into();
    Some(SupervisedLaunch {
        adapter,
        launch,
        stamp,
    })
}

pub trait ProviderAdapter: Send + Sync {
    fn id(&self) -> &str;
    fn owner_user_id(&self) -> Option<&str> {
        None
    }
    fn execution_node_id(&self) -> Option<&str> {
        None
    }
    fn info(&self) -> Value;
    fn get_auth_status(&self) -> Option<ProviderFuture<'_, ProviderAuthStatus>> {
        None
    }
    /// Picker requests should use cached auth when probing requires a subprocess.
    fn picker_auth_status(&self) -> Option<ProviderFuture<'_, ProviderAuthStatus>> {
        self.get_auth_status()
    }
    /// `user` is the authenticated user that started the login; PTY-backed login
    /// terminals are scoped to it.
    fn auth_login(&self, _user: &str) -> Option<ProviderFuture<'_, AuthResult>> {
        None
    }
    fn auth_logout(&self) -> Option<ProviderFuture<'_, AuthResult>> {
        None
    }
    /// Forwards a device-login code to a running login process; `false` when none waits.
    fn forward_login_input(&self, _user: &str, _input: &str) -> bool {
        false
    }
    /// A remote or private account must supply its own safe launcher before
    /// it can run locally. A generic registration conveys no execution rights.
    fn acp_launch(&self) -> Option<super::acp_adapter::AcpLaunch> {
        None
    }
    fn check_availability(&self) -> BoxFuture<'static, Result<(), String>>;
    /// Only paired accounts distinguish retaining a selection from local launch.
    /// The caller still verifies the active device and its advertised provider type.
    fn paired_account_for_move(&self, _user: &str, _node: Option<&str>) -> Option<bool> {
        None
    }
    /// Models offered by this adapter, without selecting one for the user.
    fn catalogue_models(&self) -> BoxFuture<'static, Result<Vec<Value>, String>> {
        Box::pin(async { Ok(Vec::new()) })
    }
    fn invalidate_catalogue(&self) {}
    /// Optional model discovery used by scheduled-job preflight.
    fn preflight_list_models(&self) -> Option<BoxFuture<'static, Result<(), String>>> {
        None
    }
    /// Run an isolated, text-only title turn on the adapter's execution node.
    /// Implementations must be owner-scoped and stop any temporary session.
    fn title_turn(
        &self,
        _prompt: String,
        _cwd: String,
        _model: Option<String>,
    ) -> Option<BoxFuture<'static, Result<String, String>>> {
        None
    }
    fn dispose(&self) -> BoxFuture<'static, Result<(), String>> {
        Box::pin(async { Ok(()) })
    }
}
#[derive(Clone, Default)]
pub struct ProviderRegistry {
    providers: Arc<Mutex<Vec<Arc<dyn ProviderAdapter>>>>,
}
impl ProviderRegistry {
    pub fn register(&self, adapter: Arc<dyn ProviderAdapter>) {
        let mut providers = self.providers.lock().unwrap();
        if let Some(existing) = providers.iter_mut().find(|p| p.id() == adapter.id()) {
            *existing = adapter;
        } else {
            providers.push(adapter);
        }
    }
    pub fn get(&self, id: &str) -> Option<Arc<dyn ProviderAdapter>> {
        self.providers
            .lock()
            .unwrap()
            .iter()
            .find(|p| p.id() == id)
            .cloned()
    }
    pub fn get_for_user(&self, id: &str, user: &str) -> Option<Arc<dyn ProviderAdapter>> {
        self.lookup_for_user(id, user).ok().flatten()
    }

    /// Keep a hidden account distinct from an unregistered capability in one lookup.
    pub(crate) fn lookup_for_user(
        &self,
        id: &str,
        user: &str,
    ) -> Result<Option<Arc<dyn ProviderAdapter>>, ()> {
        let adapter = self.get(id);
        if adapter
            .as_ref()
            .and_then(|p| p.owner_user_id())
            .is_some_and(|owner| !owner.is_empty() && owner != user)
        {
            return Err(());
        }
        Ok(adapter)
    }
    pub fn is_visible_to(&self, id: &str, user: &str) -> bool {
        self.get_for_user(id, user).is_some()
    }
    /// Check an accessible provider before any scheduled threads are created.
    pub async fn scheduled_preflight(&self, id: &str, user: &str) -> Value {
        let Some(provider) = self.get_for_user(id, user) else {
            return json!({"ok": false, "message": format!("Provider '{id}' is not registered on this gateway.")});
        };
        if let Err(reason) = provider.check_availability().await {
            return json!({"ok": false, "message": format!("Provider '{id}' is not available: {reason}")});
        }
        if let Some(list_models) = provider.preflight_list_models()
            && let Err(reason) = list_models.await
        {
            return json!({"ok": false, "message": format!("Provider '{id}' did not pass scheduled job preflight before thread creation: {reason}")});
        }
        json!({"ok": true})
    }
    pub fn get_or_throw(&self, id: &str) -> Result<Arc<dyn ProviderAdapter>, String> {
        self.get(id)
            .ok_or_else(|| format!("Unknown provider: {id}"))
    }
    pub fn list(&self) -> Vec<Arc<dyn ProviderAdapter>> {
        self.providers.lock().unwrap().clone()
    }
    pub async fn unregister(&self, id: &str) -> Result<bool, String> {
        let provider = {
            let mut providers = self.providers.lock().unwrap();
            providers
                .iter()
                .position(|p| p.id() == id)
                .map(|i| providers.remove(i))
        };
        let Some(provider) = provider else {
            return Ok(false);
        };
        provider.dispose().await?;
        Ok(true)
    }
    /// TS `disposeAll`: settle every registered provider at gateway
    /// shutdown. One failing dispose must not block the rest.
    pub async fn dispose_all(&self) {
        let pending = self
            .list()
            .iter()
            .map(|provider| provider.dispose())
            .collect::<Vec<_>>();
        for _ in join_all(pending).await {}
    }
    pub async fn check_all(&self) -> Vec<Value> {
        self.check_all_with_log(Arc::new(|e| {
            eprintln!("Provider availability check failed: {e}")
        }))
        .await
    }
    pub async fn check_all_with_log(&self, log: Arc<dyn Fn(String) + Send + Sync>) -> Vec<Value> {
        let pending = self
            .list()
            .iter()
            .map(|p| p.check_availability())
            .collect::<Vec<_>>();
        for result in join_all(pending).await {
            if let Err(e) = result {
                log(e);
            }
        }
        self.list().iter().map(|p| p.info()).collect()
    }
}
pub fn build_jait_mcp_server_ref(
    host: &str,
    port: u16,
    base: Option<&str>,
    context: &Value,
) -> Result<Value, String> {
    let host = if host == "0.0.0.0" { "127.0.0.1" } else { host };
    let base = base
        .map(js_trim)
        .map(|s| s.trim_end_matches('/'))
        .filter(|s| !s.is_empty())
        .map(String::from)
        .unwrap_or_else(|| format!("http://{host}:{port}"));
    let base_text = format!("{base}/");
    let mut url = url::Url::parse(&base_text)
        .ok()
        .and_then(|base_url| base_url.join("/mcp").ok())
        .ok_or_else(|| "Invalid URL".to_owned())?;
    for name in ["sessionId", "projectRoot", "runtimeMode"] {
        if let Some(v) = context[name].as_str().filter(|s| !s.is_empty()) {
            url.query_pairs_mut().append_pair(name, v);
        }
    }
    Ok(json!({"name":JAIT_DEFERRED_MCP_SERVER_NAME,"transport":"http","url":url.as_str()}))
}
pub fn build_omniroute_mcp_server_ref(env: &HashMap<String, String>) -> Option<Value> {
    if env
        .get("JAIT_OMNIROUTE_MCP")
        .map(|s| js_trim(s).to_lowercase())
        .as_deref()
        != Some("1")
    {
        return None;
    }
    let key = env
        .get("OMNIROUTE_API_KEY")
        .map(|s| js_trim(s))
        .filter(|s| !s.is_empty())?;
    let root = env
        .get("OMNIROUTE_BASE_URL")
        .map(|s| js_trim(s))
        .filter(|s| !s.is_empty())
        .unwrap_or("http://localhost:20128/v1")
        .trim_end_matches('/');
    let root = root.strip_suffix("/v1").unwrap_or(root);
    Some(
        json!({"name":OMNIROUTE_MCP_SERVER_NAME,"transport":"http","url":format!("{root}/api/mcp/stream"),"headers":{"Authorization":format!("Bearer {key}")}}),
    )
}
pub fn build_jait_mcp_server_refs(
    host: &str,
    port: u16,
    base: Option<&str>,
    context: &Value,
    env: &HashMap<String, String>,
) -> Result<Vec<Value>, String> {
    let reference = build_jait_mcp_server_ref(host, port, base, context)?;
    let mut refs = vec![];
    for (name, set) in [
        (JAIT_CORE_MCP_SERVER_NAME, "core"),
        (JAIT_DEFERRED_MCP_SERVER_NAME, "deferred"),
    ] {
        let mut r = reference.clone();
        let mut url =
            url::Url::parse(r["url"].as_str().expect("reference URL")).expect("constructed URL");
        url.query_pairs_mut().append_pair("toolSet", set);
        r["name"] = json!(name);
        r["url"] = json!(url.as_str());
        refs.push(r);
    }
    if let Some(r) = build_omniroute_mcp_server_ref(env) {
        refs.push(r);
    }
    Ok(refs)
}

#[cfg(test)]
mod scheduled_preflight_tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Adapter {
        owner: Option<&'static str>,
        available: bool,
        list_ok: Option<bool>,
        calls: Arc<AtomicUsize>,
    }
    impl ProviderAdapter for Adapter {
        fn id(&self) -> &str {
            "p"
        }
        fn owner_user_id(&self) -> Option<&str> {
            self.owner
        }
        fn info(&self) -> Value {
            json!({})
        }
        fn check_availability(&self) -> BoxFuture<'static, Result<(), String>> {
            let available = self.available;
            Box::pin(async move {
                if available {
                    Ok(())
                } else {
                    Err("offline".into())
                }
            })
        }
        fn preflight_list_models(&self) -> Option<BoxFuture<'static, Result<(), String>>> {
            let result = self.list_ok?;
            self.calls.fetch_add(1, Ordering::SeqCst);
            Some(Box::pin(async move {
                if result {
                    Ok(())
                } else {
                    Err("models failed".into())
                }
            }))
        }
    }
    #[tokio::test]
    async fn ownership_availability_and_model_listing_are_enforced() {
        let registry = ProviderRegistry::default();
        let calls = Arc::new(AtomicUsize::new(0));
        registry.register(Arc::new(Adapter {
            owner: Some("alice"),
            available: false,
            list_ok: Some(true),
            calls: calls.clone(),
        }));
        assert_eq!(registry.scheduled_preflight("p", "bob").await["ok"], false);
        assert_eq!(
            registry.scheduled_preflight("p", "alice").await["ok"],
            false
        );
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        registry.register(Arc::new(Adapter {
            owner: Some("alice"),
            available: true,
            list_ok: Some(false),
            calls: calls.clone(),
        }));
        assert!(
            registry.scheduled_preflight("p", "alice").await["message"]
                .as_str()
                .unwrap()
                .contains("models failed")
        );
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        registry.register(Arc::new(Adapter {
            owner: None,
            available: true,
            list_ok: None,
            calls,
        }));
        assert_eq!(registry.scheduled_preflight("p", "alice").await["ok"], true);
    }

    #[tokio::test]
    async fn dispose_all_settles_every_provider_despite_failures() {
        struct Stub {
            id: &'static str,
            calls: Arc<AtomicUsize>,
            fail: bool,
        }
        impl ProviderAdapter for Stub {
            fn id(&self) -> &str {
                self.id
            }
            fn info(&self) -> Value {
                json!({})
            }
            fn check_availability(&self) -> BoxFuture<'static, Result<(), String>> {
                Box::pin(async { Ok(()) })
            }
            fn dispose(&self) -> BoxFuture<'static, Result<(), String>> {
                let calls = self.calls.clone();
                let fail = self.fail;
                Box::pin(async move {
                    calls.fetch_add(1, Ordering::SeqCst);
                    if fail {
                        Err("dispose failed".into())
                    } else {
                        Ok(())
                    }
                })
            }
        }
        let registry = ProviderRegistry::default();
        let good_calls = Arc::new(AtomicUsize::new(0));
        let bad_calls = Arc::new(AtomicUsize::new(0));
        registry.register(Arc::new(Stub {
            id: "good",
            calls: good_calls.clone(),
            fail: false,
        }));
        registry.register(Arc::new(Stub {
            id: "bad",
            calls: bad_calls.clone(),
            fail: true,
        }));
        registry.dispose_all().await;
        assert_eq!(good_calls.load(Ordering::SeqCst), 1);
        assert_eq!(bad_calls.load(Ordering::SeqCst), 1);
    }
}
