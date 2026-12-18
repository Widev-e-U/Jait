//! Read-only native doctor. Runtime supplies captured host configuration and exact
//! effect grants. Nothing discovers HOME, loads .env, installs packages or repairs
//! state. Public JSON retains the TypeScript doctor wire shape; observation and
//! remediation facts are native metadata, not extra wire statuses.
use crate::{
    execution::process_runner::{
        CapturedProcessResult, ProcessCancellation, ProcessPool, ProcessRequest,
    },
    runtime::blocking::BlockingLane,
    services::{
        code_graph::{
            engine::{ExecOutput, Executor, GraphError, path_join},
            runtime::{GraphifyRuntime, RuntimeStatus, runtime_paths},
        },
        project_search::{Error as FileError, ProjectRoot},
    },
    text::js_trim,
};
use futures_util::future::BoxFuture;
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Component, Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::time::Instant;

pub const PROCESS_OUTPUT_LIMIT: usize = 4096;
pub const HEALTH_BODY_LIMIT: usize = 65536;
pub const CHECK_TIMEOUT: Duration = Duration::from_secs(3);
pub const REPORT_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum DoctorStatus {
    Pass,
    Warn,
    Fail,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Observation {
    Observed,
    Skipped,
    Unknown,
    Error,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProbeIssue {
    pub observation: Observation,
    pub code: &'static str,
}
impl ProbeIssue {
    fn skipped(code: &'static str) -> Self {
        Self {
            observation: Observation::Skipped,
            code,
        }
    }
    fn unknown(code: &'static str) -> Self {
        Self {
            observation: Observation::Unknown,
            code,
        }
    }
    fn error(code: &'static str) -> Self {
        Self {
            observation: Observation::Error,
            code,
        }
    }
}
/// Facts for a future separately authorized repair workflow. No executable plan
/// or repair capability is carried by this read-only module.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Remediation {
    pub code: &'static str,
    pub requires_repair_authority: bool,
    pub requires_rollback: bool,
}
#[derive(Clone, Debug, Serialize)]
pub struct DoctorCheck {
    pub id: String,
    pub label: String,
    pub status: DoctorStatus,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fix: Option<String>,
    #[serde(skip)]
    pub observation: Observation,
    #[serde(skip)]
    pub issue_code: Option<&'static str>,
    #[serde(skip)]
    pub remediation: Option<Remediation>,
}
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DoctorResult {
    pub checks: Vec<DoctorCheck>,
    pub ok: bool,
    pub warning_count: usize,
    pub failure_count: usize,
}
#[derive(Clone, Debug, Serialize)]
pub struct DoctorDiagnosticCheck {
    pub id: String,
    pub label: String,
    pub status: DoctorStatus,
    pub summary: String,
    pub details: Vec<String>,
}
#[derive(Clone, Debug, Serialize)]
pub struct DoctorCounts {
    pub pass: usize,
    pub warn: usize,
    pub fail: usize,
}
#[derive(Clone, Debug, Serialize)]
pub struct DoctorDiagnosticReport {
    pub checks: Vec<DoctorDiagnosticCheck>,
    pub ok: bool,
    pub counts: DoctorCounts,
}
impl DoctorResult {
    pub fn diagnostics(&self) -> DoctorDiagnosticReport {
        DoctorDiagnosticReport {
            checks: self
                .checks
                .iter()
                .map(|c| DoctorDiagnosticCheck {
                    id: c.id.clone(),
                    label: c.label.clone(),
                    status: c.status,
                    summary: c.message.clone(),
                    details: c.fix.iter().cloned().collect(),
                })
                .collect(),
            ok: self.ok,
            counts: DoctorCounts {
                pass: self
                    .checks
                    .iter()
                    .filter(|c| c.status == DoctorStatus::Pass)
                    .count(),
                warn: self.warning_count,
                fail: self.failure_count,
            },
        }
    }
    pub fn exit_code(&self) -> i32 {
        if self.ok { 0 } else { 1 }
    }
    /// Banner/config preamble belongs to the shared CLI registration owner.
    pub fn render(&self) -> String {
        let mut output = String::new();
        for check in &self.checks {
            let marker = match check.status {
                DoctorStatus::Pass => "PASS",
                DoctorStatus::Warn => "WARN",
                DoctorStatus::Fail => "FAIL",
            };
            output.push_str(&format!(
                "  [{marker}] {}: {}\n",
                check.label, check.message
            ));
            if let Some(fix) = &check.fix {
                output.push_str(&format!("         {fix}\n"));
            }
        }
        let counts = self.diagnostics().counts;
        output.push_str(&format!(
            "\n  Summary: {} passed, {} warnings, {} failed\n  Result:  {}\n\n",
            counts.pass,
            counts.warn,
            counts.fail,
            if self.ok { "ok" } else { "issues found" }
        ));
        output
    }
}

/// All host defaults are captured by the embedding CLI, never by doctor.
#[derive(Clone, Debug)]
pub struct DoctorConfig {
    pub cwd: PathBuf,
    pub jait_dir: PathBuf,
    pub env_path: Option<PathBuf>,
    pub port: Option<String>,
    pub env_port: Option<String>,
    pub min_node_version: String,
    /// Absolute JS module filename used only for require.resolve's search origin.
    pub module_origin: PathBuf,
    pub windows: bool,
}
impl DoctorConfig {
    pub fn validate(&self) -> Result<(), ProbeIssue> {
        for path in [&self.cwd, &self.jait_dir, &self.module_origin] {
            if !valid_absolute(path) {
                return Err(ProbeIssue::error("invalid-host-path"));
            }
        }
        if self
            .env_path
            .as_ref()
            .is_some_and(|p| p.to_str().is_none_or(|p| !valid_text(p, 4096)))
            || !valid_text(&self.min_node_version, 128)
            || self
                .port
                .iter()
                .chain(self.env_port.iter())
                .any(|v| !valid_text(v, 128))
        {
            return Err(ProbeIssue::error("invalid-host-configuration"));
        }
        Ok(())
    }
    fn port_text(&self) -> &str {
        self.port
            .as_deref()
            .or(self.env_port.as_deref())
            .unwrap_or("8000")
    }
    fn absolute(&self, path: &Path) -> PathBuf {
        if path.is_absolute() {
            PathBuf::from(path_join(&[&path.to_string_lossy()]))
        } else {
            PathBuf::from(path_join(&[
                &self.cwd.to_string_lossy(),
                &path.to_string_lossy(),
            ]))
        }
    }
}
pub fn resolve_doctor_env_candidates(config: &DoctorConfig) -> Vec<PathBuf> {
    config
        .env_path
        .iter()
        .filter(|p| !p.as_os_str().is_empty())
        .cloned()
        .chain([config.cwd.join(".env"), config.jait_dir.join(".env")])
        .collect()
}
fn valid_text(text: &str, limit: usize) -> bool {
    text.len() <= limit && !text.chars().any(char::is_control)
}
fn valid_absolute(path: &Path) -> bool {
    path.is_absolute()
        && path.to_str().is_some_and(|p| valid_text(p, 4096))
        && !path
            .components()
            .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum DoctorProbe {
    NodeVersion,
    Bun,
    Playwright,
    Codex,
    Claude,
    GraphifyVersion,
}
#[derive(Clone)]
pub struct ProbeContext {
    pub deadline: Instant,
    pub cancellation: ProcessCancellation,
}
impl ProbeContext {
    fn remaining(&self) -> Result<Duration, ProbeIssue> {
        if self.cancellation.is_cancelled() {
            return Err(ProbeIssue::skipped("cancelled"));
        }
        self.deadline
            .checked_duration_since(Instant::now())
            .filter(|d| !d.is_zero())
            .ok_or_else(|| ProbeIssue::unknown("deadline-exceeded"))
    }
}
/// Implementations must scope effects before execution. Futures may be dropped on
/// cancellation/deadline. Results must not contain environment or raw error text.
pub trait DoctorEffects: Send + Sync {
    fn exists<'a>(
        &'a self,
        path: &'a Path,
        context: ProbeContext,
    ) -> BoxFuture<'a, Result<bool, ProbeIssue>>;
    fn process(
        &self,
        probe: DoctorProbe,
        context: ProbeContext,
    ) -> BoxFuture<'_, Result<CapturedProcessResult, ProbeIssue>>;
    fn graphify(&self, context: ProbeContext) -> BoxFuture<'_, Result<RuntimeStatus, ProbeIssue>>;
    fn health(&self, port: u16, context: ProbeContext) -> BoxFuture<'_, Result<bool, ProbeIssue>>;
}
async fn bounded<T>(
    context: &ProbeContext,
    future: impl std::future::Future<Output = Result<T, ProbeIssue>>,
) -> Result<T, ProbeIssue> {
    let duration = context.remaining()?.min(CHECK_TIMEOUT);
    tokio::select! {
        biased;
        _ = context.cancellation.wait_cancelled() => Err(ProbeIssue::skipped("cancelled")),
        result = tokio::time::timeout(duration, future) => result.unwrap_or_else(|_| Err(ProbeIssue::unknown("deadline-exceeded"))),
    }
}
fn check(
    id: &str,
    label: &str,
    status: DoctorStatus,
    message: String,
    fix: Option<(&'static str, String)>,
) -> DoctorCheck {
    let remediation = fix.as_ref().map(|(code, _)| Remediation {
        code,
        requires_repair_authority: true,
        requires_rollback: true,
    });
    DoctorCheck {
        id: id.into(),
        label: label.into(),
        status,
        message,
        fix: fix.map(|(_, text)| text),
        observation: Observation::Observed,
        issue_code: None,
        remediation,
    }
}
fn incomplete(id: &str, label: &str, issue: ProbeIssue) -> DoctorCheck {
    let mut c = check(
        id,
        label,
        DoctorStatus::Warn,
        format!("{:?}: {}", issue.observation, issue.code),
        None,
    );
    c.observation = issue.observation;
    c.issue_code = Some(issue.code);
    c
}
fn process_output(result: &CapturedProcessResult) -> Result<(), ProbeIssue> {
    if result.cancelled {
        Err(ProbeIssue::skipped("cancelled"))
    } else if result.timed_out {
        Err(ProbeIssue::unknown("process-timeout"))
    } else if result.truncated
        || result.stdout.len().saturating_add(result.stderr.len()) > PROCESS_OUTPUT_LIMIT
    {
        Err(ProbeIssue::unknown("process-output-limit"))
    } else if result.exit_code.is_none() {
        Err(ProbeIssue::error("process-signal"))
    } else {
        Ok(())
    }
}

pub async fn run_doctor(
    config: &DoctorConfig,
    effects: &dyn DoctorEffects,
    cancellation: ProcessCancellation,
) -> Result<DoctorResult, ProbeIssue> {
    config.validate()?;
    let context = ProbeContext {
        deadline: Instant::now() + REPORT_TIMEOUT,
        cancellation,
    };
    let mut checks = Vec::with_capacity(10);
    let mut found = None;
    let mut env_issue = None;
    for candidate in resolve_doctor_env_candidates(config) {
        match bounded(
            &context,
            effects.exists(&config.absolute(&candidate), context.clone()),
        )
        .await
        {
            Ok(true) => {
                found = Some(candidate);
                break;
            }
            Ok(false) => {}
            Err(issue) => {
                env_issue = Some(issue);
                break;
            }
        }
    }
    checks.push(if let Some(path) = found {
        check(
            "env-file",
            "Environment file",
            DoctorStatus::Pass,
            format!("Loaded from {}", path.display()),
            None,
        )
    } else if let Some(issue) = env_issue {
        incomplete("env-file", "Environment file", issue)
    } else if let Some(path) = config
        .env_path
        .as_ref()
        .filter(|p| !p.as_os_str().is_empty())
    {
        check(
            "env-file",
            "Environment file",
            DoctorStatus::Fail,
            format!("Configured env file was not found: {}", path.display()),
            Some((
                "env-configured-missing",
                "Create the specified env file or point --env at the correct location.".into(),
            )),
        )
    } else {
        check(
            "env-file",
            "Environment file",
            DoctorStatus::Warn,
            "No .env file found in the current project or ~/.jait".into(),
            Some((
                "env-missing",
                "Create .env in the project root or ~/.jait/.env.".into(),
            )),
        )
    });

    for (id, label, path, missing, fix, code) in [
        (
            "jait-dir",
            "Jait home",
            config.jait_dir.clone(),
            format!("{} does not exist yet", config.jait_dir.display()),
            "Start Jait once to initialize ~/.jait.",
            "state-directory-missing",
        ),
        (
            "database",
            "Gateway database",
            config.jait_dir.join("data/jait.db"),
            format!(
                "Database not found at {}",
                config.jait_dir.join("data/jait.db").display()
            ),
            "Start the gateway once so it creates ~/.jait/data/jait.db.",
            "database-missing",
        ),
    ] {
        checks.push(
            match bounded(&context, effects.exists(&path, context.clone())).await {
                Ok(true) => check(
                    id,
                    label,
                    DoctorStatus::Pass,
                    format!("Found {}", path.display()),
                    None,
                ),
                Ok(false) => check(
                    id,
                    label,
                    DoctorStatus::Warn,
                    missing,
                    Some((code, fix.into())),
                ),
                Err(issue) => incomplete(id, label, issue),
            },
        );
    }
    checks.push(
        match bounded(
            &context,
            effects.process(DoctorProbe::NodeVersion, context.clone()),
        )
        .await
        {
            Ok(result) => match node_version(&result) {
                Ok(version) => {
                    let pass = compare_semver(&version, &config.min_node_version)
                        != std::cmp::Ordering::Less;
                    check(
                        "node-version",
                        "Node.js version",
                        if pass {
                            DoctorStatus::Pass
                        } else {
                            DoctorStatus::Fail
                        },
                        if pass {
                            format!("{version} satisfies >= {}", config.min_node_version)
                        } else {
                            format!(
                                "{version} is below the required >= {}",
                                config.min_node_version
                            )
                        },
                        if pass {
                            None
                        } else {
                            Some((
                                "node-upgrade",
                                format!("Upgrade Node.js to {} or newer.", config.min_node_version),
                            ))
                        },
                    )
                }
                Err(issue) => incomplete("node-version", "Node.js version", issue),
            },
            Err(issue) if issue.code == "executable-not-found" => check(
                "node-version",
                "Node.js version",
                DoctorStatus::Fail,
                "Node.js is not available at the configured executable".into(),
                Some((
                    "node-install",
                    format!("Install Node.js {} or newer.", config.min_node_version),
                )),
            ),
            Err(issue) => incomplete("node-version", "Node.js version", issue),
        },
    );
    checks.push(
        availability(
            effects,
            &context,
            DoctorProbe::Bun,
            "bun",
            "Bun runtime",
            "bun",
            "Install Bun if you plan to run the monorepo dev workflow locally.",
            "bun-install",
        )
        .await,
    );
    checks.push(
        availability(
            effects,
            &context,
            DoctorProbe::Playwright,
            "playwright",
            "Playwright package",
            "playwright",
            "Run the project install so browser tooling is available.",
            "playwright-install",
        )
        .await,
    );
    checks.push(match bounded(&context, effects.graphify(context.clone())).await {
        Ok(status) => if status.ready {
            check("graphify-runtime", "Graphify runtime", DoctorStatus::Pass, format!("{} at {}", safe_line(status.version.as_deref().unwrap_or("ready")), safe_line(&status.command)), None)
        } else {
            check("graphify-runtime", "Graphify runtime", DoctorStatus::Fail, safe_line(status.error.as_deref().unwrap_or("Graphify is unavailable")), Some(("graphify-provision", "Start Jait to provision Graphify automatically. Python 3.10+ with venv and pip is required.".into())))
        },
        Err(issue) => incomplete("graphify-runtime", "Graphify runtime", issue),
    });
    for (probe, id, command) in [
        (DoctorProbe::Codex, "codex", "codex"),
        (DoctorProbe::Claude, "claude-code", "claude"),
    ] {
        checks.push(
            availability(
                effects,
                &context,
                probe,
                &format!("provider-{id}"),
                &format!("{id} CLI"),
                command,
                &format!("Install and configure {id} if you want to use that provider."),
                if probe == DoctorProbe::Codex {
                    "codex-install"
                } else {
                    "claude-install"
                },
            )
            .await,
        );
    }
    checks.push(if let Some(port) = parse_port(config.port_text()) {
        match bounded(&context, effects.health(port, context.clone())).await {
            Ok(healthy) => check(
                "gateway-health",
                "Gateway health",
                if healthy {
                    DoctorStatus::Pass
                } else {
                    DoctorStatus::Warn
                },
                if healthy {
                    format!("Gateway responded on http://127.0.0.1:{port}/health")
                } else {
                    format!("No gateway responded on http://127.0.0.1:{port}/health")
                },
                if healthy {
                    None
                } else {
                    Some((
                        "gateway-start",
                        "Run `jait start` or check the configured port.".into(),
                    ))
                },
            ),
            Err(issue) => incomplete("gateway-health", "Gateway health", issue),
        }
    } else {
        check(
            "gateway-health",
            "Gateway health",
            DoctorStatus::Fail,
            format!("Invalid port: {}", config.port_text()),
            Some(("port-invalid", "Pass a numeric --port value.".into())),
        )
    });
    let failure_count = checks
        .iter()
        .filter(|c| c.status == DoctorStatus::Fail)
        .count();
    let warning_count = checks
        .iter()
        .filter(|c| c.status == DoctorStatus::Warn)
        .count();
    Ok(DoctorResult {
        checks,
        ok: failure_count == 0,
        failure_count,
        warning_count,
    })
}

pub async fn run_doctor_diagnostics(
    config: &DoctorConfig,
    effects: &dyn DoctorEffects,
    cancellation: ProcessCancellation,
) -> Result<DoctorDiagnosticReport, ProbeIssue> {
    Ok(run_doctor(config, effects, cancellation)
        .await?
        .diagnostics())
}

#[allow(clippy::too_many_arguments)]
async fn availability(
    effects: &dyn DoctorEffects,
    context: &ProbeContext,
    probe: DoctorProbe,
    id: &str,
    label: &str,
    command: &str,
    fix: &str,
    code: &'static str,
) -> DoctorCheck {
    match bounded(context, effects.process(probe, context.clone())).await {
        Ok(result) => {
            if let Err(issue) = process_output(&result) {
                return incomplete(id, label, issue);
            }
            let available = match result.exit_code {
                Some(0) => true,
                Some(1) => false,
                _ => return incomplete(id, label, ProbeIssue::error("probe-exit-error")),
            };
            let message = if probe == DoctorProbe::Playwright {
                if available {
                    "playwright dependency is resolvable".into()
                } else {
                    "playwright dependency is not resolvable".into()
                }
            } else {
                format!(
                    "{command} is {}available on PATH",
                    if available { "" } else { "not " }
                )
            };
            check(
                id,
                label,
                if available {
                    DoctorStatus::Pass
                } else {
                    DoctorStatus::Warn
                },
                message,
                if available {
                    None
                } else {
                    Some((code, fix.into()))
                },
            )
        }
        Err(issue) => incomplete(id, label, issue),
    }
}
fn node_version(result: &CapturedProcessResult) -> Result<String, ProbeIssue> {
    process_output(result)?;
    if result.exit_code != Some(0) {
        return Err(ProbeIssue::error("node-probe-exit"));
    }
    let raw = std::str::from_utf8(&result.stdout)
        .map_err(|_| ProbeIssue::error("node-version-encoding"))?;
    let version = js_trim(raw);
    let core = version.split(['-', '+']).next().unwrap_or("");
    let parts: Vec<_> = core.strip_prefix('v').unwrap_or(core).split('.').collect();
    if version.len() > 256
        || !version
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'+'))
        || parts.len() != 3
        || parts
            .iter()
            .any(|p| p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()))
    {
        return Err(ProbeIssue::unknown("node-version-malformed"));
    }
    Ok(version.into())
}
fn decimal_prefix(text: &str) -> f64 {
    let text = js_trim(text);
    let (sign, rest) = if let Some(s) = text.strip_prefix('-') {
        (-1.0, s)
    } else {
        (1.0, text.strip_prefix('+').unwrap_or(text))
    };
    let mut n = 0.0;
    for digit in rest.bytes().take_while(|b| b.is_ascii_digit()) {
        n = n * 10.0 + f64::from(digit - b'0');
    }
    sign * n
}
fn compare_semver(left: &str, right: &str) -> std::cmp::Ordering {
    let left: Vec<_> = left
        .strip_prefix('v')
        .unwrap_or(left)
        .split('.')
        .map(decimal_prefix)
        .collect();
    let right: Vec<_> = right
        .strip_prefix('v')
        .unwrap_or(right)
        .split('.')
        .map(decimal_prefix)
        .collect();
    for i in 0..left.len().max(right.len()) {
        let order = left
            .get(i)
            .unwrap_or(&0.0)
            .partial_cmp(right.get(i).unwrap_or(&0.0))
            .unwrap_or(std::cmp::Ordering::Equal);
        if order != std::cmp::Ordering::Equal {
            return order;
        }
    }
    std::cmp::Ordering::Equal
}
/// JS parseInt(..., 10) prefix compatibility; network ports additionally require
/// the socket range (the old helper could throw for values above 65535).
fn parse_port(text: &str) -> Option<u16> {
    let n = decimal_prefix(text);
    if n >= 1.0 && n <= u16::MAX as f64 {
        Some(n as u16)
    } else {
        None
    }
}
fn safe_line(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).take(512).collect()
}

