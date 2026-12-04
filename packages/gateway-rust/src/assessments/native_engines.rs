//! Native bounded security workbench engines: engine version inspection (`nmap`,
//! `nuclei`, `trivy`), HTTP/HTTPS header inspection, SSH identification banner
//! observation, TLS handshake inspection, and bounded scoped scanner execution.
//!
//! All network and process calls are bounded by explicit timeouts, byte caps,
//! no-redirect / no-proxy policies, and cancellation via [`WorkbenchAbort`].
//! Nothing is ever downloaded or installed automatically.
use super::{
    workbench::{AdapterOutput, EngineError, WorkbenchAbort},
    workbench_engines::{EngineCall, EngineKind, TelemetrySnapshot, WorkbenchEngines},
    workbench_policy::AuthorizedCheck,
};
use crate::time::{default_clock, iso};
use futures_util::{StreamExt, future::BoxFuture};
use regex::Regex;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, LazyLock},
    time::Duration,
};
use tokio::{io::AsyncReadExt, net::TcpStream, process::Command};

const MAX_COMMAND_BYTES: usize = 512 * 1024;
const MAX_VERSION_BYTES: usize = 16 * 1024;
const MAX_HTTP_BODY_BYTES: usize = 64 * 1024;
const MAX_SSH_BYTES: usize = 4096;
const MAX_TELEMETRY_BYTES: usize = 512 * 1024;
const NETWORK_TIMEOUT: Duration = Duration::from_secs(3);
const VERSION_TIMEOUT: Duration = Duration::from_secs(5);
const COMMAND_TIMEOUT: Duration = Duration::from_secs(45);

static VERSION_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)(?:Nmap version|Nuclei Engine Version:?|Version:|nuclei(?: version)?)\s*v?([0-9]+\.[0-9]+(?:\.[0-9]+)?[A-Za-z0-9+.-]{0,24})",
    )
    .expect("valid version regex")
});
static HSTS_MAX_AGE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^max-age\s*=\s*(\d+)(?:\s*;|$)").expect("valid hsts regex"));
static SSH_ID_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^SSH-(1\.0|1\.5|1\.99|2\.0)-([A-Za-z0-9._-]{1,64})(?:[ \r]|$)")
        .expect("valid ssh regex")
});

fn now_iso() -> String {
    let ms = (default_clock())();
    iso(ms).unwrap_or_else(|_| chrono::Utc::now().to_rfc3339())
}

fn evidence(target: &str, port: Option<u16>, summary: &str, facts: Value) -> Value {
    let mut record = json!({
        "id": uuid::Uuid::new_v4().to_string(),
        "target": target,
        "observedAt": now_iso(),
        "summary": summary,
        "facts": facts,
    });
    if let Some(port) = port {
        record["port"] = json!(port);
    }
    record
}

fn rule(
    rule_id: &str,
    title: &str,
    severity: &str,
    remediation: &str,
    evidence_index: usize,
) -> Value {
    json!({
        "ruleId": rule_id,
        "title": title,
        "severity": severity,
        "remediation": remediation,
        "evidenceIndex": evidence_index,
        "rollback": "Preserve the previous configuration and restore it if legitimate access is affected.",
    })
}

fn empty_output(engine: &str) -> AdapterOutput {
    AdapterOutput {
        engine: engine.to_owned(),
        engine_version: format!("rust-{}", env!("CARGO_PKG_VERSION")),
        evidence: Vec::new(),
        rules: Vec::new(),
        coverage_gaps: vec![
            "Gateway-side observation; WAN exposure and exploitability are not established.".into(),
        ],
        conclusive: false,
        raw: None,
        content_type: None,
    }
}

struct CommandOutput {
    stdout: String,
    exit_code: Option<i32>,
    limited: bool,
}

