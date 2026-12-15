//! Connects the Home Assistant tools to authenticated chat and gateway network policy.
use crate::{
    db::worker::DatabaseWorker,
    routes::auth::AuthState,
    security::{consent_executor::ToolExecutionContext, ssrf_guard::SsrfGuard},
    services::{sessions::SessionService, users::UserService},
    tools::homeassistant_tools::{
        ApprovedAddresses, HomeAssistantAuthorize, HomeAssistantContext, HomeAssistantTools,
    },
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    net::{IpAddr, SocketAddr},
    sync::Arc,
    time::{Duration, Instant},
};
use url::{Host, Url};

pub(crate) struct HomeAssistant {
    database: DatabaseWorker,
    tools: HomeAssistantTools,
}

impl HomeAssistant {
    pub(crate) async fn new(auth: &AuthState) -> Self {
        let database = auth.worker();
        let configured_url = std::env::var("HA_URL")
            .or_else(|_| std::env::var("HASS_URL"))
            .ok()
            .and_then(|value| Url::parse(value.trim().trim_end_matches('/')).ok())
            .filter(|url| {
                matches!(url.scheme(), "http" | "https")
                    && url.host().is_some()
                    && url.username().is_empty()
                    && url.password().is_none()
                    && url.query().is_none()
                    && url.fragment().is_none()
            });
        let mut environment = HashMap::new();
        let mut configured = None;
        if let Some(url) = configured_url {
            environment.insert("HA_URL".into(), url.as_str().into());
            if let Ok(addresses) = resolve(&url, true).await {
                configured = Some((url, addresses));
            }
        }
        let configured = Arc::new(configured);
        let authorize: HomeAssistantAuthorize = {
            let database = database.clone();
            Arc::new(move |request| {
                let database = database.clone();
                let configured = configured.clone();
                Box::pin(async move {
                    let addresses = match configured.as_ref() {
                        Some((base, addresses)) if *base == request.base_url => addresses.clone(),
                        _ => resolve(&request.url, false).await?,
                    };
                    // Resolve before the final ownership check. No bearer token is supplied to
                    // DNS or to this policy check.
                    let owned = database
                        .run(move |db| {
                            Ok(SessionService::new(db)
                                .get(&request.session_id, Some(&request.user_id))?
                                .is_some())
                        })
                        .await
                        .map_err(|_| "Home Assistant authorization unavailable")?;
                    if !owned {
                        return Err("Home Assistant session is unavailable".into());
                    }
                    Ok(ApprovedAddresses {
                        addresses,
                        expires_at: Instant::now() + Duration::from_secs(30),
                    })
                })
            })
        };
        Self {
            database,
            tools: HomeAssistantTools::new(environment, authorize),
        }
    }

    pub(crate) async fn execute(
        &self,
        name: &str,
        input: &Value,
        execution: &ToolExecutionContext,
    ) -> Value {
        // The chat executor has already admitted this tool with the owner's current
        // policy and consent. Read only the owner's saved keys for this call.
        let work = async {
            let user = execution.user_id.clone();
            let session = execution.session_id.clone();
            let Ok(Some(api_keys)) = self
                .database
                .run(move |db| {
                    if SessionService::new(db)
                        .get(&session, Some(&user))?
                        .is_none()
                    {
                        return Ok(None);
                    }
                    Ok(Some(
                        UserService::new(db)
                            .get_settings(&user)?
                            .api_keys
                            .into_iter()
                            .collect(),
                    ))
                })
                .await
            else {
                return json!({"ok": false, "message": "Home Assistant session is unavailable"});
            };
            let (_sender, cancelled) = tokio::sync::watch::channel(false);
            let context = HomeAssistantContext {
                user_id: execution.user_id.clone(),
                session_id: execution.session_id.clone(),
                api_keys,
                cancelled,
            };
            self.tools.execute(name, input, &context).await
        };
        tokio::select! {
            biased;
            () = execution.cancellation.wait_cancelled() => json!({"ok": false, "message": "Home Assistant request cancelled"}),
            result = work => result,
        }
    }
}

async fn resolve(url: &Url, operator_configured: bool) -> Result<Vec<SocketAddr>, String> {
    let guard = SsrfGuard {
        allow_private_hosts: operator_configured,
        allowed_hosts: Vec::new(),
    };
    guard
        .validate(url.as_str())
        .map_err(|_| "Home Assistant destination is blocked")?;
    let port = url
        .port_or_known_default()
        .ok_or("Home Assistant requires a port")?;
    let addresses: Vec<_> = match url.host().ok_or("Home Assistant requires a hostname")? {
        Host::Ipv4(ip) => vec![SocketAddr::new(IpAddr::V4(ip), port)],
        Host::Ipv6(ip) => vec![SocketAddr::new(IpAddr::V6(ip), port)],
        Host::Domain(host) => tokio::time::timeout(
            Duration::from_secs(2),
            tokio::net::lookup_host((host, port)),
        )
        .await
        .map_err(|_| "Home Assistant hostname resolution timed out")?
        .map_err(|_| "Home Assistant hostname resolution failed")?
        .collect(),
    };
    if addresses.is_empty() || addresses.len() > 32 {
        return Err("Invalid Home Assistant addresses".into());
    }
    for address in &addresses {
        let ip = address.ip().to_canonical();
        if ip.is_unspecified()
            || ip.is_multicast()
            || matches!(ip, IpAddr::V4(ip) if ip.is_broadcast())
        {
            return Err("Home Assistant requires a unicast address".into());
        }
        guard
            .validate(&format!("http://{address}/"))
            .map_err(|_| "Home Assistant resolved address is blocked")?;
    }
    Ok(addresses)
}