/// Metadata authority is an exact path mapped onto an already-authorized pinned
/// root. Opening roots belongs to runtime's bounded authorization/capture phase.
#[derive(Clone)]
pub struct MetadataGrant {
    pub root: ProjectRoot,
    pub relative: String,
}
#[derive(Clone)]
pub struct ProcessGrant {
    /// Absolute node, which/where, or Graphify executable, depending on probe.
    pub program: PathBuf,
    pub environment: BTreeMap<String, String>,
}
#[derive(Clone, Default)]
pub struct DoctorScope {
    pub metadata: BTreeMap<PathBuf, MetadataGrant>,
    pub processes: BTreeMap<DoctorProbe, ProcessGrant>,
    pub health_ports: BTreeSet<u16>,
}
#[derive(Clone)]
pub struct NativeDoctorEffects {
    config: DoctorConfig,
    scope: DoctorScope,
    processes: ProcessPool,
    files: BlockingLane,
    http: reqwest::Client,
}
impl NativeDoctorEffects {
    /// Shared pools come from runtime; no per-doctor worker/service pool.
    pub fn new(
        config: DoctorConfig,
        scope: DoctorScope,
        processes: ProcessPool,
        files: BlockingLane,
    ) -> Result<Self, ProbeIssue> {
        config.validate()?;
        if config.windows != cfg!(windows) {
            return Err(ProbeIssue::unknown("foreign-platform"));
        }
        if scope.metadata.len() > 5
            || scope.processes.len() > 6
            || scope.health_ports.len() > 1
            || scope.health_ports.contains(&0)
        {
            return Err(ProbeIssue::error("scope-limit"));
        }
        let expected: BTreeSet<_> = resolve_doctor_env_candidates(&config)
            .iter()
            .map(|p| config.absolute(p))
            .chain([
                config.jait_dir.clone(),
                config.jait_dir.join("data/jait.db"),
            ])
            .collect();
        for (path, grant) in &scope.metadata {
            if !expected.contains(path)
                || !valid_absolute(path)
                || grant.relative.len() > 4096
                || Path::new(&grant.relative)
                    .components()
                    .any(|c| !matches!(c, Component::Normal(_)))
                || grant.root.path().join(&grant.relative) != *path
            {
                return Err(ProbeIssue::error("metadata-scope-mismatch"));
            }
        }
        for grant in scope.processes.values() {
            if !valid_absolute(&grant.program)
                || grant.environment.iter().any(|(k, v)| {
                    !matches!(
                        k.as_str(),
                        "PATH" | "PATHEXT" | "SystemRoot" | "SYSTEMROOT" | "WINDIR"
                    ) || !valid_text(v, 16384)
                })
            {
                return Err(ProbeIssue::error("process-scope-invalid"));
            }
        }
        if scope
            .health_ports
            .iter()
            .any(|p| Some(*p) != parse_port(config.port_text()))
        {
            return Err(ProbeIssue::error("health-scope-mismatch"));
        }
        let http = reqwest::Client::builder()
            .no_gzip()
            .no_brotli()
            .no_deflate()
            .no_zstd()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(CHECK_TIMEOUT)
            .timeout(CHECK_TIMEOUT)
            .build()
            .map_err(|_| ProbeIssue::error("health-client"))?;
        Ok(Self {
            config,
            scope,
            processes,
            files,
            http,
        })
    }
    pub async fn diagnose(
        &self,
        cancellation: ProcessCancellation,
    ) -> Result<DoctorResult, ProbeIssue> {
        run_doctor(&self.config, self, cancellation).await
    }

