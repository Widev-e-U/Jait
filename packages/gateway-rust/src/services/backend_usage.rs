//! Port of `packages/gateway/src/services/backend-usage.ts`.
//!
//! Shared Ollama, OpenCode Go and OpenRouter usage refreshers. Settings and
//! Auto share one refresh and backoff per configured account, keyed by a
//! SHA-256 digest of the relevant credentials.

use super::jait_models::{JaitBackend, normalize_jait_backend_base_url};
use super::ollama_device_auth::{
    OllamaAuthError, OllamaAuthTransport, OllamaCloudAccount, OllamaDeviceAuth,
    ReqwestOllamaAuthTransport, SystemDeviceKeyReader,
};
use super::ollama_usage_setup::UsageHost;
use super::provider_quota_fetchers::{
    describe_ollama_usage_gap, fetch_ollama_usage, probe_ollama_account,
};
use super::provider_usage::ProviderUsageService;
use super::subscription_usage_fetchers::{
    OpenRouterKeyUsage, UsageTransport, fetch_ollama_settings_usage_for_refresh,
    fetch_open_code_go_usage_for_refresh, fetch_open_router_key_usage, native_transport,
};
use super::usage_refresh_cache::{RefreshError, RefreshOptions, UsageRefreshCache};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::Arc;

pub const OLLAMA_REJECTED_KEY_MESSAGE: &str =
    "Ollama rejected this API key. Re-enter a valid Ollama Cloud key for this backend.";
pub const OLLAMA_FAILED_MESSAGE: &str = "Ollama usage refresh failed";
pub const OPEN_CODE_GO_MISSING_MESSAGE: &str =
    "Connect OpenCode Go in Settings to load subscription usage.";
pub const USAGE_REFRESH_FAILED_MESSAGE: &str = "Usage refresh failed";

/// `isOllamaCloudUrl`: only an https Ollama Cloud origin counts as cloud.
pub fn is_ollama_cloud_url(raw: &str) -> bool {
    let normalized = normalize_jait_backend_base_url(raw, Some(JaitBackend::Ollama));
    let Ok(url) = url::Url::parse(&normalized) else {
        return false;
    };
    url.scheme() == "https"
        && matches!(url.host_str(), Some(host)
            if host == "ollama.com" || host.ends_with(".ollama.com"))
}

#[derive(Clone, Default)]
pub struct BackendUsageResult {
    pub open_router_key_usage: Option<OpenRouterKeyUsage>,
    pub account: Option<OllamaCloudAccount>,
    pub error: Option<String>,
    pub retry_at_ms: Option<i64>,
}

impl BackendUsageResult {
    fn failed(&self) -> bool {
        self.error.is_some()
    }

    fn with_error(account: Option<OllamaCloudAccount>, message: impl Into<String>) -> Self {
        Self {
            account,
            error: Some(message.into()),
            ..Self::default()
        }
    }
}

impl From<RefreshError> for BackendUsageResult {
    fn from(error: RefreshError) -> Self {
        Self {
            error: Some(error.as_str().to_owned()),
            retry_at_ms: error.retry_at_ms(),
            ..Self::default()
        }
    }
}

impl From<Arc<RefreshError>> for BackendUsageResult {
    fn from(error: Arc<RefreshError>) -> Self {
        Self {
            error: Some(error.as_str().to_owned()),
            retry_at_ms: error.retry_at_ms(),
            ..Self::default()
        }
    }
}

struct OllamaSnapshotError {
    message: String,
    status: Option<u16>,
    retry_at_ms: Option<i64>,
}

impl From<OllamaAuthError> for OllamaSnapshotError {
    fn from(error: OllamaAuthError) -> Self {
        let status = error.status;
        Self {
            message: error.message,
            status,
            retry_at_ms: error.retry_at_ms,
        }
    }
}

impl From<RefreshError> for OllamaSnapshotError {
    fn from(error: RefreshError) -> Self {
        Self {
            message: error.as_str().to_owned(),
            status: None,
            retry_at_ms: error.retry_at_ms(),
        }
    }
}

#[derive(Clone)]
pub struct BackendUsageRefresher {
    cache: Arc<UsageRefreshCache<BackendUsageResult>>,
    usage: Option<ProviderUsageService>,
}

impl BackendUsageRefresher {
    pub fn new(usage: Option<ProviderUsageService>) -> Self {
        Self {
            cache: usage
                .as_ref()
                .map(|service| service.backend_refreshes.clone())
                .unwrap_or_default(),
            usage,
        }
    }

    fn configuration_key(id: &str, parts: &[Option<&str>]) -> String {
        let mut hasher = Sha256::new();
        hasher.update(serde_json::to_vec(&json!(parts)).unwrap_or_default());
        let digest = hasher.finalize();
        let mut hex = String::with_capacity(digest.len() * 2);
        for byte in digest {
            use std::fmt::Write;
            let _ = write!(&mut hex, "{byte:02x}");
        }
        format!("{id}:{hex}")
    }