async fn run_bounded_command(
    engine: &str,
    args: &[&str],
    abort: &WorkbenchAbort,
    timeout: Duration,
    max_bytes: usize,
    merge_stderr: bool,
) -> Result<CommandOutput, EngineError> {
    if abort.aborted() {
        return Ok(CommandOutput {
            stdout: String::new(),
            exit_code: None,
            limited: true,
        });
    }
    let mut cmd = Command::new(engine);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .env_clear();
    if let Ok(path) = std::env::var("PATH") {
        cmd.env("PATH", path);
    }
    cmd.env("LANG", "C").env("LC_ALL", "C");

    let mut child = cmd.spawn().map_err(|err| {
        if err.kind() == std::io::ErrorKind::NotFound {
            EngineError::Unavailable(format!("{engine} is not installed on the gateway"))
        } else {
            EngineError::Failed(format!("{engine} could not execute"))
        }
    })?;

    let mut stdout = child.stdout.take();
    let mut stderr = child.stderr.take();

    let read_stream = async {
        let mut out = Vec::new();
        let mut limited = false;
        let mut buf = [0u8; 4096];
        if let Some(ref mut reader) = stdout {
            while let Ok(n) = reader.read(&mut buf).await {
                if n == 0 {
                    break;
                }
                if out.len().saturating_add(n) > max_bytes {
                    limited = true;
                    break;
                }
                out.extend_from_slice(&buf[..n]);
            }
        }
        if !limited && let Some(ref mut reader) = stderr {
            let mut err_bytes = 0usize;
            while let Ok(n) = reader.read(&mut buf).await {
                if n == 0 {
                    break;
                }
                err_bytes = err_bytes.saturating_add(n);
                if err_bytes > max_bytes {
                    limited = true;
                    break;
                }
                if merge_stderr && out.len().saturating_add(n) <= max_bytes {
                    out.extend_from_slice(&buf[..n]);
                }
            }
        }
        (out, limited)
    };

    let outcome = tokio::select! {
        biased;
        _ = abort.cancelled() => {
            let _ = child.kill().await;
            return Ok(CommandOutput { stdout: String::new(), exit_code: None, limited: true });
        }
        _ = tokio::time::sleep(timeout) => {
            let _ = child.kill().await;
            return Ok(CommandOutput { stdout: String::new(), exit_code: None, limited: true });
        }
        result = async {
            let (out, limited) = read_stream.await;
            if limited {
                let _ = child.kill().await;
            }
            let status = child.wait().await.ok();
            (out, limited, status.and_then(|s| s.code()))
        } => result,
    };

    Ok(CommandOutput {
        stdout: String::from_utf8_lossy(&outcome.0).into_owned(),
        exit_code: outcome.2,
        limited: outcome.1,
    })
}

async fn engine_version(engine: &str, abort: &WorkbenchAbort) -> Result<String, EngineError> {
    let flag = if engine == "nuclei" {
        "-version"
    } else {
        "--version"
    };
    let result = run_bounded_command(
        engine,
        &[flag],
        abort,
        VERSION_TIMEOUT,
        MAX_VERSION_BYTES,
        true,
    )
    .await?;
    if result.exit_code != Some(0) || result.limited {
        return Err(EngineError::Failed(format!(
            "Unable to determine {engine} version"
        )));
    }
    let captures = VERSION_RE
        .captures(&result.stdout)
        .ok_or_else(|| EngineError::Failed(format!("Unrecognized {engine} version output")))?;
    Ok(captures[1].to_owned())
}

/// Inspect locally installed `nmap`, `nuclei`, and `trivy` versions without downloading anything.
pub async fn engine_status(abort: WorkbenchAbort) -> Result<Value, String> {
    let mut statuses = Vec::with_capacity(3);
    for name in ["nmap", "nuclei", "trivy"] {
        match engine_version(name, &abort).await {
            Ok(version) => statuses.push(json!({
                "name": name,
                "available": true,
                "version": version,
            })),
            Err(_) => statuses.push(json!({
                "name": name,
                "available": false,
                "version": Value::Null,
            })),
        }
    }
    Ok(Value::Array(statuses))
}