    fn request(
        &self,
        probe: DoctorProbe,
        context: &ProbeContext,
    ) -> Result<ProcessRequest, ProbeIssue> {
        let grant = self
            .scope
            .processes
            .get(&probe)
            .ok_or_else(|| ProbeIssue::skipped("process-not-authorized"))?;
        let args: Vec<String> = match probe {
            DoctorProbe::NodeVersion | DoctorProbe::GraphifyVersion => vec!["--version".into()],
            DoctorProbe::Bun => vec!["bun".into()],
            DoctorProbe::Codex => vec!["codex".into()],
            DoctorProbe::Claude => vec!["claude".into()],
            DoctorProbe::Playwright => vec!["--input-type=commonjs".into(), "-e".into(),
                "try { require('node:module').createRequire(process.argv[1]).resolve('playwright'); } catch (e) { process.exitCode = e.code === 'MODULE_NOT_FOUND' ? 1 : 2; }".into(),
                self.config.module_origin.to_string_lossy().into_owned()],
        };
        Ok(ProcessRequest {
            argv: std::iter::once(grant.program.to_string_lossy().into_owned())
                .chain(args)
                .collect(),
            cwd: self.config.cwd.clone(),
            environment: grant.environment.clone().into_iter().collect(),
            input: None,
            timeout: context.remaining()?.min(CHECK_TIMEOUT),
            output_limit: PROCESS_OUTPUT_LIMIT,
        })
    }
}
impl DoctorEffects for NativeDoctorEffects {
    fn exists<'a>(
        &'a self,
        path: &'a Path,
        context: ProbeContext,
    ) -> BoxFuture<'a, Result<bool, ProbeIssue>> {
        Box::pin(async move {
            context.remaining()?;
            let grant = self
                .scope
                .metadata
                .get(path)
                .cloned()
                .ok_or_else(|| ProbeIssue::skipped("metadata-not-authorized"))?;
            // The canonical descriptor-relative reader denies symlink ancestors,
            // pins the root identity and uses nonblocking opens for special files.
            let work = self.files.run(move || {
                grant.root.check_identity()?;
                grant.root.metadata(&grant.relative)
            });
            let result = bounded(&context, async {
                work.await
                    .map_err(|_| ProbeIssue::unknown("filesystem-capacity"))
            })
            .await?;
            match result {
                Ok(metadata) if metadata.is_file() || metadata.is_dir() => Ok(true),
                Ok(_) => Err(ProbeIssue::unknown("special-file")),
                Err(FileError::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
                Err(FileError::Unsupported) => {
                    Err(ProbeIssue::unknown("filesystem-platform-unsupported"))
                }
                Err(FileError::Io(e)) if e.kind() == std::io::ErrorKind::Unsupported => {
                    Err(ProbeIssue::unknown("filesystem-platform-unsupported"))
                }
                Err(FileError::RootChanged) => Err(ProbeIssue::error("filesystem-root-changed")),
                Err(_) => Err(ProbeIssue::error("filesystem-check-error")),
            }
        })
    }
    fn process(
        &self,
        probe: DoctorProbe,
        context: ProbeContext,
    ) -> BoxFuture<'_, Result<CapturedProcessResult, ProbeIssue>> {
        Box::pin(async move {
            let request = self.request(probe, &context)?;
            self.processes
                .run_captured(request, context.cancellation)
                .await
                .map_err(|e| match e.kind() {
                    std::io::ErrorKind::NotFound => ProbeIssue::unknown("executable-not-found"),
                    std::io::ErrorKind::WouldBlock => ProbeIssue::unknown("process-capacity"),
                    _ => ProbeIssue::error("process-execution-error"),
                })
        })
    }
    fn graphify(&self, context: ProbeContext) -> BoxFuture<'_, Result<RuntimeStatus, ProbeIssue>> {
        Box::pin(async move {
            let grant = self
                .scope
                .processes
                .get(&DoctorProbe::GraphifyVersion)
                .ok_or_else(|| ProbeIssue::skipped("process-not-authorized"))?;
            let command = grant.program.to_string_lossy().into_owned();
            let managed_path =
                runtime_paths(&self.config.jait_dir.to_string_lossy(), self.config.windows)
                    .command_path;
            let result = match self.process(DoctorProbe::GraphifyVersion, context).await {
                Ok(result) => result,
                Err(issue) if issue.code == "executable-not-found" => {
                    return Ok(RuntimeStatus {
                        ready: false,
                        managed: command == managed_path,
                        command,
                        version: None,
                        expected_version: crate::services::code_graph::runtime::PACKAGE_VERSION
                            .into(),
                        error: Some("Graphify is unavailable".into()),
                    });
                }
                Err(issue) => return Err(issue),
            };
            process_output(&result)?;
            let stdout = std::str::from_utf8(&result.stdout)
                .map_err(|_| ProbeIssue::unknown("graphify-version-encoding"))?
                .to_owned();
            let stderr = std::str::from_utf8(&result.stderr)
                .map_err(|_| ProbeIssue::unknown("graphify-version-encoding"))?
                .to_owned();
            let mut env = BTreeMap::new();
            if command != managed_path {
                env.insert("JAIT_GRAPHIFY_COMMAND".into(), command.clone());
            }
            // Reuse canonical pinned-version interpretation. This adapter can only
            // replay this one read-only probe, never provision or invoke ensure.
            let execute: Executor = Arc::new(move |request| {
                let result = result.clone();
                let command = command.clone();
                let stdout = stdout.clone();
                let stderr = stderr.clone();
                Box::pin(async move {
                    if request.command != command
                        || request.args != ["--version"]
                        || result.exit_code != Some(0)
                    {
                        return Err(GraphError::error("Graphify version probe failed"));
                    }
                    Ok(ExecOutput { stdout, stderr })
                })
            });
            let mut runtime = GraphifyRuntime::new(
                self.config.jait_dir.to_string_lossy().into_owned(),
                env,
                execute,
            );
            runtime.windows = self.config.windows;
            Ok(runtime.inspect().await)
        })
    }
    fn health(&self, port: u16, context: ProbeContext) -> BoxFuture<'_, Result<bool, ProbeIssue>> {
        Box::pin(async move {
            bounded(&context, async {
                context.remaining()?;
                if !self.scope.health_ports.contains(&port) {
                    return Err(ProbeIssue::skipped("health-not-authorized"));
                }
                let request = self
                    .http
                    .get(format!("http://127.0.0.1:{port}/health"))
                    .timeout(context.remaining()?.min(CHECK_TIMEOUT));
                let mut response = match request.send().await {
                    Ok(response) => response,
                    Err(e) if e.is_connect() => return Ok(false),
                    Err(e) if e.is_timeout() => return Err(ProbeIssue::unknown("health-timeout")),
                    Err(_) => return Err(ProbeIssue::error("health-transport-error")),
                };
                // Never follow a redirect, including to another loopback port.
                if response.status().is_redirection() {
                    return Err(ProbeIssue::unknown("health-redirect"));
                }
                if response
                    .content_length()
                    .is_some_and(|n| n > HEALTH_BODY_LIMIT as u64)
                {
                    return Err(ProbeIssue::unknown("health-body-limit"));
                }
                let mut body = Vec::new();
                while let Some(chunk) = response
                    .chunk()
                    .await
                    .map_err(|_| ProbeIssue::error("health-body-error"))?
                {
                    if chunk.len() > HEALTH_BODY_LIMIT - body.len() {
                        return Err(ProbeIssue::unknown("health-body-limit"));
                    }
                    body.extend_from_slice(&chunk);
                }
                let value: serde_json::Value = serde_json::from_slice(&body)
                    .map_err(|_| ProbeIssue::unknown("health-invalid-json"))?;
                // Original CLI tests JSON truthiness, not HTTP status or {ok:true}.
                Ok(match value {
                    serde_json::Value::Null => false,
                    serde_json::Value::Bool(v) => v,
                    serde_json::Value::Number(n) => n.as_f64().is_some_and(|n| n != 0.0),
                    serde_json::Value::String(s) => !s.is_empty(),
                    _ => true,
                })
            })
            .await
        })
    }
}

