//! Linux transient systemd scope isolation for agent provider subprocesses.
//!
//! Mirrors `packages/gateway/src/providers/provider-isolation.ts`: every ACP
//! agent session and ACP terminal spawned under a systemd-managed gateway runs
//! in its own bounded transient `.scope` under `jait-agents.slice`, keeping
//! heavy agent builds (`cargo`, `rustc`, `vitest`, etc.) out of
//! `jait-gateway.service`'s cgroup.

use std::path::Path;
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use crate::text::js_trim;

pub const SYSTEMD_RUN_PATH: &str = "/usr/bin/systemd-run";
pub const SYSTEMCTL_PATH: &str = "/usr/bin/systemctl";
pub const DEFAULT_AGENT_SLICE: &str = "jait-agents.slice";
pub const DEFAULT_AGENT_MEMORY_HIGH: &str = "4G";
pub const DEFAULT_AGENT_MEMORY_MAX: &str = "6G";
pub const DEFAULT_AGENT_SWAP_MAX: &str = "1G";
const DEFAULT_AGENT_TIMEOUT_STOP: &str = "5s";

static SCOPE_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentIsolationKind {
    Agent,
    Probe,
    Terminal,
}

impl AgentIsolationKind {
    fn prefix(self) -> &'static str {
        match self {
            Self::Agent => "jait-agent-",
            Self::Probe => "jait-agent-probe-",
            Self::Terminal => "jait-acp-terminal-",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentSpawnSpec {
    pub command: String,
    pub args: Vec<String>,
    pub scope_unit: Option<String>,
}

/// Generate a unique scope key segment for processes without a caller-supplied
/// session identifier.
pub fn unique_scope_key(prefix: &str) -> String {
    let seq = SCOPE_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    format!("{prefix}-{pid}-{seq}")
}

fn valid_memory_value(raw: Option<String>, fallback: &str) -> String {
    let Some(raw) = raw else {
        return fallback.to_string();
    };
    let value = js_trim(&raw);
    let bytes = value.as_bytes();
    let (body, suffix) = match bytes.split_last() {
        Some((last, rest)) if !last.is_ascii_digit() => (rest, Some(*last)),
        _ => (bytes, None),
    };
    let suffix_ok = match suffix {
        None => true,
        Some(ch) => matches!(
            ch,
            b'K' | b'M' | b'G' | b'T' | b'P' | b'E' | b'k' | b'm' | b'g' | b't' | b'p' | b'e'
        ),
    };
    if suffix_ok && !body.is_empty() && body.iter().all(u8::is_ascii_digit) {
        value.to_string()
    } else {
        fallback.to_string()
    }
}

fn is_valid_unit_chars(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'@' | b'.' | b'-'))
}

fn valid_slice_name(raw: Option<String>, fallback: &str) -> String {
    let Some(raw) = raw else {
        return fallback.to_string();
    };
    let value = js_trim(&raw);
    let base = value.strip_suffix(".slice");
    let valid = base.is_some_and(|prefix| {
        !prefix.is_empty()
            && prefix
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
    });
    if valid {
        value.to_string()
    } else {
        fallback.to_string()
    }
}

fn resolve_gateway_service_unit(raw: Option<String>) -> Option<String> {
    let raw = raw?;
    let trimmed = js_trim(&raw);
    if !is_valid_unit_chars(trimmed) {
        return None;
    }
    if trimmed.ends_with(".service") {
        Some(trimmed.to_string())
    } else {
        Some(format!("{trimmed}.service"))
    }
}

fn sanitize_unit_segment(value: &str, max_len: usize) -> String {
    let cleaned: String = value
        .encode_utf16()
        .map(|unit| {
            let ch = char::from_u32(u32::from(unit)).unwrap_or('-');
            if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '.' | '-') {
                ch
            } else {
                '-'
            }
        })
        .collect();
    let trimmed = cleaned.trim_matches('-');
    let segment = if trimmed.is_empty() {
        "unknown"
    } else {
        trimmed
    };
    segment.chars().take(max_len).collect()
}

