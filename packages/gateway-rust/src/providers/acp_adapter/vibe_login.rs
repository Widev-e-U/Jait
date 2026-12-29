//! Mistral Vibe keeps the pending browser attempt in the initialized agent.
//! Only the public URL and display code cross the HTTP boundary.
use super::{
    AcpAdapter, AuthProbe, AuthResult, LoginProcess, ProviderAdapter, ProviderAuthCapabilities,
    ProviderAuthStatus, acp, acp_probe_timeout_ms, auth_result, unsupported_login,
};
use crate::services::subscription_usage_fetchers::js_date_parse;
use serde_json::{Value, json};
use std::{sync::Arc, time::Duration};
use tokio::{sync::watch, time::timeout};

pub(super) const METHOD: &str = "browser-auth-delegated";
const FAILED: &str = "Mistral Vibe sign-in did not complete. Choose Log in to try again.";

struct Details {
    url: String,
    code: Option<String>,
    attempt: String,
    deadline: Duration,
}

fn details(value: &Value, now_ms: i64) -> Option<Details> {
    let auth = &value["_meta"][METHOD];
    let attempt = auth["attemptId"].as_str().filter(|id| !id.is_empty())?;
    let uri = match &auth["verificationUriComplete"] {
        Value::Null => auth["signInUrl"].as_str()?,
        other => other.as_str()?,
    };
    let url = url::Url::parse(uri).ok()?;
    if url.scheme() != "https"
        || url.host().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return None;
    }
    let remaining = auth["expiresAt"]
        .as_str()
        .and_then(js_date_parse)
        .map_or(5 * 60_000, |expires| expires.saturating_sub(now_ms))
        .min(9 * 60_000);
    if remaining <= 0 {
        return None;
    }
    Some(Details {
        url: url.into(),
        code: auth["userCode"].as_str().map(str::to_owned),
        attempt: attempt.to_owned(),
        deadline: Duration::from_millis(remaining as u64),
    })
}

fn request(meta: Value) -> acp::AuthenticateRequest {
    let mut request = acp::AuthenticateRequest::new(METHOD);
    request.meta = meta.as_object().cloned();
    request
}

/// Dropping an HTTP request while the agent is starting releases only its own slot.
struct Attempt {
    probe: Arc<AuthProbe>,
    generation: u64,
}

impl Attempt {
    fn new(probe: Arc<AuthProbe>) -> (Self, watch::Receiver<bool>) {
        let (cancel, cancelled) = watch::channel(false);
        let generation = probe.set_login(LoginProcess::Vibe(cancel));
        (Self { probe, generation }, cancelled)
    }

    async fn finish(&self, success: bool) {
        let mut cached = self.probe.cached.lock().await;
        let mut login = self.probe.login.lock().unwrap();
        if matches!(login.as_ref(), Some((id, LoginProcess::Vibe(_))) if *id == self.generation) {
            *cached = None;
            if success {
                self.probe.set_hint(true);
                *login = None;
            } else {
                *login = Some((self.generation, LoginProcess::VibeFailed));
            }
        }
    }
}

impl Drop for Attempt {
    fn drop(&mut self) {
        let mut login = self.probe.login.lock().unwrap();
        if matches!(login.as_ref(), Some((id, LoginProcess::Vibe(_))) if *id == self.generation) {
            *login = None;
        }
    }
}

impl AuthProbe {
    pub(super) fn vibe_status(&self) -> Option<ProviderAuthStatus> {
        let slot = self.login.lock().unwrap();
        let login_error = match &slot.as_ref()?.1 {
            LoginProcess::VibeFailed => Some(FAILED.to_owned()),
            LoginProcess::Vibe(_) => None,
            _ => return None,
        };
        Some(ProviderAuthStatus {
            capabilities: ProviderAuthCapabilities {
                login: true,
                logout: false,
                device_code: false,
            },
            authenticated: None,
            detail: None,
            username: None,
            login_error,
        })
    }
}