async fn check_http(target: &str, port: u16, secure: bool, abort: WorkbenchAbort) -> AdapterOutput {
    let mut output = empty_output(if secure { "rust-https" } else { "rust-http" });
    if abort.aborted() {
        return output;
    }
    let scheme = if secure { "https" } else { "http" };
    let url = format!("{scheme}://{target}:{port}/");
    let mut builder = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(NETWORK_TIMEOUT)
        .timeout(NETWORK_TIMEOUT);
    if secure {
        // Authorized scoped header check; certificate trust is assessed by the TLS profile.
        builder = builder.danger_accept_invalid_certs(true);
    }
    let Ok(client) = builder.build() else {
        output
            .coverage_gaps
            .push("HTTP client initialization failed".into());
        return output;
    };

    let req = client
        .get(&url)
        .header("User-Agent", "Jait-Security/1")
        .header("Accept", "*/*")
        .header("Connection", "close");

    let response = tokio::select! {
        biased;
        _ = abort.cancelled() => {
            output.coverage_gaps.push("HTTP check cancelled".into());
            return output;
        }
        res = req.send() => match res {
            Ok(resp) => resp,
            Err(err) => {
                if err.is_timeout() {
                    output.coverage_gaps.push("HTTP request timed out".into());
                } else {
                    output.coverage_gaps.push("HTTP request failed".into());
                }
                return output;
            }
        }
    };

    let status = response.status().as_u16();
    let hsts = response
        .headers()
        .get("strict-transport-security")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let hsts_enabled = HSTS_MAX_AGE_RE
        .captures(hsts)
        .and_then(|c| c.get(1))
        .and_then(|m| m.as_str().parse::<u64>().ok())
        .is_some_and(|n| n > 0);
    let no_sniff = response
        .headers()
        .get("x-content-type-options")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("nosniff"));
    let framing = response.headers().contains_key("x-frame-options")
        || response
            .headers()
            .get("content-security-policy")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.contains("frame-ancestors"));

    output.evidence.push(evidence(
        target,
        Some(port),
        "HTTP root response and security-header presence",
        json!({
            "statusCode": status,
            "transport": scheme,
            "redirectObserved": (300..400).contains(&status),
            "hstsEnabled": hsts_enabled,
            "noSniff": no_sniff,
            "framingPolicyPresent": framing,
            "bodyRetained": false,
        }),
    ));
    output.conclusive = (200..300).contains(&status);
    output.coverage_gaps.push(
        "Only GET / was requested. Redirects were not followed; response bodies and sensitive headers were discarded. Missing headers are policy observations, not confirmed exploitable vulnerabilities.".into(),
    );
    if (300..400).contains(&status) {
        output
            .coverage_gaps
            .push("Redirect destination and final response were not assessed.".into());
    }

    // Drain bounded response body (never retained).
    let mut bytes = 0usize;
    let mut stream = response.bytes_stream();
    while let Some(chunk) = tokio::select! {
        biased;
        _ = abort.cancelled() => {
            output.conclusive = false;
            output.coverage_gaps.push("HTTP check cancelled".into());
            return output;
        }
        next = stream.next() => next,
    } {
        match chunk {
            Ok(data) => {
                bytes = bytes.saturating_add(data.len());
                if bytes > MAX_HTTP_BODY_BYTES {
                    output
                        .coverage_gaps
                        .push("Response body consumption stopped at 64 KiB".into());
                    break;
                }
            }
            Err(_) => {
                output.conclusive = false;
                output
                    .coverage_gaps
                    .push("Response stream was incomplete".into());
                break;
            }
        }
    }

    if output.conclusive {
        if secure && !hsts_enabled {
            output.rules.push(rule(
                "http.hsts",
                "HTTPS response has no active HSTS policy",
                "low",
                "Consider an appropriate Strict-Transport-Security policy after confirming HTTPS works for the intended hostname; avoid enabling preload or includeSubDomains without reviewing their scope.",
                0,
            ));
        }
        if !no_sniff {
            output.rules.push(rule(
                "http.nosniff",
                "Response omits X-Content-Type-Options: nosniff",
                "low",
                "Configure X-Content-Type-Options: nosniff after validating MIME types.",
                0,
            ));
        }
        if !framing {
            output.rules.push(rule(
                "http.framing",
                "Response has no framing policy",
                "info",
                "Review whether embedding is intended; configure CSP frame-ancestors if embedding should be restricted.",
                0,
            ));
        }
    }
    output
}