// ── CLI dispatch (`packages/gateway/bin/jait.mjs`) ──────────────────────────
//
// `bin/jait.mjs` is two things: a process supervisor (start/stop/status/daemon,
// pid files, systemd) and an argument router. Only the router is native
// behaviour with no host coupling, so it is ported here as a pure function.
// The supervisor half (`startManagedGateway`, `daemonInstall`, `healthCheck`
// socket polling, `.env` loading, `dist/index.js` import) stays with the
// embedding host: it spawns `node`, owns pid files and talks to systemd, none
// of which belongs in a library module. `CliCommand` therefore returns the
// *decision* — including the exact TypeScript ordering quirks — and the host
// performs the effect.
//
// Ordering facts preserved from the module, because each one is observable:
//   * `status`, `start`, `stop`, `update`, `reset`, `doctor` are matched on
//     `argv[0]` only, before any global flag parsing.
//   * `start --help` wins over every other `start` handling, then
//     `start --foreground` re-enters the global parser with the subcommand and
//     the `--foreground` token removed (so `jait start --foreground --bogus`
//     reports `Unknown option`, not `Invalid start option`).
//   * `doctor` is *deferred*: `.env` is loaded first, so the doctor command is
//     returned after the global loop accepts the remaining arguments.
//   * `daemon` is matched before the global loop, so `jait daemon logs --help`
//     never prints help.
//   * A flag only consumes its value when the next token exists and is not
//     empty (JavaScript truthiness), otherwise it falls through to the
//     "unknown option" branch.