impl AcpAdapter {
    pub(super) async fn start_vibe_login(&self, probe: Arc<AuthProbe>) -> AuthResult {
        let failed = || {
            auth_result(
                self.id(),
                false,
                "error",
                "Could not start Mistral Vibe browser sign-in. Choose Log in to try again.".into(),
            )
        };
        let (attempt, mut cancelled) = Attempt::new(probe);
        attempt.probe.invalidate().await;
        let initialized = tokio::select! {
            biased;
            _ = cancelled.changed() => return failed(),
            result = self.spawn_initialized() => result,
        };
        let Ok((mut transport, events, initialized)) = initialized else {
            return failed();
        };
        if !initialized["authMethods"]
            .as_array()
            .is_some_and(|methods| methods.iter().any(|m| m["id"] == METHOD))
        {
            transport.shutdown().await;
            return unsupported_login(
                self.id(),
                "This version of Mistral Vibe cannot hand off browser sign-in to Jait.",
            );
        }
        let started = tokio::select! {
            biased;
            _ = cancelled.changed() => None,
            result = timeout(Duration::from_millis(acp_probe_timeout_ms()),transport.request_typed(request(json!({"action":"start"})))) => {
                result.ok().and_then(Result::ok).and_then(|v| details(&v, chrono::Utc::now().timestamp_millis()))
            }
        };
        let Some(details) = started.filter(|_| !*cancelled.borrow()) else {
            transport.shutdown().await;
            return failed();
        };
        let models = self.models.clone();
        let complete = request(json!({"action":"complete","attemptId":details.attempt}));
        tokio::spawn(async move {
            let _events = events;
            let success = tokio::select! {
                biased;
                _ = cancelled.changed() => false,
                result = timeout(details.deadline, transport.request_typed(complete)) =>
                    matches!(result, Ok(Ok(response)) if response["_meta"][METHOD]["status"] == "completed"),
            };
            attempt.finish(success).await;
            models.reset();
            transport.shutdown().await;
        });
        let mut result = auth_result(
            self.id(),
            true,
            "started",
            "Finish signing in to Mistral Vibe in your browser.".into(),
        );
        result.details.verification_uri = Some(details.url);
        result.details.user_code = details.code;
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::{acp_adapter::definitions_from_env, provider_auth::AuthCommandPool};

    fn commands() -> AuthCommandPool {
        AuthCommandPool::new(1.try_into().unwrap(), vec![], std::env::temp_dir())
    }

    fn peer(outcome: &str) -> AcpAdapter {
        // No real provider and no browser. The initialized process must match
        // the complete request to the exact attempt it issued.
        let script = r#"
const m="browser-auth-delegated", mode=process.argv[1];
let attempt;
require("node:readline").createInterface({input:process.stdin}).on("line",line=>{
  const {id,method,params}=JSON.parse(line);
  const reply=result=>console.log(JSON.stringify({jsonrpc:"2.0",id,result}));
  if(method==="initialize"){
    const caps=params.clientCapabilities;
    if(caps.terminal || !caps.auth?.terminal || !caps._meta?.[m]) process.exit(1);
    const authMethods=[{id:"browser-auth",name:"Browser"}];
    if(mode!=="unsupported")authMethods.push({id:m,name:"Delegated"});
    return reply({protocolVersion:1,agentCapabilities:{},authMethods});
  }
  if(method!=="authenticate" || params.methodId!==m) process.exit(2);
  if(params._meta?.action==="start"){
    attempt="private-"+process.pid;
    return reply({_meta:{[m]:{attemptId:attempt,userCode:"TEST-CODE",
      signInUrl:mode==="invalid"?"http://example.invalid":"https://example.invalid/device"}}});
  }
  if(params._meta?.action!=="complete" || !attempt || params._meta.attemptId!==attempt) process.exit(3);
  if(mode==="pending")return;
  if(mode==="exit")process.exit(4);
  reply({_meta:{[m]:{status:mode,detail:"private response"}}});
});"#;
        let definitions = json!([{"id":"test-account","providerType":"mistral-vibe","name":"Mistral Vibe",
            "command":"node","args":["-e",script,outcome]}]);
        AcpAdapter::new(definitions_from_env(Some(&definitions.to_string())).remove(0))
            .with_auth_commands(commands())
    }

    async fn start(adapter: &AcpAdapter) -> AuthResult {
        timeout(Duration::from_secs(8), adapter.auth_login("owner").unwrap())
            .await
            .unwrap()
            .unwrap()
    }

    #[tokio::test]
    async fn delegated_flow_reports_completion_and_failure_without_exposing_private_details() {
        for mode in ["completed", "failed", "exit"] {
            let adapter = peer(mode);
            let result = start(&adapter).await;
            assert!(result.ok, "{mode}: {}", result.message);
            assert_eq!(result.status, "started");
            assert_eq!(
                result.details.verification_uri.as_deref(),
                Some("https://example.invalid/device")
            );
            assert_eq!(result.details.user_code.as_deref(), Some("TEST-CODE"));
            assert!(!json!(result).to_string().contains("private-"));
            let probe = adapter.auth_probe.as_ref().unwrap();
            let pending = {
                let slot = probe.login.lock().unwrap();
                match slot.as_ref() {
                    Some((_, LoginProcess::Vibe(cancel))) => Some(cancel.subscribe()),
                    _ => None,
                }
            };
            if let Some(mut pending) = pending {
                timeout(Duration::from_secs(6), pending.changed())
                    .await
                    .unwrap()
                    .unwrap_err();
            }
            let status = timeout(Duration::from_secs(6), adapter.get_auth_status().unwrap())
                .await
                .unwrap()
                .unwrap();
            assert!(status.login_finished());
            if mode == "completed" {
                assert_eq!(status.authenticated, Some(true));
                assert!(status.login_error.is_none());
            } else {
                assert_eq!(status.authenticated, None);
                assert_eq!(status.login_error.as_deref(), Some(FAILED));
                assert!(!json!(status).to_string().contains("private"));
            }
            adapter.dispose().await.unwrap();
        }
    }

    #[tokio::test]
    async fn unsupported_or_invalid_attempts_return_no_url_and_disposal_releases_pending_work() {
        for (mode, expected) in [("unsupported", "unsupported"), ("invalid", "error")] {
            let adapter = peer(mode);
            let result = start(&adapter).await;
            assert!(!result.ok);
            assert_eq!(result.status, expected);
            assert!(
                result.details.verification_uri.is_none() && result.details.user_code.is_none()
            );
            assert!(
                adapter
                    .auth_probe
                    .as_ref()
                    .unwrap()
                    .login
                    .lock()
                    .unwrap()
                    .is_none()
            );
        }
        let adapter = peer("pending");
        assert!(start(&adapter).await.ok);
        assert!(
            !adapter
                .get_auth_status()
                .unwrap()
                .await
                .unwrap()
                .login_finished()
        );
        adapter.dispose().await.unwrap();
        assert!(
            adapter
                .auth_probe
                .as_ref()
                .unwrap()
                .login
                .lock()
                .unwrap()
                .is_none()
        );
    }

    #[tokio::test]
    async fn only_the_current_generation_can_publish_sign_in_results() {
        let probe = Arc::new(AuthProbe::new(commands()));
        let (first, old) = Attempt::new(probe.clone());
        let (second, current) = Attempt::new(probe.clone());
        assert!(*old.borrow());
        first.finish(true).await;
        assert!(probe.hint.lock().unwrap().is_none());
        assert!(!probe.vibe_status().unwrap().login_finished());
        second.finish(false).await;
        assert_eq!(
            probe.vibe_status().unwrap().login_error.as_deref(),
            Some(FAILED)
        );
        assert!(current.has_changed().is_err());
        let (last, cancelled) = Attempt::new(probe.clone());
        assert!(probe.vibe_status().unwrap().login_error.is_none());
        probe.kill_login();
        assert!(*cancelled.borrow());
        last.finish(true).await;
        assert!(probe.hint.lock().unwrap().is_none());
        assert!(probe.vibe_status().is_none());
    }

    #[test]
    fn delegated_sign_in_requires_an_unexpired_https_attempt_and_bounds_the_wait() {
        let data = |url: &str, expiry: Value| {
            json!({"_meta":{(METHOD):{
                "attemptId":"private", "signInUrl":url,"expiresAt":expiry
            }}})
        };
        let url = "https://example.invalid";
        for bad in [
            "http://example.invalid",
            "https://user@example.invalid",
            "https://user:pass@example.invalid",
            "relative",
            "file:///tmp/x",
        ] {
            assert!(details(&data(bad, Value::Null), 0).is_none());
        }
        let mut missing = data(url, Value::Null);
        missing["_meta"][METHOD]["attemptId"] = json!("");
        assert!(details(&missing, 0).is_none());
        let mut complete = data(url, Value::Null);
        complete["_meta"][METHOD]["verificationUriComplete"] =
            json!("https://example.invalid/challenge");
        let d = details(&complete, 0).unwrap();
        assert_eq!(d.url, "https://example.invalid/challenge");
        assert_eq!(d.deadline, Duration::from_secs(300));
        let expires = data(url, json!("2026-01-01T00:00:00Z"));
        let instant = 1_767_225_600_000;
        assert!(details(&expires, instant).is_none());
        assert_eq!(
            details(&expires, instant - 1).unwrap().deadline,
            Duration::from_millis(1)
        );
        assert_eq!(
            details(&expires, 0).unwrap().deadline,
            Duration::from_secs(540)
        );
    }
}