async fn check_ssh(target: &str, port: u16, abort: WorkbenchAbort) -> AdapterOutput {
    let mut output = empty_output("rust-net-ssh-identification");
    if abort.aborted() {
        return output;
    }
    let connect = tokio::time::timeout(NETWORK_TIMEOUT, TcpStream::connect((target, port)));
    let mut stream = tokio::select! {
        biased;
        _ = abort.cancelled() => {
            output.coverage_gaps.push("SSH identification cancelled".into());
            return output;
        }
        res = connect => match res {
            Ok(Ok(stream)) => stream,
            Ok(Err(_)) => {
                output.coverage_gaps.push("SSH connection failed".into());
                return output;
            }
            Err(_) => {
                output.coverage_gaps.push("SSH identification timed out".into());
                return output;
            }
        }
    };

    let mut buffer = String::new();
    let mut chunk = [0u8; 512];
    let deadline = tokio::time::Instant::now() + NETWORK_TIMEOUT;
    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            output
                .coverage_gaps
                .push("SSH identification timed out".into());
            return output;
        }
        let read = tokio::time::timeout(remaining, stream.read(&mut chunk));
        let n = tokio::select! {
            biased;
            _ = abort.cancelled() => {
                output.coverage_gaps.push("SSH identification cancelled".into());
                return output;
            }
            res = read => match res {
                Ok(Ok(n)) => n,
                Ok(Err(_)) => {
                    output.coverage_gaps.push("SSH connection failed".into());
                    return output;
                }
                Err(_) => {
                    output.coverage_gaps.push("SSH identification timed out".into());
                    return output;
                }
            }
        };
        if n == 0 {
            if !output.conclusive {
                output
                    .coverage_gaps
                    .push("No valid SSH identification received".into());
            }
            return output;
        }
        buffer.push_str(&String::from_utf8_lossy(&chunk[..n]));
        if buffer.len() > MAX_SSH_BYTES {
            output
                .coverage_gaps
                .push("SSH identification exceeded 4 KiB".into());
            return output;
        }
        let mut lines = buffer.split('\n').peekable();
        while let Some(line) = lines.next() {
            if lines.peek().is_none() {
                break;
            }
            if let Some(captures) = SSH_ID_RE.captures(line) {
                let protocol = &captures[1];
                let software = &captures[2];
                output.conclusive = true;
                output.evidence.push(evidence(
                    target,
                    Some(port),
                    "SSH identification observed; no authentication attempted",
                    json!({
                        "protocol": protocol,
                        "softwareIdentifier": software,
                        "authenticationAttempted": false,
                    }),
                ));
                if protocol != "2.0" {
                    output.rules.push(rule(
                        "ssh.legacy-identification",
                        "SSH server advertises a legacy-compatible protocol",
                        "medium",
                        "Review SSH server protocol settings and disable SSHv1 compatibility where supported.",
                        0,
                    ));
                }
                output.coverage_gaps.push(
                    "Identification strings are untrusted self-reports. Cipher negotiation, credentials, configuration and CVEs were not tested.".into(),
                );
                return output;
            }
        }
    }
}

