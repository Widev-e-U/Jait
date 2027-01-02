//! Policy and admission for owner-enrolled machines. Discovery and live
//! telemetry never confer permission to run a task or use a credential.
pub(crate) mod store;
#[cfg(test)]
pub(crate) mod tests;

use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, net::IpAddr};

pub(crate) const MAX_AGE_MS: i64 = 120_000;
pub(crate) const MAX_MACHINES: i64 = 256;
pub(crate) const LOGIN: &str = "machine-ssh";
pub(crate) const ADMIN: &str = "machine-sudo";
pub(crate) const CHECK_TOOLS: &[&str] = &[
    "git",
    "cargo",
    "rustc",
    "bun",
    "node",
    "npm",
    "pnpm",
    "python3",
    "go",
    "docker",
    "cmake",
    "make",
    "java",
    "dotnet",
    "chromium",
    "firefox",
    "xvfb-run",
    "xauth",
    "systemctl",
    "systemd-run",
    "sudo",
];
pub(crate) type Error = Box<dyn std::error::Error + Send + Sync>;

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub(crate) enum Target {
    Gateway,
    Node {
        node_id: String,
    },
    Ssh {
        host: String,
        port: u16,
        username: String,
        host_key: String,
        password_login: bool,
        #[serde(default)]
        windows: bool,
    },
}

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Task {
    pub name: String,
    pub command: String,
    #[serde(default)]
    pub requires: Vec<String>,
    #[serde(default)]
    pub desktop: bool,
}

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Policy {
    pub enabled: bool,
    pub slots: u16,
    pub reserve_cpu: u16,
    pub reserve_memory_mib: u64,
    pub reserve_disk_mib: u64,
    pub cpu: u16,
    pub memory_mib: u64,
    pub disk_mib: u64,
    pub timeout_seconds: u32,
    pub isolated: bool,
    #[serde(default)]
    pub strict_limits: bool,
    #[serde(default)]
    pub allow_commands: bool,
    #[serde(default)]
    pub tasks: Vec<Task>,
    pub service: Option<String>,
    #[serde(default)]
    pub auto_recover: bool,
}

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Config {
    pub name: String,
    pub project_id: String,
    pub directory: String,
    pub target: Target,
    pub policy: Policy,
}

/// Secrets have no serialization or debug implementation. They are never
/// fields of Config, which can be persisted and shown to the owner.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Enrollment {
    pub id: Option<String>,
    pub version: Option<String>,
    pub config: Config,
    /// Owner-only snapshot of a live paired connection. Never persisted.
    pub connection_id: Option<String>,
    pub login_password: Option<String>,
    pub admin_password: Option<String>,
    #[serde(default)]
    pub use_saved_login: bool,
    #[serde(default)]
    pub clear_admin: bool,
}

pub(crate) fn label(value: &str, max: usize) -> bool {
    !value.is_empty()
        && value.len() <= max
        && value.trim() == value
        && !value.chars().any(char::is_control)
}
fn identifier(value: &str, max: usize) -> bool {
    label(value, max)
        && value.as_bytes()[0].is_ascii_alphanumeric()
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
}

pub(crate) fn valid_unit(unit: &str) -> bool {
    unit.strip_suffix(".service")
        .is_some_and(|base| identifier(base, 100))
}

pub(crate) fn valid_secret(value: &str) -> bool {
    !value.is_empty() && value.len() <= 1024 && !value.contains(['\0', '\r', '\n'])
}

pub(crate) fn permitted_ip(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(v) => {
            !(v.is_loopback()
                || v.is_link_local()
                || v.is_multicast()
                || v.is_broadcast()
                || v.octets()[0] == 0
                || v.octets()[0] >= 240
                || v.octets() == [100, 100, 100, 200])
        }
        IpAddr::V6(v) => {
            !(v.is_unspecified()
                || v.is_loopback()
                || v.is_unicast_link_local()
                || v.is_multicast()
                || v.segments()[..6] == [0; 6])
        }
    }
}

fn valid_host(host: &str) -> bool {
    if let Ok(ip) = host.parse() {
        return permitted_ip(ip);
    }
    host.len() <= 253
        && !host.eq_ignore_ascii_case("localhost")
        && host
            .split('.')
            .all(|part| identifier(part, 63) && !part.ends_with('-') && !part.contains('_'))
}

pub(crate) fn valid_account(username: &str, host: &str, port: u16) -> bool {
    port > 0 && identifier(username, 64) && valid_host(host)
}

