//! Browser session target selection for standalone sessions, managed container
//! previews, and remote-device browsers. Mirrors `surfaces/browser.ts`'s shared
//! local launch policy and container URL rewriting while allowing hosts where
//! the managed Linux Chromium preview is unavailable to run a local standalone
//! browser.

use serde_json::{Value, json};

use super::playwright_node_bridge::{LaunchStrategy, parse_positive_integer_env};
use crate::text::{js_trim, js_whitespace};

pub(crate) const DEFAULT_LAUNCH_TIMEOUT_MS: u64 = 45_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HostPlatform {
    Linux,
    MacOs,
    Windows,
    Other,
}

impl HostPlatform {
    pub(crate) fn current() -> Self {
        match std::env::consts::OS {
            "linux" => Self::Linux,
            "macos" => Self::MacOs,
            "windows" => Self::Windows,
            _ => Self::Other,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum BrowserTargetKind {
    Local,
    Standalone,
    RemoteDevice,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BrowserTarget {
    pub kind: BrowserTargetKind,
    pub node_id: Option<String>,
    pub headless: bool,
    pub persistent: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BrowserTargetError(pub String);

/// Accept the TypeScript browser request's `target`/`mode` values while
/// rejecting malformed remote-device identifiers before they reach a host.
pub(crate) fn parse_browser_target(
    input: &Value,
    default_headless: bool,
) -> Result<BrowserTarget, BrowserTargetError> {
    let raw_kind = js_trim(
        input
            .get("target")
            .or_else(|| input.get("mode"))
            .and_then(Value::as_str)
            .unwrap_or("local"),
    )
    .to_ascii_lowercase();
    let headless = input
        .get("headless")
        .and_then(Value::as_bool)
        .unwrap_or(default_headless);
    let persistent = input
        .get("persistent")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let node_id = input
        .get("nodeId")
        .or_else(|| input.get("node_id"))
        .or_else(|| input.get("deviceId"))
        .and_then(Value::as_str)
        .map(js_trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned);
    match raw_kind.as_str() {
        "local" | "managed" | "preview" => Ok(BrowserTarget {
            kind: BrowserTargetKind::Local,
            node_id: None,
            headless,
            persistent,
        }),
        "standalone" | "local-standalone" | "desktop" => Ok(BrowserTarget {
            kind: BrowserTargetKind::Standalone,
            node_id: None,
            headless,
            persistent,
        }),
        "remote" | "remote-device" | "device" => {
            let node_id = node_id.ok_or_else(|| {
                BrowserTargetError("nodeId is required for a remote browser".to_string())
            })?;
            if node_id.encode_utf16().count() > 128
                || node_id
                    .chars()
                    .any(|ch| ch.is_control() || js_whitespace(ch))
            {
                return Err(BrowserTargetError(
                    "nodeId is invalid for a remote browser".to_string(),
                ));
            }
            Ok(BrowserTarget {
                kind: BrowserTargetKind::RemoteDevice,
                node_id: Some(node_id),
                headless,
                persistent,
            })
        }
        other => Err(BrowserTargetError(format!(
            "unknown browser target: {other}"
        ))),
    }
}

/// Reports availability on the gateway. Paired nodes have no browser session RPC.
pub(crate) fn target_supported(
    target: &BrowserTarget,
    platform: HostPlatform,
    managed_container_available: bool,
    standalone_available: bool,
) -> bool {
    match target.kind {
        BrowserTargetKind::RemoteDevice => false,
        BrowserTargetKind::Standalone => standalone_available,
        BrowserTargetKind::Local => {
            if platform == HostPlatform::Linux && managed_container_available {
                true
            } else {
                standalone_available
            }
        }
    }
}

pub(crate) fn should_use_managed_container(
    target: &BrowserTarget,
    platform: HostPlatform,
    managed_container_available: bool,
) -> bool {
    target.kind == BrowserTargetKind::Local
        && platform == HostPlatform::Linux
        && managed_container_available
}

pub(crate) fn launch_timeout_ms(env: impl Fn(&str) -> Option<String>) -> u64 {
    parse_positive_integer_env(
        env("BROWSER_LAUNCH_TIMEOUT_MS").as_deref(),
        DEFAULT_LAUNCH_TIMEOUT_MS,
    )
}

pub(crate) fn standalone_launch_strategies(
    env: impl Fn(&str) -> Option<String>,
    headless: bool,
) -> Vec<LaunchStrategy> {
    let preferred = env("BROWSER_CHANNEL");
    let fallbacks = env("BROWSER_FALLBACK_CHANNELS");
    super::playwright_node_bridge::build_launch_strategies(
        preferred.as_deref(),
        fallbacks.as_deref(),
        headless,
        launch_timeout_ms(&env),
    )
}

pub(crate) fn target_descriptor(
    target: &BrowserTarget,
    platform: HostPlatform,
    managed_container_available: bool,
    standalone_available: bool,
) -> Value {
    json!({
        "kind": match target.kind {
            BrowserTargetKind::Local => "local",
            BrowserTargetKind::Standalone => "standalone",
            BrowserTargetKind::RemoteDevice => "remote-device",
        },
        "nodeId": target.node_id,
        "headless": target.headless,
        "persistent": target.persistent,
        "managedContainer": should_use_managed_container(target, platform, managed_container_available),
        "supported": target_supported(target, platform, managed_container_available, standalone_available),
        "platform": match platform {
            HostPlatform::Linux => "linux",
            HostPlatform::MacOs => "macos",
            HostPlatform::Windows => "windows",
            HostPlatform::Other => "other",
        },
    })
}

fn replace_host(url: &str, allowed_hosts: &[&str], replacement: &str, http_only: bool) -> String {
    // Mirror the TS `new URL(...)` + `parsed.hostname` check: the URL parser
    // normalizes case, percent-encoding, exotic IPv4 forms (2130706433,
    // 0x7f.0.0.1) and default ports against the raw authority, and only an
    // exact allowed hostname is rewritten. The public-to-container rewrite
    // is http(s)-only in TS; the container-to-public rewrite has no scheme
    // gate, so `ws://host.docker.internal/...` endpoints rewrite too.
    let Ok(mut parsed) = url::Url::parse(url) else {
        return url.to_string();
    };
    if http_only && !matches!(parsed.scheme(), "http" | "https") {
        return url.to_string();
    }
    let Some(host) = parsed.host_str() else {
        return url.to_string();
    };
    // host_str() already includes the brackets around an IPv6 address.
    if !allowed_hosts
        .iter()
        .any(|allowed| host.eq_ignore_ascii_case(allowed))
    {
        return url.to_string();
    }
    if parsed.set_host(Some(replacement)).is_err() {
        return url.to_string();
    }
    parsed.to_string()
}

/// `127.0.0.1`, `localhost`, `0.0.0.0` and IPv6 loopback are reachable from a
/// container browser through `host.docker.internal`, matching browser.ts.
pub(crate) fn rewrite_public_url_for_container(url: &str) -> String {
    replace_host(
        url,
        &["127.0.0.1", "localhost", "0.0.0.0", "[::1]"],
        "host.docker.internal",
        true,
    )
}

pub(crate) fn rewrite_container_url_to_public(url: &str) -> String {
    replace_host(url, &["host.docker.internal"], "127.0.0.1", false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_local_standalone_and_remote_targets() {
        assert_eq!(
            parse_browser_target(&json!({}), true).unwrap().kind,
            BrowserTargetKind::Local
        );
        let standalone =
            parse_browser_target(&json!({"target": "standalone", "headless": false}), true)
                .unwrap();
        assert_eq!(standalone.kind, BrowserTargetKind::Standalone);
        assert!(!standalone.headless);
        let remote = parse_browser_target(
            &json!({"mode": "remote-device", "nodeId": "desktop-1"}),
            true,
        )
        .unwrap();
        assert_eq!(remote.node_id.as_deref(), Some("desktop-1"));
        assert!(parse_browser_target(&json!({"target": "remote"}), true).is_err());
        assert!(
            parse_browser_target(&json!({"target": "remote", "nodeId": "bad id"}), true).is_err()
        );
        assert!(parse_browser_target(&json!({"target": "bogus"}), true).is_err());
    }

    #[test]
    fn managed_container_is_linux_only_and_other_hosts_fall_back_to_standalone() {
        let local = parse_browser_target(&json!({}), true).unwrap();
        assert!(should_use_managed_container(
            &local,
            HostPlatform::Linux,
            true
        ));
        assert!(!should_use_managed_container(
            &local,
            HostPlatform::MacOs,
            true
        ));
        assert!(!should_use_managed_container(
            &local,
            HostPlatform::Windows,
            true
        ));
        assert!(target_supported(&local, HostPlatform::Linux, true, false));
        assert!(target_supported(&local, HostPlatform::Linux, true, true));
        assert!(target_supported(&local, HostPlatform::MacOs, false, true));
        assert!(target_supported(&local, HostPlatform::Windows, true, true));
        assert!(!target_supported(&local, HostPlatform::MacOs, false, false));
        let standalone = parse_browser_target(&json!({"target": "standalone"}), true).unwrap();
        assert!(target_supported(
            &standalone,
            HostPlatform::Windows,
            true,
            true
        ));
        assert!(!should_use_managed_container(
            &standalone,
            HostPlatform::Linux,
            true
        ));
        let remote =
            parse_browser_target(&json!({"target": "remote", "nodeId": "pc"}), true).unwrap();
        assert!(!target_supported(
            &remote,
            HostPlatform::Other,
            false,
            false
        ));
    }

    #[test]
    fn descriptor_reports_supported_platform_and_managed_mode() {
        let local = parse_browser_target(&json!({}), true).unwrap();
        let mac = target_descriptor(&local, HostPlatform::MacOs, true, true);
        assert_eq!(mac["managedContainer"], json!(false));
        assert_eq!(mac["supported"], json!(true));
        assert_eq!(mac["platform"], json!("macos"));
        let linux = target_descriptor(&local, HostPlatform::Linux, true, true);
        assert_eq!(linux["managedContainer"], json!(true));
        let remote =
            parse_browser_target(&json!({"target": "remote", "nodeId": "pc"}), true).unwrap();
        let descriptor = target_descriptor(&remote, HostPlatform::Windows, true, false);
        assert_eq!(descriptor["kind"], json!("remote-device"));
        assert_eq!(descriptor["nodeId"], json!("pc"));
        assert_eq!(descriptor["supported"], json!(false));
        assert!(!target_supported(&remote, HostPlatform::Linux, true, true));
    }

    #[test]
    fn container_url_rewrites_only_loopback_http_authorities() {
        assert_eq!(
            rewrite_public_url_for_container("http://localhost:3000/app?x=1"),
            "http://host.docker.internal:3000/app?x=1"
        );
        assert_eq!(
            rewrite_public_url_for_container("https://127.0.0.1/path"),
            "https://host.docker.internal/path"
        );
        assert_eq!(
            rewrite_public_url_for_container("http://[::1]:8080/"),
            "http://host.docker.internal:8080/"
        );
        assert_eq!(
            rewrite_public_url_for_container("https://[0:0:0:0:0:0:0:1]:8443/app?peer=[::1]"),
            "https://host.docker.internal:8443/app?peer=[::1]"
        );
        for unchanged in [
            "http://[2001:db8::1]:8080/",
            "http://[::ffff:127.0.0.1]/",
            "ws://[::1]:8080/",
        ] {
            assert_eq!(rewrite_public_url_for_container(unchanged), unchanged);
        }
        assert_eq!(
            rewrite_public_url_for_container("http://localhost:3000/127.0.0.1?peer=[::1]"),
            "http://host.docker.internal:3000/127.0.0.1?peer=[::1]"
        );
        assert_eq!(
            rewrite_public_url_for_container("http://0.0.0.0:3000/?peer=localhost"),
            "http://host.docker.internal:3000/?peer=localhost"
        );
        assert_eq!(
            rewrite_public_url_for_container("https://example.test/localhost"),
            "https://example.test/localhost"
        );
        assert_eq!(
            rewrite_public_url_for_container("ftp://localhost/file"),
            "ftp://localhost/file"
        );
        assert_eq!(
            rewrite_container_url_to_public("http://host.docker.internal:3000/x"),
            "http://127.0.0.1:3000/x"
        );
        // Container-to-public has no scheme gate in TS (unlike the
        // http(s)-only public-to-container direction above).
        assert_eq!(
            rewrite_container_url_to_public("ws://host.docker.internal:9222/devtools/page/1"),
            "ws://127.0.0.1:9222/devtools/page/1"
        );
        assert_eq!(
            rewrite_container_url_to_public("ftp://host.docker.internal/file"),
            "ftp://127.0.0.1/file"
        );
        // URL-parser normalization, matching TS `new URL` behavior: exotic
        // IPv4 forms and percent-encoded hosts resolve to loopback, and a
        // default port is dropped on serialize.
        assert_eq!(
            rewrite_public_url_for_container("http://2130706433:3000/"),
            "http://host.docker.internal:3000/"
        );
        assert_eq!(
            rewrite_public_url_for_container("http://0x7f.0.0.1:3000/"),
            "http://host.docker.internal:3000/"
        );
        assert_eq!(
            rewrite_public_url_for_container("http://%6cocalhost:3000/"),
            "http://host.docker.internal:3000/"
        );
        assert_eq!(
            rewrite_public_url_for_container("http://LOCALHOST:80/x"),
            "http://host.docker.internal/x"
        );
        assert_eq!(
            rewrite_public_url_for_container("http://localhost./x"),
            "http://localhost./x"
        );
    }

    #[test]
    fn standalone_launch_uses_configured_channel_and_positive_timeout() {
        let env = |key: &str| match key {
            "BROWSER_CHANNEL" => Some("chrome".to_string()),
            "BROWSER_LAUNCH_TIMEOUT_MS" => Some("1200".to_string()),
            _ => None,
        };
        let strategies = standalone_launch_strategies(env, true);
        assert_eq!(strategies[0].channel.as_deref(), Some("chrome"));
        assert_eq!(strategies[0].timeout_ms, 1200);
        let invalid = |key: &str| match key {
            "BROWSER_LAUNCH_TIMEOUT_MS" => Some("0".to_string()),
            _ => None,
        };
        assert_eq!(launch_timeout_ms(invalid), DEFAULT_LAUNCH_TIMEOUT_MS);
    }

    #[test]
    fn target_parsing_uses_js_whitespace_at_bom_and_nel() {
        // JS trim strips a leading BOM but not NEL; Rust `str::trim` did the
        // reverse, so BOM-prefixed targets were rejected and NEL-prefixed
        // ones accepted where TS semantics apply.
        let bom = parse_browser_target(&json!({"target": "\u{feff}standalone"}), true).unwrap();
        assert_eq!(bom.kind, BrowserTargetKind::Standalone);
        assert!(parse_browser_target(&json!({"target": "\u{85}standalone"}), true).is_err());
        let remote = parse_browser_target(
            &json!({"target": "remote", "nodeId": "\u{feff}desktop-1\u{feff}"}),
            true,
        )
        .unwrap();
        assert_eq!(remote.node_id.as_deref(), Some("desktop-1"));
        // An internal BOM is JS whitespace and rejected; an internal NEL is a
        // control character and still rejected by the control check.
        assert!(
            parse_browser_target(
                &json!({"target": "remote", "nodeId": "desk\u{feff}top"}),
                true
            )
            .is_err()
        );
        assert!(
            parse_browser_target(
                &json!({"target": "remote", "nodeId": "desk\u{85}top"}),
                true
            )
            .is_err()
        );
        // The 128 bound counts UTF-16 units like JS `.length`: 64 astral
        // characters (128 units, 256 bytes) pass, 65 (130 units) do not.
        let within = "\u{1f600}".repeat(64);
        assert!(parse_browser_target(&json!({"target": "remote", "nodeId": within}), true).is_ok());
        let beyond = "\u{1f600}".repeat(65);
        assert!(
            parse_browser_target(&json!({"target": "remote", "nodeId": beyond}), true).is_err()
        );
    }
}