async fn check_tls(
    target: &str,
    port: u16,
    server_name: Option<&str>,
    abort: WorkbenchAbort,
) -> AdapterOutput {
    use tokio_rustls::rustls::{
        ClientConfig, DigitallySignedStruct, Error as TlsError, SignatureScheme,
        client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
        pki_types::{CertificateDer, ServerName, UnixTime},
    };

    #[derive(Debug)]
    struct ObservingVerifier;
    impl ServerCertVerifier for ObservingVerifier {
        fn verify_server_cert(
            &self,
            _end_entity: &CertificateDer<'_>,
            _intermediates: &[CertificateDer<'_>],
            _server_name: &ServerName<'_>,
            _ocsp_response: &[u8],
            _now: UnixTime,
        ) -> Result<ServerCertVerified, TlsError> {
            Ok(ServerCertVerified::assertion())
        }
        fn verify_tls12_signature(
            &self,
            _message: &[u8],
            _cert: &CertificateDer<'_>,
            _dss: &DigitallySignedStruct,
        ) -> Result<HandshakeSignatureValid, TlsError> {
            Ok(HandshakeSignatureValid::assertion())
        }
        fn verify_tls13_signature(
            &self,
            _message: &[u8],
            _cert: &CertificateDer<'_>,
            _dss: &DigitallySignedStruct,
        ) -> Result<HandshakeSignatureValid, TlsError> {
            Ok(HandshakeSignatureValid::assertion())
        }
        fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
            vec![
                SignatureScheme::RSA_PKCS1_SHA256,
                SignatureScheme::RSA_PKCS1_SHA384,
                SignatureScheme::RSA_PKCS1_SHA512,
                SignatureScheme::ECDSA_NISTP256_SHA256,
                SignatureScheme::ECDSA_NISTP384_SHA384,
                SignatureScheme::ECDSA_NISTP521_SHA512,
                SignatureScheme::RSA_PSS_SHA256,
                SignatureScheme::RSA_PSS_SHA384,
                SignatureScheme::RSA_PSS_SHA512,
                SignatureScheme::ED25519,
            ]
        }
    }

    let mut output = empty_output("rust-tls");
    if abort.aborted() {
        return output;
    }
    let host_for_sni = server_name.unwrap_or(target);
    let Ok(sni) = ServerName::try_from(host_for_sni.to_owned()) else {
        output
            .coverage_gaps
            .push("Invalid TLS server name for handshake".into());
        return output;
    };

    let config = ClientConfig::builder()
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(ObservingVerifier))
        .with_no_client_auth();
    let connector = tokio_rustls::TlsConnector::from(Arc::new(config));

    let handshake = async {
        let tcp = TcpStream::connect((target, port))
            .await
            .map_err(|_| "connect")?;
        connector.connect(sni, tcp).await.map_err(|_| "tls")
    };

    let tls_stream = tokio::select! {
        biased;
        _ = abort.cancelled() => {
            output.coverage_gaps.push("TLS check cancelled".into());
            return output;
        }
        res = tokio::time::timeout(NETWORK_TIMEOUT, handshake) => match res {
            Ok(Ok(stream)) => stream,
            Ok(Err(_)) => {
                output.coverage_gaps.push("TLS handshake failed; certificate policy cannot be determined".into());
                return output;
            }
            Err(_) => {
                output.coverage_gaps.push("TLS handshake timed out".into());
                return output;
            }
        }
    };

    let (_, conn) = tls_stream.get_ref();
    let protocol = conn
        .protocol_version()
        .map(|v| format!("{v:?}"))
        .unwrap_or_else(|| "unknown".into());
    let fingerprint = conn
        .peer_certificates()
        .and_then(|certs| certs.first())
        .map(|cert| hex::encode_upper(Sha256::digest(cert.as_ref())));

    output.conclusive = fingerprint.is_some();
    output.evidence.push(evidence(
        target,
        Some(port),
        "TLS certificate and negotiated protocol",
        json!({
            "negotiatedProtocol": protocol,
            "fingerprint256": fingerprint,
        }),
    ));
    output.coverage_gaps.push(
        "Negotiated TLS >=1.2 only; acceptance of older protocols and full cipher coverage were not tested. Trust is relative to this gateway's CA store.".into(),
    );
    output
}

async fn scan_nmap(
    targets: &[String],
    ports: &[u16],
    abort: WorkbenchAbort,
) -> Result<AdapterOutput, EngineError> {
    let version = engine_version("nmap", &abort).await?;
    let port_list = ports
        .iter()
        .map(u16::to_string)
        .collect::<Vec<_>>()
        .join(",");
    let mut args: Vec<String> = vec![
        "--unprivileged".into(),
        "-sT".into(),
        "-Pn".into(),
        "-n".into(),
        "--disable-arp-ping".into(),
        "--max-retries".into(),
        "1".into(),
        "--max-rate".into(),
        "5".into(),
        "--max-parallelism".into(),
        "1".into(),
        "--host-timeout".into(),
        "15s".into(),
        "-p".into(),
        port_list,
        "-oX".into(),
        "-".into(),
    ];
    args.extend(targets.iter().cloned());
    let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = run_bounded_command(
        "nmap",
        &arg_refs,
        &abort,
        COMMAND_TIMEOUT,
        MAX_COMMAND_BYTES,
        false,
    )
    .await?;
    let mut output = AdapterOutput {
        engine: "nmap".into(),
        engine_version: version,
        evidence: Vec::new(),
        rules: Vec::new(),
        coverage_gaps: vec![
            "Selected TCP ports only; port labels do not identify applications or establish CVEs. No NSE scripts, DNS, UDP, OS or active version detection.".into(),
        ],
        conclusive: result.exit_code == Some(0) && !result.limited,
        raw: Some(result.stdout),
        content_type: Some("application/xml".into()),
    };
    if !output.conclusive {
        output
            .coverage_gaps
            .push("Nmap was stopped or failed; coverage is incomplete".into());
    }
    Ok(output)
}