const CLI_HELP_HINT: &str = "Run 'jait --help' for usage information.";
const DAEMON_COMMANDS: &str = "Available: install, uninstall, start, stop, restart, status, logs";

/// Flags shared by every subcommand (`--port`, `--host`, `--env`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CliFlags {
    pub port: Option<String>,
    pub host: Option<String>,
    pub env_path: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DaemonCommand {
    Install,
    Uninstall,
    Start,
    Stop,
    Restart,
    Status,
    Logs,
}

impl DaemonCommand {
    fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "install" => Self::Install,
            "uninstall" => Self::Uninstall,
            "start" => Self::Start,
            "stop" => Self::Stop,
            "restart" => Self::Restart,
            "status" => Self::Status,
            "logs" => Self::Logs,
            _ => return None,
        })
    }
}

/// The routed request. Effects are the host's responsibility.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CliCommand {
    /// `jait status [--port N]` — needs `.env`/`PORT` resolved by the host.
    Status(CliFlags),
    /// `jait start` — install/start the systemd user service (Linux only).
    StartManaged(CliFlags),
    /// `jait start --foreground` — serve in this process.
    StartForeground(CliFlags),
    /// `jait start --help` — start-specific usage, not the global help.
    StartHelp,
    Stop,
    /// `jait update [version] [--port N]` — `version` defaults to `latest`.
    Update {
        version: String,
        port: Option<String>,
    },
    /// `jait update --help`.
    UpdateHelp,
    Reset,
    /// `jait doctor` — deferred until after `.env` loading.
    Doctor(CliFlags),
    Daemon {
        command: DaemonCommand,
        flags: CliFlags,
    },
    /// Default action: print the banner and start the gateway in-process.
    Serve(CliFlags),
    Help,
    Version,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CliParseError {
    InvalidStartOption(String),
    UnknownUpdateOption(String),
    UnexpectedUpdateArgument(String),
    /// `None` means `argv[1]` was absent (`daemon` with no subcommand).
    UnknownDaemonCommand(Option<String>),
    UnknownOption(String),
    UnknownCommand(String),
}