pub fn resolve_agent_spawn_spec(
    command: &str,
    args: &[String],
    scope_key: &str,
    kind: AgentIsolationKind,
) -> AgentSpawnSpec {
    resolve_agent_spawn_spec_with(
        command,
        args,
        scope_key,
        kind,
        std::env::consts::OS,
        Path::new(SYSTEMD_RUN_PATH).exists(),
        &|key| std::env::var(key).ok(),
    )
}

pub fn resolve_agent_spawn_spec_with(
    command: &str,
    args: &[String],
    scope_key: &str,
    kind: AgentIsolationKind,
    platform: &str,
    systemd_run_available: bool,
    env: &dyn Fn(&str) -> Option<String>,
) -> AgentSpawnSpec {
    let direct = || AgentSpawnSpec {
        command: command.to_string(),
        args: args.to_vec(),
        scope_unit: None,
    };
    if platform != "linux" || !systemd_run_available {
        return direct();
    }
    let isolation = env("JAIT_AGENT_ISOLATION");
    if isolation.as_deref() == Some("0") {
        return direct();
    }
    let jait_unit = env("JAIT_UNIT");
    let enabled =
        isolation.as_deref() == Some("1") || jait_unit.as_deref().is_some_and(|v| !v.is_empty());
    if !enabled {
        return direct();
    }

    let safe_key = sanitize_unit_segment(scope_key, 180);
    let scope_unit = format!("{}{safe_key}.scope", kind.prefix());
    let slice = valid_slice_name(env("JAIT_AGENT_SLICE"), DEFAULT_AGENT_SLICE);
    let memory_high = valid_memory_value(env("JAIT_AGENT_MEMORY_HIGH"), DEFAULT_AGENT_MEMORY_HIGH);
    let memory_max = valid_memory_value(env("JAIT_AGENT_MEMORY_MAX"), DEFAULT_AGENT_MEMORY_MAX);
    let swap_max = valid_memory_value(env("JAIT_AGENT_SWAP_MAX"), DEFAULT_AGENT_SWAP_MAX);
    let part_of = resolve_gateway_service_unit(jait_unit);

    let mut wrapped_args = vec![
        "--user".to_string(),
        "--scope".to_string(),
        "--quiet".to_string(),
        "--collect".to_string(),
        format!("--slice={slice}"),
        format!("--unit={scope_unit}"),
        "--property=OOMPolicy=kill".to_string(),
        format!("--property=TimeoutStopSec={DEFAULT_AGENT_TIMEOUT_STOP}"),
        format!("--property=MemoryHigh={memory_high}"),
        format!("--property=MemoryMax={memory_max}"),
        format!("--property=MemorySwapMax={swap_max}"),
    ];
    if let Some(unit) = part_of {
        wrapped_args.push(format!("--property=PartOf={unit}"));
    }
    wrapped_args.push("--".to_string());
    wrapped_args.push(command.to_string());
    wrapped_args.extend(args.iter().cloned());

    AgentSpawnSpec {
        command: SYSTEMD_RUN_PATH.to_string(),
        args: wrapped_args,
        scope_unit: Some(scope_unit),
    }
}

fn scope_to_stop(scope_unit: Option<&str>) -> Option<&str> {
    if std::env::consts::OS != "linux" || !Path::new(SYSTEMCTL_PATH).exists() {
        return None;
    }
    scope_unit.filter(|unit| unit.ends_with(".scope") && is_valid_unit_chars(unit))
}