    /// Refresh Ollama Cloud or daemon usage, sharing one in-flight/failed
    /// refresh between Settings and Auto per account configuration.
    #[allow(clippy::too_many_arguments)]
    pub async fn ollama(
        &self,
        id: &str,
        base_url: &str,
        backend_api_key: Option<&str>,
        api_keys: &HashMap<String, String>,
        force: bool,
    ) -> BackendUsageResult {
        let Ok(parsed) = url::Url::parse(base_url.trim()) else {
            return BackendUsageResult::with_error(None, "Invalid Ollama base URL");
        };
        if !matches!(parsed.scheme(), "http" | "https")
            || parsed.host_str().is_none()
            || !parsed.username().is_empty()
            || parsed.password().is_some()
        {
            return BackendUsageResult::with_error(None, "Invalid Ollama base URL");
        }
        let cloud = is_ollama_cloud_url(base_url);
        let backend_api_key = backend_api_key.map(str::trim);
        let explicit_cloud_api_key = api_keys
            .get("OLLAMA_API_KEY")
            .map(|key| key.trim())
            .filter(|key| !key.is_empty());
        let usage_api_key = explicit_cloud_api_key.map(str::to_owned).or_else(|| {
            (cloud && backend_api_key.is_some()).then(|| backend_api_key.unwrap_or("").to_owned())
        });
        let session_cookie = api_keys.get("OLLAMA_SESSION_COOKIE").map(String::as_str);
        let configuration = [
            Some("ollama"),
            Some(base_url),
            usage_api_key.as_deref(),
            session_cookie,
        ];
        let key = Self::configuration_key(id, &configuration);
        let usage_api_key = usage_api_key.clone();
        let base_url = base_url.to_owned();
        let session_cookie = session_cookie.map(str::to_owned);
        let usage = self.usage.clone();
        let id_owned = id.to_owned();
        let cache = &self.cache;
        let future = cache.run(
            &key,
            move || async move {
                let transport: Arc<dyn OllamaAuthTransport> =
                    match ReqwestOllamaAuthTransport::new() {
                        Ok(transport) => Arc::new(transport),
                        Err(error) => {
                            return Ok(BackendUsageResult::with_error(
                                None,
                                format!("Ollama usage refresh failed: {error}"),
                            ));
                        }
                    };
                let usage_api_key = usage_api_key.as_deref().filter(|key| !key.is_empty());
                let session_cookie = session_cookie
                    .as_deref()
                    .filter(|cookie| !cookie.is_empty());
                let probe = probe_ollama_account(
                    transport.as_ref(),
                    &base_url,
                    if cloud { usage_api_key } else { None },
                    10_000,
                )
                .await;
                if let Some(retry_after) = probe.rate_limit_retry_after.as_deref() {
                    return Err(RefreshError::from_retry_after(
                        "Ollama",
                        Some(retry_after),
                        (crate::time::default_clock())(),
                    ));
                }
                let account = probe.account.clone();
                let Some(usage) = usage else {
                    return Ok(BackendUsageResult {
                        account,
                        ..BackendUsageResult::default()
                    });
                };
                let failure_hint = describe_ollama_usage_gap(&base_url, cloud, &probe);
                if session_cookie.is_none() && usage_api_key.is_none() && account.is_none() {
                    return Ok(BackendUsageResult::with_error(None, failure_hint));
                }
                let snapshot: Result<Value, OllamaSnapshotError> = if let Some(key) = usage_api_key
                {
                    fetch_ollama_usage(transport.as_ref(), key, 10_000)
                        .await
                        .map_err(OllamaSnapshotError::from)
                } else if let Some(selected_account) = &account {
                    let host = match UsageHost::from_system(
                        std::env::var("JAIT_OLLAMA_DEVICE_KEY_PATH").ok(),
                    ) {
                        Ok(host) => host,
                        Err(error) => {
                            return Ok(BackendUsageResult::with_error(
                                account,
                                format!("Ollama usage refresh failed: {error}"),
                            ));
                        }
                    };
                    let auth = OllamaDeviceAuth::standard(
                        transport.clone(),
                        Arc::new(SystemDeviceKeyReader),
                        host,
                    );
                    auth.fetch_signed_in_ollama_usage(&base_url, selected_account)
                        .await
                        .map_err(OllamaSnapshotError::from)
                } else {
                    let transport = match native_transport() {
                        Ok(transport) => transport,
                        Err(message) => {
                            return Ok(BackendUsageResult::with_error(account, message));
                        }
                    };
                    fetch_ollama_settings_usage_for_refresh(
                        &transport,
                        session_cookie.unwrap_or(""),
                    )
                    .await
                    .map_err(OllamaSnapshotError::from)
                };
                match snapshot {
                    Ok(snapshot) => {
                        let plan = account.as_ref().and_then(|a| a.plan.clone());
                        let label = account
                            .as_ref()
                            .and_then(|a| a.email.clone().or_else(|| a.name.clone()));
                        if let Err(error) = usage
                            .record_ollama_usage(id_owned, snapshot, plan, label)
                            .await
                        {
                            return Ok(BackendUsageResult::with_error(account, error));
                        }
                        Ok(BackendUsageResult {
                            account,
                            ..BackendUsageResult::default()
                        })
                    }
                    Err(error) => {
                        if error.status == Some(401) && usage_api_key.is_some() {
                            return Ok(BackendUsageResult::with_error(
                                account,
                                OLLAMA_REJECTED_KEY_MESSAGE,
                            ));
                        }
                        if error.status == Some(404) {
                            return Ok(BackendUsageResult::with_error(account, failure_hint));
                        }
                        let retry_at_ms = error.retry_at_ms;
                        let message = if error.message.is_empty() {
                            OLLAMA_FAILED_MESSAGE.to_owned()
                        } else {
                            error.message
                        };
                        let mut result = BackendUsageResult::with_error(account, message);
                        result.retry_at_ms = retry_at_ms;
                        Ok(result)
                    }
                }
            },
            RefreshOptions {
                force,
                failed: Some(Arc::new(|value: &BackendUsageResult| value.failed())),
                retry_at: Some(Arc::new(|value: &BackendUsageResult| value.retry_at_ms)),
            },
        );
        future.await.unwrap_or_else(BackendUsageResult::from)
    }