impl CliParseError {
    /// The lines `bin/jait.mjs` writes to stderr before `process.exit(1)`.
    pub fn message(&self) -> String {
        match self {
            Self::InvalidStartOption(arg) => format!("Invalid start option: {arg}"),
            Self::UnknownUpdateOption(arg) => format!("Unknown update option: {arg}"),
            Self::UnexpectedUpdateArgument(arg) => format!("Unexpected update argument: {arg}"),
            Self::UnknownDaemonCommand(name) => format!(
                "Unknown daemon command: {}\n{DAEMON_COMMANDS}",
                name.as_deref().unwrap_or("(none)")
            ),
            Self::UnknownOption(arg) => format!("Unknown option: {arg}\n{CLI_HELP_HINT}"),
            Self::UnknownCommand(arg) => format!("Unknown command: {arg}\n{CLI_HELP_HINT}"),
        }
    }

    pub fn exit_code(&self) -> i32 {
        1
    }
}

/// JavaScript truthiness of a token as used by the module's `&&` guards.
fn present(token: Option<&String>) -> bool {
    token.is_some_and(|token| !token.is_empty())
}

fn is_help(token: &str) -> bool {
    token == "--help" || token == "-h"
}

/// `parseSubcommandFlags`: pull `--port/--host/--env` out of a token run,
/// silently ignoring anything else. Values that look like flags are still
/// accepted here, exactly as in the module.
fn parse_shared_flags(tokens: &[String]) -> CliFlags {
    let mut flags = CliFlags::default();
    let mut i = 0;
    while i < tokens.len() {
        let token = tokens[i].as_str();
        if matches!(token, "--port" | "--host" | "--env") && present(tokens.get(i + 1)) {
            let value = tokens[i + 1].clone();
            match token {
                "--port" => flags.port = Some(value),
                "--host" => flags.host = Some(value),
                _ => flags.env_path = Some(value),
            }
            i += 2;
            continue;
        }
        i += 1;
    }
    flags
}

/// The `for (let i = 0; i < args.length; i++)` global loop.
fn parse_global(
    args: &[String],
    deferred_doctor: bool,
    mut flags: CliFlags,
) -> Result<CliCommand, CliParseError> {
    let mut i = 0;
    while i < args.len() {
        let token = args[i].as_str();
        if is_help(token) {
            return Ok(CliCommand::Help);
        }
        if token == "--version" || token == "-v" {
            return Ok(CliCommand::Version);
        }
        if matches!(token, "--port" | "--host" | "--env") && present(args.get(i + 1)) {
            let value = args[i + 1].clone();
            match token {
                "--port" => flags.port = Some(value),
                "--host" => flags.host = Some(value),
                _ => flags.env_path = Some(value),
            }
            i += 2;
            continue;
        }
        if token.starts_with('-') {
            return Err(CliParseError::UnknownOption(token.to_owned()));
        }
        // Only the leading `doctor` token is excused; anything else here is
        // reported as an unknown command.
        if deferred_doctor && i == 0 && token == "doctor" {
            i += 1;
            continue;
        }
        return Err(CliParseError::UnknownCommand(token.to_owned()));
    }
    Ok(CliCommand::Serve(flags))
}

fn parse_start(args: &[String]) -> Result<CliCommand, CliParseError> {
    if args.iter().any(|arg| is_help(arg)) {
        return Ok(CliCommand::StartHelp);
    }
    let mut i = 1;
    while i < args.len() {
        let token = args[i].as_str();
        let takes_value = matches!(token, "--port" | "--host" | "--env")
            && present(args.get(i + 1))
            && !args[i + 1].starts_with('-');
        if takes_value {
            i += 2;
            continue;
        }
        if token != "--foreground" {
            return Err(CliParseError::InvalidStartOption(token.to_owned()));
        }
        i += 1;
    }
    if !args.iter().any(|arg| arg == "--foreground") {
        return Ok(CliCommand::StartManaged(parse_shared_flags(&args[1..])));
    }
    // The module splices out `start` and the first `--foreground` token, then
    // falls through to the global loop, which re-parses the rest (and now
    // rejects e.g. `--bogus` as an unknown *option*).
    let mut remaining = Vec::with_capacity(args.len().saturating_sub(2));
    let mut removed = false;
    for token in args.iter().skip(1) {
        if !removed && token == "--foreground" {
            removed = true;
            continue;
        }
        remaining.push(token.clone());
    }
    match parse_global(&remaining, false, CliFlags::default())? {
        CliCommand::Serve(flags) => Ok(CliCommand::StartForeground(flags)),
        other => Ok(other),
    }
}

fn parse_update(args: &[String]) -> Result<CliCommand, CliParseError> {
    let mut version = String::from("latest");
    let mut version_provided = false;
    let mut port = None;
    let mut i = 1;
    while i < args.len() {
        let token = args[i].as_str();
        if is_help(token) {
            return Ok(CliCommand::UpdateHelp);
        }
        if token == "--port" && present(args.get(i + 1)) {
            port = Some(args[i + 1].clone());
            i += 2;
            continue;
        }
        if token.starts_with('-') {
            return Err(CliParseError::UnknownUpdateOption(token.to_owned()));
        }
        if version_provided {
            return Err(CliParseError::UnexpectedUpdateArgument(token.to_owned()));
        }
        version = token.to_owned();
        version_provided = true;
        i += 1;
    }
    Ok(CliCommand::Update { version, port })
}

fn parse_daemon(args: &[String]) -> Result<CliCommand, CliParseError> {
    let command = args
        .get(1)
        .and_then(|name| DaemonCommand::parse(name))
        .ok_or_else(|| CliParseError::UnknownDaemonCommand(args.get(1).cloned()))?;
    // `parseSubcommandFlags(2)`: flags are collected from after the subcommand.
    let flags = parse_shared_flags(args.get(2..).unwrap_or_default());
    Ok(CliCommand::Daemon { command, flags })
}

/// Route `process.argv.slice(2)` exactly as `bin/jait.mjs` does.
pub fn parse_cli(args: &[String]) -> Result<CliCommand, CliParseError> {
    match args.first().map(String::as_str) {
        Some("status") => Ok(CliCommand::Status(parse_shared_flags(&args[1..]))),
        Some("start") => parse_start(args),
        Some("stop") => Ok(CliCommand::Stop),
        Some("update") => parse_update(args),
        // `reset` performs no flag parsing at all: extra tokens are ignored.
        Some("reset") => Ok(CliCommand::Reset),
        Some("doctor") => match parse_global(args, true, CliFlags::default())? {
            CliCommand::Serve(flags) => Ok(CliCommand::Doctor(flags)),
            other => Ok(other),
        },
        Some("daemon") => parse_daemon(args),
        _ => parse_global(args, false, CliFlags::default()),
    }
}