fn valid_host_key(key: &str) -> bool {
    let Some((kind, data)) = key.split_once(' ') else {
        return false;
    };
    if !matches!(
        kind,
        "ssh-ed25519"
            | "ecdsa-sha2-nistp256"
            | "ecdsa-sha2-nistp384"
            | "ecdsa-sha2-nistp521"
            | "ssh-rsa"
    ) || data.len() > 4096
    {
        return false;
    }
    let Ok(bytes) = STANDARD.decode(data) else {
        return false;
    };
    // Require one complete OpenSSH public-key record. OpenSSH itself
    // verifies the pinned public key during the handshake.
    fn field<'a>(input: &mut &'a [u8]) -> Option<&'a [u8]> {
        let size = u32::from_be_bytes(input.get(..4)?.try_into().ok()?) as usize;
        let (field, rest) = input.get(4..)?.split_at_checked(size)?;
        *input = rest;
        Some(field)
    }
    let mut record = bytes.as_slice();
    if field(&mut record) != Some(kind.as_bytes()) {
        return false;
    }
    let valid = match kind {
        "ssh-ed25519" => field(&mut record).is_some_and(|k| k.len() == 32),
        "ssh-rsa" => {
            field(&mut record).is_some_and(|e| !e.is_empty())
                && field(&mut record).is_some_and(|n| !n.is_empty())
        }
        _ => {
            let curve = kind.trim_start_matches("ecdsa-sha2-");
            field(&mut record) == Some(curve.as_bytes())
                && field(&mut record).is_some_and(|key| !key.is_empty())
        }
    };
    valid && record.is_empty()
}

pub(crate) fn valid_command(value: &str) -> bool {
    label(value, 4096)
}

pub(crate) fn valid_directory(path: &str, windows: bool) -> bool {
    if !label(path, 2048) {
        return false;
    }
    let tail = if windows {
        if path.len() < 4
            || !path.as_bytes()[0].is_ascii_alphabetic()
            || path.as_bytes()[1] != b':'
            || !matches!(path.as_bytes()[2], b'\\' | b'/')
        {
            return false;
        }
        &path[3..]
    } else {
        let Some(tail) = path.strip_prefix('/') else {
            return false;
        };
        tail
    };
    tail.split(['/', '\\']).all(|part| {
        let normalized = part.to_ascii_lowercase();
        !matches!(
            normalized.as_str(),
            "" | "." | ".." | ".ssh" | ".git" | ".aws" | ".azure" | ".gnupg" | ".jait"
        ) && !normalized.starts_with(".env")
            && (!windows
                || (!part.ends_with([' ', '.'])
                    && !part.contains([':', '"', '<', '>', '|', '*', '?'])))
    })
}

impl Target {
    /// Share reservations for the same destination across project mappings.
    pub fn resource(&self) -> String {
        match self {
            Self::Gateway => "gateway".into(),
            Self::Node { node_id } => format!("node:{node_id}"),
            Self::Ssh { host, port, .. } => {
                let key = host
                    .parse::<IpAddr>()
                    .map(|ip| ip.to_canonical().to_string())
                    .unwrap_or_else(|_| host.to_ascii_lowercase());
                format!("ssh:{key}:{port}")
            }
        }
    }

    pub fn login_key(&self) -> Option<String> {
        match self {
            Self::Ssh {
                host,
                port,
                username,
                password_login: true,
                ..
            } => Some(format!("{username}@{host}:{port}")),
            _ => None,
        }
    }

    pub fn validate(&self) -> Result<(), &'static str> {
        match self {
            Self::Gateway => Ok(()),
            Self::Node { node_id } if label(node_id, 256) && node_id != "gateway" => Ok(()),
            Self::Node { .. } => Err("Choose a paired node."),
            Self::Ssh {
                host,
                port,
                username,
                host_key,
                ..
            } => {
                if !valid_account(username, host, *port) || username.eq_ignore_ascii_case("root") {
                    return Err("Use a non-root account and a valid SSH host and port.");
                }
                if !valid_host_key(host_key) {
                    return Err(
                        "Enter the verified SSH host public key as its type and base64 value.",
                    );
                }
                Ok(())
            }
        }
    }
}