    /// Share only observations for the same owner, connection and key. The
    /// configured inference URL is never an input to this request.
    pub async fn open_router(
        &self,
        id: &str,
        key: Option<&str>,
        force: bool,
        transport: &UsageTransport,
    ) -> BackendUsageResult {
        let Some(key) = key.map(crate::text::js_trim).filter(|key| !key.is_empty()) else {
            return BackendUsageResult::with_error(
                None,
                "Connect an OpenRouter API key to load key usage.",
            );
        };
        let cache_key = Self::configuration_key(id, &[Some("openrouter"), Some(key)]);
        let transport = transport.clone();
        let key = key.to_owned();
        self.cache
            .run(
                &cache_key,
                move || async move {
                    let observation = fetch_open_router_key_usage(&transport, &key).await?;
                    Ok(BackendUsageResult {
                        open_router_key_usage: Some(observation),
                        ..Default::default()
                    })
                },
                RefreshOptions {
                    force,
                    ..Default::default()
                },
            )
            .await
            .unwrap_or_else(BackendUsageResult::from)
    }

    /// Refresh OpenCode Go subscription usage for the configured key.
    pub async fn open_code_go(
        &self,
        id: &str,
        key: Option<&str>,
        force: bool,
    ) -> BackendUsageResult {
        let Some(key) = key.map(str::trim).filter(|key| !key.is_empty()) else {
            return BackendUsageResult::with_error(None, OPEN_CODE_GO_MISSING_MESSAGE);
        };
        let Some(usage) = self.usage.clone() else {
            return BackendUsageResult::default();
        };
        let cache_key = Self::configuration_key(id, &[Some("opencode-go"), Some(key)]);
        let key_owned = key.to_owned();
        let id_owned = id.to_owned();
        let future = self.cache.run(
            &cache_key,
            move || async move {
                let transport = match native_transport() {
                    Ok(transport) => transport,
                    Err(message) => {
                        return Ok(BackendUsageResult::with_error(None, message));
                    }
                };
                match fetch_open_code_go_usage_for_refresh(&transport, &key_owned).await {
                    Ok(snapshot) => {
                        if let Err(error) = usage.record_opencode_go_usage(id_owned, snapshot).await
                        {
                            return Ok(BackendUsageResult::with_error(None, error));
                        }
                        Ok(BackendUsageResult::default())
                    }
                    Err(error) => Ok(BackendUsageResult::from(error)),
                }
            },
            RefreshOptions {
                force,
                failed: Some(Arc::new(|value: &BackendUsageResult| value.failed())),
                retry_at: Some(Arc::new(|value: &BackendUsageResult| value.retry_at_ms)),
            },
        );
        future.await.unwrap_or_else(BackendUsageResult::from)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ollama_cloud_urls_require_https_ollama_origin() {
        assert!(is_ollama_cloud_url("https://ollama.com"));
        assert!(is_ollama_cloud_url("https://api.ollama.com/v1"));
        assert!(is_ollama_cloud_url("  https://ollama.com/  "));
        assert!(!is_ollama_cloud_url("http://ollama.com"));
        assert!(!is_ollama_cloud_url("https://notollama.com"));
        assert!(!is_ollama_cloud_url("https://ollama.com.example.test"));
        assert!(!is_ollama_cloud_url("http://localhost:11434"));
        assert!(!is_ollama_cloud_url("not a url"));
    }

    #[test]
    fn configuration_key_is_stable_and_isolates_credentials() {
        let first = BackendUsageRefresher::configuration_key(
            "acct",
            &[Some("ollama"), Some("https://ollama.com"), Some("k1"), None],
        );
        let same = BackendUsageRefresher::configuration_key(
            "acct",
            &[Some("ollama"), Some("https://ollama.com"), Some("k1"), None],
        );
        let other_key = BackendUsageRefresher::configuration_key(
            "acct",
            &[Some("ollama"), Some("https://ollama.com"), Some("k2"), None],
        );
        let other_account = BackendUsageRefresher::configuration_key(
            "other",
            &[Some("ollama"), Some("https://ollama.com"), Some("k1"), None],
        );
        assert_eq!(first, same);
        assert_ne!(first, other_key);
        assert_ne!(first, other_account);
        assert!(first.starts_with("acct:"));
        assert!(!first.contains("k1"));
    }

    #[test]
    fn configuration_key_serializes_absent_parts_as_json_null() {
        use sha2::{Digest, Sha256};

        let absent = BackendUsageRefresher::configuration_key(
            "acct",
            &[Some("ollama"), Some("https://ollama.com"), None, None],
        );
        let empty = BackendUsageRefresher::configuration_key(
            "acct",
            &[
                Some("ollama"),
                Some("https://ollama.com"),
                Some(""),
                Some(""),
            ],
        );
        let mut hasher = Sha256::new();
        hasher.update(br#"["ollama","https://ollama.com",null,null]"#);
        let digest = hasher.finalize();
        let mut expected = String::from("acct:");
        for byte in digest {
            use std::fmt::Write;
            let _ = write!(&mut expected, "{byte:02x}");
        }
        assert_eq!(absent, expected);
        assert_ne!(absent, empty);
    }

    #[tokio::test]
    async fn refreshers_share_cached_observations_for_one_usage_service() {
        let db = crate::db::worker::DatabaseWorker::new(
            rusqlite::Connection::open_in_memory().unwrap(),
            std::num::NonZeroU16::new(4).unwrap(),
        )
        .unwrap();
        let usage = ProviderUsageService::new(db.clone(), None);
        let settings = BackendUsageRefresher::new(Some(usage.clone()));
        let auto = BackendUsageRefresher::new(Some(usage));
        let separate = BackendUsageRefresher::new(Some(ProviderUsageService::new(db, None)));
        assert!(!Arc::ptr_eq(&settings.cache, &separate.cache));

        let id = "jait-backend:owner:go";
        let key = BackendUsageRefresher::configuration_key(id, &[Some("opencode-go"), Some("key")]);
        settings
            .cache
            .run(
                &key,
                || async { Ok(BackendUsageResult::default()) },
                RefreshOptions::default(),
            )
            .await
            .unwrap();
        auto.cache
            .run(
                &key,
                || async { panic!("a fresh observation should be reused") },
                RefreshOptions::default(),
            )
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn open_router_caches_per_owner_and_key_and_respects_forced_reads() {
        use crate::services::subscription_usage_fetchers::UsageResponse;
        use std::sync::atomic::{AtomicUsize, Ordering};
        let calls = Arc::new(AtomicUsize::new(0));
        let transport: UsageTransport = {
            let count = calls.clone();
            Arc::new(move |_| {
                let n = 1 + count.fetch_add(1, Ordering::SeqCst);
                Box::pin(async move {
                    let body = json!({"data":{"usage":n,"limit_remaining":null}});
                    Ok(UsageResponse::with_chunks(
                        200,
                        vec![body.to_string().into_bytes()],
                    ))
                })
            })
        };
        let refresh = BackendUsageRefresher::new(None);
        assert!(
            refresh
                .open_router("a", Some("  "), false, &transport)
                .await
                .error
                .is_some()
        );
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        for (id, key, force, expected) in [
            ("a", "key", false, 1.),
            ("a", " key ", false, 1.),
            ("b", "key", false, 2.),
            ("a", "changed", false, 3.),
            ("a", "changed", true, 4.),
        ] {
            let usage = refresh.open_router(id, Some(key), force, &transport).await;
            assert_eq!(usage.open_router_key_usage.unwrap().usage, expected);
        }
    }

    #[tokio::test]
    async fn open_code_go_without_key_reports_missing_connection() {
        let refresher = BackendUsageRefresher::new(None);
        for key in [None, Some(""), Some("   ")] {
            let result = refresher.open_code_go("acct", key, false).await;
            assert_eq!(result.error.as_deref(), Some(OPEN_CODE_GO_MISSING_MESSAGE));
            assert!(result.account.is_none());
        }
    }
}