#[cfg(test)]
mod cli_dispatch_tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<CliCommand, CliParseError> {
        parse_cli(&args.iter().map(|arg| (*arg).to_owned()).collect::<Vec<_>>())
    }

    fn flags(port: Option<&str>, host: Option<&str>, env: Option<&str>) -> CliFlags {
        CliFlags {
            port: port.map(str::to_owned),
            host: host.map(str::to_owned),
            env_path: env.map(str::to_owned),
        }
    }

    #[test]
    fn cli_dispatch_routes_status_with_subcommand_flags_in_any_position() {
        assert_eq!(
            parse(&["status"]),
            Ok(CliCommand::Status(CliFlags::default()))
        );
        assert_eq!(
            parse(&["status", "--port", "9001", "--host", "127.0.0.1"]),
            Ok(CliCommand::Status(flags(
                Some("9001"),
                Some("127.0.0.1"),
                None
            )))
        );
        // `parseSubcommandFlags` never validates, so `status` swallows junk.
        assert_eq!(
            parse(&["status", "junk", "--env", "/tmp/.env"]),
            Ok(CliCommand::Status(flags(None, None, Some("/tmp/.env"))))
        );
        // `stop` and `reset` ignore everything after the verb.
        assert_eq!(parse(&["stop", "--port", "1"]), Ok(CliCommand::Stop));
        assert_eq!(parse(&["reset", "extra"]), Ok(CliCommand::Reset));
    }

    #[test]
    fn cli_dispatch_start_help_wins_and_reports_start_usage() {
        assert_eq!(parse(&["start", "--help"]), Ok(CliCommand::StartHelp));
        assert_eq!(
            parse(&["start", "--foreground", "-h"]),
            Ok(CliCommand::StartHelp)
        );
    }

    #[test]
    fn cli_dispatch_start_requires_systemd_unless_foreground_is_given() {
        assert_eq!(
            parse(&["start", "--port", "8123", "--env", "/etc/jait.env"]),
            Ok(CliCommand::StartManaged(flags(
                Some("8123"),
                None,
                Some("/etc/jait.env")
            )))
        );
        assert_eq!(
            parse(&["start", "--foreground"]),
            Ok(CliCommand::StartForeground(CliFlags::default()))
        );
    }

    #[test]
    fn cli_dispatch_foreground_reenters_the_global_parser() {
        // The `start` loop (jait.mjs:956-963) rejects everything that is not
        // `--port/--host/--env <value>` or `--foreground` *before* the splice,
        // so even a trailing `--port` without a value is a start-option error
        // rather than a global one.
        assert_eq!(
            parse(&["start", "--foreground", "--bogus"]),
            Err(CliParseError::InvalidStartOption("--bogus".into()))
        );
        assert_eq!(
            parse(&["start", "--foreground", "--port"]),
            Err(CliParseError::InvalidStartOption("--port".into()))
        );
        assert_eq!(
            parse(&["start", "--foreground", "--port", "7000", "--env", "/e"]),
            Ok(CliCommand::StartForeground(flags(
                Some("7000"),
                None,
                Some("/e")
            )))
        );
        // A bare positional never reaches the global parser either: the same
        // `start` loop rejects it, which is why `jait start --foreground extra`
        // fails before `--foreground` is spliced out of `argv`.
        assert_eq!(
            parse(&["start", "--foreground", "extra"]),
            Err(CliParseError::InvalidStartOption("extra".into()))
        );
        // `args[i + 1].startsWith("-")` means a flag-looking value is not taken
        // as the option's argument.
        assert_eq!(
            parse(&["start", "--foreground", "--port", "-5"]),
            Err(CliParseError::InvalidStartOption("--port".into()))
        );
    }

    #[test]
    fn cli_dispatch_rejects_invalid_start_options() {
        assert_eq!(
            parse(&["start", "--watch"]),
            Err(CliParseError::InvalidStartOption("--watch".into()))
        );
        // A flag with no value is not consumed and becomes an invalid option.
        assert_eq!(
            parse(&["start", "--port"]),
            Err(CliParseError::InvalidStartOption("--port".into()))
        );
        // A value that itself looks like a flag is rejected the same way.
        assert_eq!(
            parse(&["start", "--port", "--foreground", "--foreground"]),
            Err(CliParseError::InvalidStartOption("--port".into()))
        );
    }

    #[test]
    fn cli_dispatch_update_defaults_to_latest_and_takes_one_version() {
        assert_eq!(
            parse(&["update"]),
            Ok(CliCommand::Update {
                version: "latest".into(),
                port: None
            })
        );
        assert_eq!(
            parse(&["update", "1.2.3", "--port", "9000"]),
            Ok(CliCommand::Update {
                version: "1.2.3".into(),
                port: Some("9000".into())
            })
        );
        assert_eq!(parse(&["update", "-h"]), Ok(CliCommand::UpdateHelp));
    }

    #[test]
    fn cli_dispatch_update_rejects_a_second_version_and_unknown_flags() {
        assert_eq!(
            parse(&["update", "1.0.0", "2.0.0"]),
            Err(CliParseError::UnexpectedUpdateArgument("2.0.0".into()))
        );
        assert_eq!(
            parse(&["update", "--force"]),
            Err(CliParseError::UnknownUpdateOption("--force".into()))
        );
        assert_eq!(
            parse(&["update", "--port"]),
            Err(CliParseError::UnknownUpdateOption("--port".into()))
        );
    }

    #[test]
    fn cli_dispatch_daemon_subcommands_are_matched_before_global_flags() {
        assert_eq!(
            parse(&["daemon", "install", "--port", "8080"]),
            Ok(CliCommand::Daemon {
                command: DaemonCommand::Install,
                flags: flags(Some("8080"), None, None)
            })
        );
        assert_eq!(
            parse(&["daemon", "logs", "--help"]),
            Ok(CliCommand::Daemon {
                command: DaemonCommand::Logs,
                flags: CliFlags::default()
            })
        );
        let error = parse(&["daemon"]).expect_err("missing daemon subcommand exits 1");
        assert_eq!(error, CliParseError::UnknownDaemonCommand(None));
        assert_eq!(
            error.message(),
            format!("Unknown daemon command: (none)\n{DAEMON_COMMANDS}")
        );
        assert_eq!(
            parse(&["daemon", "nope"]),
            Err(CliParseError::UnknownDaemonCommand(Some("nope".into())))
        );
    }

    #[test]
    fn cli_dispatch_defers_doctor_past_global_flag_parsing() {
        assert_eq!(
            parse(&["doctor"]),
            Ok(CliCommand::Doctor(CliFlags::default()))
        );
        assert_eq!(
            parse(&["doctor", "--port", "8123", "--env", "/tmp/.env"]),
            Ok(CliCommand::Doctor(flags(
                Some("8123"),
                None,
                Some("/tmp/.env")
            )))
        );
        // Global options still short-circuit the deferred doctor.
        assert_eq!(parse(&["doctor", "--help"]), Ok(CliCommand::Help));
        assert_eq!(parse(&["doctor", "-v"]), Ok(CliCommand::Version));
        // Only the leading `doctor` token is excused.
        assert_eq!(
            parse(&["doctor", "extra"]),
            Err(CliParseError::UnknownCommand("extra".into()))
        );
    }

    #[test]
    fn cli_dispatch_defaults_to_serving_in_process() {
        assert_eq!(parse(&[]), Ok(CliCommand::Serve(CliFlags::default())));
        assert_eq!(
            parse(&["--port", "8001", "--host", "0.0.0.0"]),
            Ok(CliCommand::Serve(flags(
                Some("8001"),
                Some("0.0.0.0"),
                None
            )))
        );
        assert_eq!(parse(&["--help"]), Ok(CliCommand::Help));
        assert_eq!(parse(&["-v"]), Ok(CliCommand::Version));
    }

    #[test]
    fn cli_dispatch_reports_unknown_commands_and_options_with_the_help_hint() {
        let command = parse(&["frobnicate"]).expect_err("unknown command");
        assert_eq!(
            command.message(),
            format!("Unknown command: frobnicate\n{CLI_HELP_HINT}")
        );
        let option = parse(&["--watch"]).expect_err("unknown option");
        assert_eq!(
            option.message(),
            format!("Unknown option: --watch\n{CLI_HELP_HINT}")
        );
        // A flag whose value is the empty string is not consumed (JS truthiness),
        // so the flag itself is reported.
        assert_eq!(
            parse(&["--port", ""]),
            Err(CliParseError::UnknownOption("--port".into()))
        );
        assert_eq!(option.exit_code(), 1);
    }
}