impl Enrollment {
    pub fn validate(&self) -> Result<(), &'static str> {
        let c = &self.config;
        c.target.validate()?;
        if self.connection_id.is_some() && !matches!(c.target, Target::Node { .. }) {
            return Err("Select the paired node again.");
        }
        if self.id.is_some() != self.version.is_some()
            || !label(&c.name, 96)
            || !label(&c.project_id, 256)
            || !label(&c.directory, 2048)
        {
            return Err("Check the machine name, project and checkout folder.");
        }
        let p = &c.policy;
        if !(1..=32).contains(&p.slots)
            || !(1..=1024).contains(&p.cpu)
            || p.reserve_cpu > 1024
            || !(64..=16_777_216).contains(&p.memory_mib)
            || !(1..=1_073_741_824).contains(&p.disk_mib)
            || p.reserve_memory_mib > 16_777_216
            || p.reserve_disk_mib > 1_073_741_824
            || !(5..=86400).contains(&p.timeout_seconds)
        {
            return Err("Check the worker slots, resource budgets and time limit.");
        }
        if p.service.as_deref().is_some_and(|v| !valid_unit(v))
            || (p.auto_recover && p.service.is_none())
        {
            return Err("Choose one systemd service ending in .service for recovery.");
        }
        if self
            .login_password
            .iter()
            .chain(self.admin_password.iter())
            .any(|s| !valid_secret(s))
            || (self.admin_password.is_some() && self.clear_admin)
            || (self.use_saved_login && self.login_password.is_some())
            || ((self.use_saved_login || self.login_password.is_some())
                && c.target.login_key().is_none())
        {
            return Err("Choose one login method and enter single-line passwords only.");
        }
        if p.tasks.len() > 24 {
            return Err("A machine can have up to 24 approved tasks.");
        }
        let mut names = BTreeSet::new();
        for task in &p.tasks {
            if !identifier(&task.name, 48)
                || !names.insert(&task.name)
                || !valid_command(&task.command)
                || task.requires.len() > CHECK_TOOLS.len()
                || !task
                    .requires
                    .iter()
                    .all(|t| CHECK_TOOLS.contains(&t.as_str()))
            {
                return Err("Use unique task names, single-line commands and supported tools.");
            }
            if !crate::security::consent_executor::machine_routine_allowed(&task.command) {
                return Err(
                    "Use individual review for elevated, irreversible or outgoing commands.",
                );
            }
        }
        Ok(())
    }
}

#[derive(Clone, Deserialize, Serialize, Default)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Health {
    pub platform: String,
    pub cpu: u16,
    pub load_milli: u64,
    pub memory_mib: u64,
    pub disk_mib: u64,
    #[serde(default)]
    pub disk_total_mib: u64,
    pub free_percent: u8,
    pub tools: Vec<String>,
    pub revision: Option<String>,
    pub service_state: Option<String>,
    pub strict_limits: bool,
    pub reclaimed: u32,
}

pub(crate) fn valid_revision(revision: &str) -> bool {
    matches!(revision.len(), 40 | 64) && revision.bytes().all(|c| c.is_ascii_hexdigit())
}