/// Request non-blocking teardown of a transient agent scope so descendants that
/// entered a separate session/process group are also stopped.
pub fn stop_agent_scope(scope_unit: Option<&str>) {
    let Some(unit) = scope_to_stop(scope_unit) else {
        return;
    };
    let _ = std::process::Command::new(SYSTEMCTL_PATH)
        .args(["--user", "stop", "--no-block", unit])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

/// Wait briefly for systemd to stop the session scope and its descendants.
pub async fn stop_agent_scope_and_wait(scope_unit: Option<&str>) {
    let Some(unit) = scope_to_stop(scope_unit) else {
        return;
    };
    let mut stop = tokio::process::Command::new(SYSTEMCTL_PATH);
    stop.args(["--user", "stop", unit])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let _ = tokio::time::timeout(Duration::from_secs(10), stop.status()).await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn env_lookup(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let map: BTreeMap<String, String> = pairs
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect();
        move |key| map.get(key).cloned()
    }

    #[test]
    fn isolates_service_owned_linux_agent_in_dedicated_slice_and_scope() {
        let spec = resolve_agent_spawn_spec_with(
            "/home/jakob/.local/bin/agy",
            &["acp".to_string()],
            "antigravity/sess:1",
            AgentIsolationKind::Agent,
            "linux",
            true,
            &env_lookup(&[("JAIT_UNIT", "jait-gateway")]),
        );

        assert_eq!(spec.command, SYSTEMD_RUN_PATH);
        assert_eq!(
            spec.scope_unit.as_deref(),
            Some("jait-agent-antigravity-sess-1.scope")
        );
        assert_eq!(
            spec.args,
            vec![
                "--user",
                "--scope",
                "--quiet",
                "--collect",
                "--slice=jait-agents.slice",
                "--unit=jait-agent-antigravity-sess-1.scope",
                "--property=OOMPolicy=kill",
                "--property=TimeoutStopSec=5s",
                "--property=MemoryHigh=4G",
                "--property=MemoryMax=6G",
                "--property=MemorySwapMax=1G",
                "--property=PartOf=jait-gateway.service",
                "--",
                "/home/jakob/.local/bin/agy",
                "acp",
            ]
        );
    }

    #[test]
    fn skips_isolation_when_disabled_or_not_service_owned() {
        let direct = resolve_agent_spawn_spec_with(
            "codex",
            &["acp".to_string()],
            "codex-1",
            AgentIsolationKind::Agent,
            "linux",
            true,
            &env_lookup(&[]),
        );
        assert_eq!(direct.command, "codex");
        assert_eq!(direct.scope_unit, None);

        let disabled = resolve_agent_spawn_spec_with(
            "codex",
            &["acp".to_string()],
            "codex-1",
            AgentIsolationKind::Agent,
            "linux",
            true,
            &env_lookup(&[("JAIT_UNIT", "jait-gateway"), ("JAIT_AGENT_ISOLATION", "0")]),
        );
        assert_eq!(disabled.command, "codex");
        assert_eq!(disabled.scope_unit, None);

        let unavailable = resolve_agent_spawn_spec_with(
            "codex",
            &["acp".to_string()],
            "codex-1",
            AgentIsolationKind::Agent,
            "linux",
            false,
            &env_lookup(&[("JAIT_AGENT_ISOLATION", "1")]),
        );
        assert_eq!(unavailable.command, "codex");
        assert_eq!(unavailable.args, vec!["acp"]);
        assert_eq!(unavailable.scope_unit, None);
    }

    #[test]
    fn validates_memory_and_slice_overrides() {
        let valid = resolve_agent_spawn_spec_with(
            "codex",
            &[],
            "codex-2",
            AgentIsolationKind::Probe,
            "linux",
            true,
            &env_lookup(&[
                ("JAIT_AGENT_ISOLATION", "1"),
                ("JAIT_AGENT_SLICE", "custom-agents.slice"),
                ("JAIT_AGENT_MEMORY_HIGH", "6G"),
                ("JAIT_AGENT_MEMORY_MAX", "8G"),
                ("JAIT_AGENT_SWAP_MAX", "0"),
            ]),
        );
        assert!(
            valid
                .args
                .iter()
                .any(|a| a == "--slice=custom-agents.slice")
        );
        assert!(valid.args.iter().any(|a| a == "--property=MemoryHigh=6G"));
        assert!(valid.args.iter().any(|a| a == "--property=MemoryMax=8G"));
        assert!(valid.args.iter().any(|a| a == "--property=MemorySwapMax=0"));
        assert_eq!(
            valid.scope_unit.as_deref(),
            Some("jait-agent-probe-codex-2.scope")
        );

        let injected = resolve_agent_spawn_spec_with(
            "codex",
            &[],
            "codex-3",
            AgentIsolationKind::Terminal,
            "linux",
            true,
            &env_lookup(&[
                ("JAIT_AGENT_ISOLATION", "1"),
                ("JAIT_UNIT", "not a service unit"),
                ("JAIT_AGENT_SLICE", "bad;slice"),
                ("JAIT_AGENT_MEMORY_MAX", "8G --property=Delegate=yes"),
            ]),
        );
        assert!(
            injected
                .args
                .iter()
                .any(|a| a == "--slice=jait-agents.slice")
        );
        assert!(injected.args.iter().any(|a| a == "--property=MemoryMax=6G"));
        assert!(
            !injected
                .args
                .iter()
                .any(|arg| arg.starts_with("--property=PartOf="))
        );
        assert_eq!(
            injected.scope_unit.as_deref(),
            Some("jait-acp-terminal-codex-3.scope")
        );
    }

    #[test]
    fn scope_teardown_rejects_non_scope_names_before_invoking_systemctl() {
        for name in [
            None,
            Some(""),
            Some("fixture.service"),
            Some("fixture/other.scope"),
            Some("bad name.scope"),
            Some("fixture.scope\n"),
            Some("name;other.scope"),
        ] {
            assert_eq!(scope_to_stop(name), None);
        }
        let valid = Some("jait-acp-terminal-job@1.scope");
        let supported = cfg!(target_os = "linux") && Path::new(SYSTEMCTL_PATH).exists();
        assert_eq!(scope_to_stop(valid), if supported { valid } else { None });
    }

    #[test]
    fn probe_and_terminal_scopes_keep_literal_arguments_and_reference_code_units() {
        let args = ["--literal=two words".to_owned(), "x@y".to_owned()];
        for (kind, key, expected) in [
            (
                AgentIsolationKind::Probe,
                "   ",
                "jait-agent-probe-unknown.scope",
            ),
            (
                AgentIsolationKind::Terminal,
                "x😀y",
                "jait-acp-terminal-x--y.scope",
            ),
        ] {
            let env = env_lookup(&[
                ("JAIT_UNIT", "gateway.service"),
                ("JAIT_AGENT_MEMORY_HIGH", "\u{feff}75m\u{feff}"),
            ]);
            let spec = resolve_agent_spawn_spec_with(
                "/opt/agent provider",
                &args,
                key,
                kind,
                "linux",
                true,
                &env,
            );
            assert_eq!(spec.scope_unit.as_deref(), Some(expected));
            assert!(
                spec.args
                    .iter()
                    .any(|arg| arg == "--property=MemoryHigh=75m")
            );
            assert!(
                spec.args
                    .iter()
                    .any(|arg| arg == "--property=PartOf=gateway.service")
            );
            assert!(spec.args.ends_with(&[
                "--".into(),
                "/opt/agent provider".into(),
                args[0].clone(),
                args[1].clone()
            ]));
        }
    }

    #[test]
    fn skips_systemd_isolation_on_non_linux_platforms() {
        for platform in ["macos", "windows"] {
            let spec = resolve_agent_spawn_spec_with(
                "codex",
                &["acp".to_string()],
                "codex-nonlinux",
                AgentIsolationKind::Agent,
                platform,
                true,
                &env_lookup(&[("JAIT_UNIT", "jait-gateway"), ("JAIT_AGENT_ISOLATION", "1")]),
            );
            assert_eq!(spec.command, "codex", "{platform}");
            assert_eq!(spec.args, vec!["acp"], "{platform}");
            assert_eq!(spec.scope_unit, None, "{platform}");
        }
    }
}