#[cfg(test)]
#[path = "cli_doctor_tests.rs"]
mod tests;

/// Build a production read-only doctor scope from captured host facts only.
/// Every metadata entry is pinned to an existing allowed root and every
/// process grant is resolved from the captured PATH with no ambient values.
pub fn doctor_config_from_host(
    env: &crate::cli_host::HostEnv,
    env_flag: Option<&str>,
    port: Option<&str>,
) -> DoctorConfig {
    let mut effective = env.clone();
    let loaded = crate::cli_host::load_env(&mut effective, env_flag);
    let explicit = env_flag
        .filter(|flag| !flag.is_empty())
        .map(|flag| {
            let path = if Path::new(flag).is_absolute() {
                PathBuf::from(flag)
            } else {
                env.cwd.join(flag)
            };
            PathBuf::from(path_join(&[&path.to_string_lossy()]))
        });
    let module_origin = native_module_origin();
    DoctorConfig {
        cwd: env.cwd.clone(),
        jait_dir: env.jait_dir(),
        env_path: explicit.or(loaded),
        port: port.filter(|p| !p.is_empty()).map(str::to_owned),
        env_port: effective.var("PORT").map(str::to_owned),
        min_node_version: "22.18.0".into(),
        module_origin,
        windows: cfg!(windows),
    }
}

fn valid_doctor_host_path(path: &Path) -> bool {
    path.is_absolute()
        && path.parent().is_some()
        && !path
            .components()
            .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
}

fn metadata_grant_for(path: &Path) -> Option<MetadataGrant> {
    if !valid_doctor_host_path(path) {
        return None;
    }
    let normalized = PathBuf::from(path_join(&[&path.to_string_lossy()]));
    if normalized.is_dir() {
        if let Ok(root) = ProjectRoot::open(&normalized) {
            if root.path().join("") == normalized {
                return Some(MetadataGrant {
                    root,
                    relative: String::new(),
                });
            }
        }
    }
    for ancestor in normalized.ancestors().skip(1) {
        if !ancestor.is_dir() {
            continue;
        }
        let Ok(root) = ProjectRoot::open(ancestor) else {
            continue;
        };
        let Ok(relative) = normalized.strip_prefix(root.path()) else {
            continue;
        };
        let Some(relative) = relative.to_str().filter(|r| !r.is_empty()) else {
            continue;
        };
        if relative.len() > 4096
            || Path::new(relative)
                .components()
                .any(|c| !matches!(c, Component::Normal(_)))
            || root.path().join(relative) != normalized
        {
            continue;
        }
        return Some(MetadataGrant {
            root,
            relative: relative.to_owned(),
        });
    }
    None
}

fn native_module_origin() -> PathBuf {
    let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("/jait"));
    for ancestor in exe.ancestors().skip(1) {
        for candidate in [
            ancestor.join("bin/jait.mjs"),
            ancestor.join("node_modules/@jait/gateway/bin/jait.mjs"),
            ancestor.join("packages/gateway/bin/jait.mjs"),
        ] {
            if candidate.is_file() {
                return candidate;
            }
        }
    }
    exe
}

fn resolve_executable(env: &crate::cli_host::HostEnv, name: &str) -> Option<PathBuf> {
    let path_var = env.var("PATH")?;
    let mut names = vec![name.to_owned()];
    if cfg!(windows) && !name.contains('.') {
        let extensions = env
            .var("PATHEXT")
            .unwrap_or(".COM;.EXE;.BAT;.CMD")
            .split(';')
            .filter(|ext| !ext.is_empty() && ext.is_ascii())
            .map(|ext| ext.to_owned());
        names.extend(extensions.map(|ext| format!("{name}{ext}")));
    }
    for dir in std::env::split_paths(std::ffi::OsStr::new(path_var)) {
        let directory = if dir.is_absolute() {
            dir
        } else {
            env.cwd.join(dir)
        };
        for candidate_name in &names {
            let candidate = directory.join(candidate_name);
            let is_executable = candidate.is_file()
                && (!cfg!(unix) || {
                    use std::os::unix::fs::PermissionsExt;
                    candidate
                        .metadata()
                        .map(|m| m.permissions().mode() & 0o111 != 0)
                        .unwrap_or(false)
                });
            if is_executable {
                return Some(
                    std::fs::canonicalize(&candidate).unwrap_or_else(|_| candidate.clone()),
                );
            }
        }
    }
    None
}

fn process_environment(env: &crate::cli_host::HostEnv) -> BTreeMap<String, String> {
    let mut result = BTreeMap::new();
    for key in ["PATH", "PATHEXT", "SystemRoot", "SYSTEMROOT", "WINDIR"] {
        if let Some(value) = env.var(key) {
            if valid_text(value, 16384) {
                result.insert(key.to_owned(), value.to_owned());
            }
        }
    }
    result
}

/// Resolve the six doctor probes to exact, pre-authorized executables.
pub fn doctor_scope_from_host(
    config: &DoctorConfig,
    env: &crate::cli_host::HostEnv,
) -> DoctorScope {
    let mut scope = DoctorScope::default();
    let mut metadata = BTreeSet::new();
    metadata.extend(
        resolve_doctor_env_candidates(config)
            .into_iter()
            .map(|path| config.absolute(&path)),
    );
    metadata.insert(config.jait_dir.clone());
    metadata.insert(config.jait_dir.join("data/jait.db"));
    for path in metadata {
        if let Some(grant) = metadata_grant_for(&path) {
            scope.metadata.insert(path, grant);
        }
    }
    let environment = process_environment(env);
    let grant = |name: &str| {
        resolve_executable(env, name).map(|program| ProcessGrant {
            program,
            environment: environment.clone(),
        })
    };
    if let Some(grant) = grant(if cfg!(windows) { "node.exe" } else { "node" }) {
        scope.processes.insert(DoctorProbe::NodeVersion, grant.clone());
        scope.processes.insert(DoctorProbe::Playwright, grant);
    }
    for (probe, name) in [
        (DoctorProbe::Bun, "bun"),
        (DoctorProbe::Codex, "codex"),
        (DoctorProbe::Claude, "claude"),
        (DoctorProbe::GraphifyVersion, "graphify"),
    ] {
        let executable = if cfg!(windows) {
            format!("{name}.exe")
        } else {
            name.to_owned()
        };
        if let Some(grant) = grant(&executable) {
            scope.processes.insert(probe, grant);
        }
    }
    scope
}

pub async fn run_native_doctor(
    env: &crate::cli_host::HostEnv,
    env_flag: Option<&str>,
    port: Option<&str>,
) -> Result<DoctorResult, ProbeIssue> {
    let config = doctor_config_from_host(env, env_flag, port);
    let scope = doctor_scope_from_host(&config, env);
    let pool = ProcessPool::new(std::num::NonZeroU16::new(2).unwrap());
    let files = BlockingLane::new(std::num::NonZeroU16::new(1).unwrap());
    let effects = NativeDoctorEffects::new(config.clone(), scope, pool, files)?;
    run_doctor(&config, &effects, ProcessCancellation::default()).await
}