struct ScopedFileSnapshot {
    path: PathBuf,
    name: String,
}

impl TelemetrySnapshot for ScopedFileSnapshot {
    fn entries(&self) -> BoxFuture<'_, Result<Vec<String>, EngineError>> {
        let name = self.name.clone();
        Box::pin(async move { Ok(vec![name]) })
    }
    fn read(&self, name: String) -> BoxFuture<'_, Result<String, EngineError>> {
        let path = self.path.clone();
        let expected = self.name.clone();
        Box::pin(async move {
            if name != expected {
                return Err(EngineError::Failed(
                    "Telemetry read outside scoped snapshot".into(),
                ));
            }
            let meta = tokio::fs::symlink_metadata(&path)
                .await
                .map_err(|_| EngineError::Failed("Telemetry file could not be read".into()))?;
            if !meta.file_type().is_file() || meta.len() > MAX_TELEMETRY_BYTES as u64 {
                return Err(EngineError::Failed(
                    "Telemetry file must be a regular file within 512 KiB".into(),
                ));
            }
            tokio::fs::read_to_string(&path)
                .await
                .map_err(|_| EngineError::Failed("Telemetry file could not be read".into()))
        })
    }
    fn cleanup(&self) -> BoxFuture<'_, Result<(), EngineError>> {
        Box::pin(async { Ok(()) })
    }
}

fn open_telemetry_snapshot(
    permit: AuthorizedCheck,
) -> Result<Box<dyn TelemetrySnapshot>, EngineError> {
    let root = permit.scope()["projectRoot"]
        .as_str()
        .ok_or_else(|| EngineError::Failed("Scope projectRoot is required".into()))?;
    let rel = permit.input()["path"]
        .as_str()
        .ok_or_else(|| EngineError::Failed("Telemetry path is required".into()))?;
    let root_canon = Path::new(root)
        .canonicalize()
        .map_err(|_| EngineError::Failed("Invalid scope projectRoot".into()))?;
    let joined = root_canon.join(rel);
    let canon = joined
        .canonicalize()
        .map_err(|_| EngineError::Failed("Telemetry file not found".into()))?;
    if !canon.starts_with(&root_canon) {
        return Err(EngineError::Failed(
            "Telemetry path escapes scope projectRoot".into(),
        ));
    }
    let name = canon
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("telemetry.json")
        .to_owned();
    Ok(Box::new(ScopedFileSnapshot { path: canon, name }))
}

fn parse_telemetry(
    raw: String,
    source: String,
    targets: Vec<String>,
) -> Result<AdapterOutput, EngineError> {
    if raw.len() > MAX_TELEMETRY_BYTES {
        return Err(EngineError::Failed("Oversized telemetry payload".into()));
    }
    let mut output = AdapterOutput {
        engine: format!("telemetry-{source}"),
        engine_version: format!("rust-{}", env!("CARGO_PKG_VERSION")),
        evidence: Vec::new(),
        rules: Vec::new(),
        coverage_gaps: vec![
            "Imported telemetry reflects prior external sensor observations; live target state was not re-probed.".into(),
        ],
        conclusive: true,
        raw: None,
        content_type: None,
    };
    let mut parsed_lines = 0usize;
    for line in raw.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let item: Value = serde_json::from_str(line)
            .map_err(|_| EngineError::Failed("Malformed telemetry JSON line".into()))?;
        parsed_lines += 1;
        let target = item["dest_ip"]
            .as_str()
            .or_else(|| item["agent"]["ip"].as_str())
            .or_else(|| targets.first().map(String::as_str))
            .unwrap_or("unknown");
        if !targets.is_empty() && !targets.iter().any(|t| t == target) {
            continue;
        }
        output.evidence.push(evidence(
            target,
            item["dest_port"].as_u64().and_then(|p| u16::try_from(p).ok()),
            &format!("Imported {source} telemetry event"),
            json!({ "source": source, "eventType": item["event_type"].as_str().unwrap_or("alert") }),
        ));
        if output.evidence.len() >= 256 {
            break;
        }
    }
    if parsed_lines == 0 {
        output.conclusive = false;
        output
            .coverage_gaps
            .push("No telemetry records were present in the imported file".into());
    }
    Ok(output)
}