impl Health {
    pub fn valid(&self) -> bool {
        matches!(self.platform.as_str(), "linux" | "macos" | "windows")
            && (1..=16384).contains(&self.cpu)
            && self.free_percent <= 100
            && self.tools.len() <= CHECK_TOOLS.len()
            && self.tools.iter().all(|t| CHECK_TOOLS.contains(&t.as_str()))
            && self.revision.as_deref().is_none_or(valid_revision)
            && self.service_state.as_deref().is_none_or(|s| {
                matches!(
                    s,
                    "active" | "inactive" | "failed" | "unknown" | "activating" | "deactivating"
                )
            })
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Reserved {
    pub jobs: u32,
    pub cpu: u32,
    pub memory_mib: u64,
    pub disk_mib: u64,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Doctor {
    pub checked_at: i64,
    pub health: Option<Health>,
    pub issue: Option<String>,
    pub failures: u32,
    pub restart_attempts: u8,
    pub last_restart: i64,
    pub recovery: Option<String>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Machine {
    pub id: String,
    pub version: String,
    pub config: Config,
    pub project_root: String,
    pub pairing: Option<String>,
    pub uses_admin_password: bool,
    pub doctor: Doctor,
}

impl Machine {
    /// A probe is advisory. Reserve and revalidate on the same connection
    /// before dispatch. Free capacity may include resources a new job has
    /// reserved but hasn't yet consumed, so account for all current leases.
    pub fn score(
        &self,
        now: i64,
        busy: &Reserved,
        task: Option<&Task>,
        revision: Option<&str>,
    ) -> Result<u64, &'static str> {
        let p = &self.config.policy;
        if !p.enabled {
            return Err("Paused");
        }
        let h = self.doctor.health.as_ref().ok_or("Health check required")?;
        if !(0..MAX_AGE_MS).contains(&now.saturating_sub(self.doctor.checked_at)) {
            return Err("Health check is stale");
        }
        if p.service.is_some() && h.service_state.as_deref() != Some("active") {
            return Err("Protected service is not running");
        }
        if p.isolated && h.revision.is_none() {
            return Err("Disposable work needs a Git checkout");
        }
        if revision.is_some_and(|s| h.revision.as_deref() != Some(s)) {
            return Err("Checkout revision differs");
        }
        if p.strict_limits && !h.strict_limits {
            return Err("Systemd resource limits unavailable");
        }
        if let Some(task) = task {
            if task.requires.iter().any(|t| !h.tools.contains(t)) {
                return Err("Missing required tool");
            }
            if task.desktop
                && (h.platform != "linux"
                    || ["xvfb-run", "xauth"]
                        .iter()
                        .any(|t| !h.tools.iter().any(|s| s == t)))
            {
                return Err("Private display unavailable");
            }
        }
        if busy.jobs >= u32::from(p.slots) {
            return Err("All slots in use");
        }
        let available_cpu = u32::from(h.cpu).saturating_sub(u32::from(p.reserve_cpu));
        let cpu = available_cpu.saturating_sub(busy.cpu);
        // Load includes running jobs, while reservations include jobs yet to
        // start. Use the larger of those estimates rather than adding them.
        if cpu < u32::from(p.cpu)
            || h.load_milli / 1000 + u64::from(p.cpu) > u64::from(available_cpu)
        {
            return Err("CPU reserve reached");
        }
        let ram = h
            .memory_mib
            .saturating_sub(p.reserve_memory_mib)
            .saturating_sub(busy.memory_mib);
        if ram < p.memory_mib {
            return Err("Memory reserve reached");
        }
        let floor = h.disk_total_mib.saturating_mul(15).div_ceil(100);
        let disk = h
            .disk_mib
            .saturating_sub(p.reserve_disk_mib.max(floor))
            .saturating_sub(busy.disk_mib);
        if disk < p.disk_mib || h.free_percent < 15 {
            return Err("Disk reserve reached");
        }
        let more = (u64::from(cpu) / u64::from(p.cpu))
            .min(ram / p.memory_mib)
            .min(disk / p.disk_mib)
            .min(u64::from(u32::from(p.slots) - busy.jobs));
        let idle = (u64::from(available_cpu) * 1000 - h.load_milli) / u64::from(available_cpu);
        Ok(more * 10000 + idle * 5 + u64::from(h.free_percent))
    }

    pub fn task(&self, name: &str) -> Option<&Task> {
        self.config.policy.tasks.iter().find(|t| t.name == name)
    }
    pub fn auto_restart_due(&self, now: i64) -> bool {
        let d = &self.doctor;
        self.config.policy.enabled
            && self.config.policy.auto_recover
            && self.config.policy.service.is_some()
            && d.restart_attempts < 2
            && now.saturating_sub(d.last_restart) >= 600_000
            && d.health.as_ref().and_then(|h| h.service_state.as_deref()) == Some("failed")
    }
}

/// The owner can request installation of one known package set. Agents
/// cannot request installations or supply any privileged command text.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Profile {
    Basics,
    Rust,
    Desktop,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "operation", rename_all = "camelCase", deny_unknown_fields)]
pub(crate) enum Maintenance {
    Restart { unit: String },
    Prepare { profile: Profile },
}

impl Maintenance {
    pub fn argv(&self, password: bool) -> Result<Vec<String>, &'static str> {
        let mut args = vec![
            "/usr/bin/sudo",
            "-k",
            if password { "-S" } else { "-n" },
            "-p",
            "",
            "--",
        ];
        match self {
            Self::Restart { unit } => {
                if !valid_unit(unit) {
                    return Err("Invalid system service");
                }
                args.extend([
                    "/usr/bin/systemctl",
                    "--no-ask-password",
                    "restart",
                    "--",
                    unit.as_str(),
                ]);
            }
            Self::Prepare { profile } => {
                args.extend([
                    "/usr/bin/apt-get",
                    "--yes",
                    "--no-remove",
                    "--no-install-recommends",
                    "install",
                ]);
                args.extend_from_slice(match profile {
                    Profile::Basics => &["python3", "git", "ca-certificates", "build-essential"],
                    Profile::Rust => &[
                        "cargo",
                        "rustc",
                        "build-essential",
                        "pkg-config",
                        "libssl-dev",
                    ],
                    Profile::Desktop => &["xvfb", "xauth", "x11-utils", "fonts-dejavu-core"],
                });
            }
        }
        Ok(args.into_iter().map(str::to_owned).collect())
    }

    pub fn seconds(&self) -> u64 {
        match self {
            Self::Restart { .. } => 45,
            Self::Prepare { .. } => 900,
        }
    }
}