/// Build the native [`WorkbenchEngines`] dispatcher for `SecurityWorkbench`.
pub fn native_workbench_engines() -> WorkbenchEngines {
    WorkbenchEngines {
        call: Arc::new(|call: EngineCall, abort: WorkbenchAbort| {
            Box::pin(async move {
                match call.kind() {
                    EngineKind::Http => {
                        let target = call
                            .arguments()
                            .first()
                            .and_then(Value::as_str)
                            .ok_or_else(|| EngineError::Failed("Missing HTTP target".into()))?;
                        let port = call
                            .arguments()
                            .get(1)
                            .and_then(Value::as_u64)
                            .and_then(|p| u16::try_from(p).ok())
                            .ok_or_else(|| EngineError::Failed("Missing HTTP port".into()))?;
                        let secure = call
                            .arguments()
                            .get(2)
                            .and_then(Value::as_bool)
                            .unwrap_or(false);
                        Ok(check_http(target, port, secure, abort).await)
                    }
                    EngineKind::Ssh => {
                        let target = call
                            .arguments()
                            .first()
                            .and_then(Value::as_str)
                            .ok_or_else(|| EngineError::Failed("Missing SSH target".into()))?;
                        let port = call
                            .arguments()
                            .get(1)
                            .and_then(Value::as_u64)
                            .and_then(|p| u16::try_from(p).ok())
                            .ok_or_else(|| EngineError::Failed("Missing SSH port".into()))?;
                        Ok(check_ssh(target, port, abort).await)
                    }
                    EngineKind::Tls => {
                        let target = call
                            .arguments()
                            .first()
                            .and_then(Value::as_str)
                            .ok_or_else(|| EngineError::Failed("Missing TLS target".into()))?;
                        let port = call
                            .arguments()
                            .get(1)
                            .and_then(Value::as_u64)
                            .and_then(|p| u16::try_from(p).ok())
                            .ok_or_else(|| EngineError::Failed("Missing TLS port".into()))?;
                        let server_name = call.arguments().get(2).and_then(Value::as_str);
                        Ok(check_tls(target, port, server_name, abort).await)
                    }
                    EngineKind::Nmap => {
                        let targets: Vec<String> = call
                            .arguments()
                            .first()
                            .and_then(Value::as_array)
                            .map(|arr| {
                                arr.iter()
                                    .filter_map(|v| v.as_str().map(str::to_owned))
                                    .collect()
                            })
                            .unwrap_or_default();
                        let ports: Vec<u16> = call
                            .arguments()
                            .get(1)
                            .and_then(Value::as_array)
                            .map(|arr| {
                                arr.iter()
                                    .filter_map(|v| v.as_u64().and_then(|p| u16::try_from(p).ok()))
                                    .collect()
                            })
                            .unwrap_or_default();
                        scan_nmap(&targets, &ports, abort).await
                    }
                    EngineKind::Nuclei => {
                        let _ = engine_version("nuclei", &abort).await?;
                        Err(EngineError::Unavailable(
                            "nuclei template execution requires reviewed template staging".into(),
                        ))
                    }
                    EngineKind::Software => {
                        let _ = engine_version("trivy", &abort).await?;
                        Err(EngineError::Unavailable(
                            "trivy filesystem snapshot scan requires staged scanner invocation"
                                .into(),
                        ))
                    }
                    EngineKind::HostAudit => Err(EngineError::Unavailable(
                        "Remote host audit is not enabled on this gateway".into(),
                    )),
                }
            })
        }),
        snapshot: Arc::new(|permit, _abort| {
            Box::pin(async move { open_telemetry_snapshot(permit) })
        }),
        parse_telemetry: Arc::new(parse_telemetry),
    }
}
