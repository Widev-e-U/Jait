//! Native host for the optional Synapse runtime (`matrix-stack.mjs`).
//!
//! Container and network effects are injected through [`MatrixRuntime`] so
//! tests can verify exact command construction without Docker.

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use sha2::{Digest, Sha256};

pub const HELP: &str = "Optional Jait Matrix server (requires Docker):
  init [--server-name jait.local] [--port 8008] [--image image:tag]
  start | stop | restart | status | logs | register
  register-bridge <bridge-id> <project-local registration.yaml>
  Pass --project-root /path/to/project; all commands accept --data-dir <project-local directory>.
  Data is preserved on stop. See docs/messenger.md for bridges and HTTPS.";

const MISSING_ROOT: &str = "Pass --project-root /path/to/project. Matrix data is never anchored to the installed package or terminal CWD.";
const INIT_HINT: &str =
    "Initialize first: node scripts/matrix-stack.mjs init --server-name your.server";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MatrixConfig {
    pub server_name: String,
    pub port: u16,
    pub image: String,
    pub container: String,
    pub network: String,
}

/// Host filesystem/container/network effects.
pub trait MatrixRuntime {
    fn docker(
        &self,
        root: &Path,
        args: &[String],
        capture: bool,
        allow_failure: bool,
    ) -> Result<Option<String>, String>;
    fn http_get(&self, url: &str, timeout: Duration) -> Option<(u16, String)>;
    fn uid(&self) -> Option<u32>;
    fn gid(&self) -> Option<u32>;
    fn create_dir_all_private(&self, path: &Path) -> io::Result<()>;
    fn write_private(&self, path: &Path, bytes: &[u8]) -> io::Result<()>;
    fn copy_exclusive(&self, source: &Path, target: &Path) -> io::Result<()>;
}

#[derive(Default)]
pub struct NativeMatrixRuntime;

fn parse_local_http_url(url: &str) -> Option<(String, u16, String)> {
    let rest = url.strip_prefix("http://")?;
    let (authority, path) = match rest.split_once('/') {
        Some((authority, path)) => (authority, format!("/{path}")),
        None => (rest, "/".to_owned()),
    };
    if authority.contains('@') || path.contains(['\r', '\n']) {
        return None;
    }
    let (host, port) = if let Some(bracketed) = authority.strip_prefix('[') {
        let (host, remainder) = bracketed.split_once(']')?;
        (host, remainder.strip_prefix(':')?)
    } else {
        authority.rsplit_once(':')?
    };
    if !matches!(host, "localhost" | "127.0.0.1" | "::1") {
        return None;
    }
    let port = port.parse::<u16>().ok().filter(|port| *port != 0)?;
    Some((host.to_owned(), port, path))
}

fn parse_http_response(raw: &[u8]) -> Option<(u16, String)> {
    let text = String::from_utf8_lossy(raw);
    let (head, body) = text
        .split_once("\r\n\r\n")
        .or_else(|| text.split_once("\n\n"))?;
    let status = head
        .lines()
        .next()?
        .split_whitespace()
        .nth(1)?
        .parse()
        .ok()?;
    Some((status, body.to_owned()))
}

impl MatrixRuntime for NativeMatrixRuntime {
    fn docker(
        &self,
        root: &Path,
        args: &[String],
        capture: bool,
        allow_failure: bool,
    ) -> Result<Option<String>, String> {
        let mut command = Command::new("docker");
        command.args(args).current_dir(root);
        if capture {
            let output = command.output();
            let failed = match &output {
                Ok(result) => !result.status.success(),
                Err(_) => true,
            };
            if failed {
                if allow_failure {
                    return Ok(None);
                }
                return Err(if capture {
                    "Docker command failed. Check Docker availability and the Matrix runtime."
                        .to_owned()
                } else {
                    "Docker command failed.".to_owned()
                });
            }
            let output = output.map_err(|_| "Docker command failed.".to_owned())?;
            Ok(Some(
                String::from_utf8_lossy(&output.stdout).trim().to_owned(),
            ))
        } else {
            let status = command.status();
            if !status.as_ref().is_ok_and(|s| s.success()) {
                if allow_failure {
                    return Ok(None);
                }
                return Err("Docker command failed.".to_owned());
            }
            Ok(Some(String::new()))
        }
    }

    fn http_get(&self, url: &str, timeout: Duration) -> Option<(u16, String)> {
        let (host, port, path) = parse_local_http_url(url)?;
        let address = format!("{host}:{port}").to_socket_addrs().ok()?.next()?;
        let mut stream = TcpStream::connect_timeout(&address, timeout).ok()?;
        let _ = stream.set_read_timeout(Some(timeout));
        let _ = stream.set_write_timeout(Some(timeout));
        let request = format!(
            "GET {path} HTTP/1.1\r\nHost: {host}:{port}\r\nConnection: close\r\nAccept: application/json\r\n\r\n"
        );
        stream.write_all(request.as_bytes()).ok()?;
        let mut raw = Vec::new();
        std::io::Read::take(&mut stream, 1_048_576)
            .read_to_end(&mut raw)
            .ok()?;
        parse_http_response(&raw)
    }

    fn uid(&self) -> Option<u32> {
        #[cfg(unix)]
        {
            Some(unsafe { libc::getuid() })
        }
        #[cfg(not(unix))]
        {
            None
        }
    }

    fn gid(&self) -> Option<u32> {
        #[cfg(unix)]
        {
            Some(unsafe { libc::getgid() })
        }
        #[cfg(not(unix))]
        {
            None
        }
    }

    fn create_dir_all_private(&self, path: &Path) -> io::Result<()> {
        fs::create_dir_all(path)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
        }
        Ok(())
    }

    fn write_private(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        fs::write(path, bytes)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
        }
        Ok(())
    }

    fn copy_exclusive(&self, source: &Path, target: &Path) -> io::Result<()> {
        let mut input = fs::File::open(source)?;
        let mut output = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(target)?;
        io::copy(&mut input, &mut output)?;
        Ok(())
    }
}

struct Invocation {
    command: String,
    options: BTreeMap<String, String>,
    positional: Vec<String>,
}

fn parse_option(
    args: &mut Vec<String>,
    name: &str,
    fallback: Option<&str>,
) -> Result<Option<String>, String> {
    let Some(index) = args.iter().position(|arg| arg == name) else {
        return Ok(fallback.map(str::to_owned));
    };
    let Some(value) = args.get(index + 1).cloned() else {
        return Err(format!("Missing value for {name}"));
    };
    if value.is_empty() || value.starts_with("--") {
        return Err(format!("Missing value for {name}"));
    }
    args.drain(index..=index + 1);
    Ok(Some(value))
}

fn parse_invocation(args: &[String]) -> Result<Invocation, String> {
    let mut rest = args.to_vec();
    let requested = rest.first().cloned().unwrap_or_else(|| "help".to_owned());
    if !rest.is_empty() {
        rest.remove(0);
    }
    let command = if requested == "--help" || requested == "-h" {
        "help".to_owned()
    } else {
        requested
    };
    let mut options = BTreeMap::new();
    if let Some(value) = parse_option(&mut rest, "--project-root", None)? {
        options.insert("project-root".to_owned(), value);
    }
    let data_dir = parse_option(&mut rest, "--data-dir", Some(".jait/artifacts/matrix"))?
        .expect("fallback is present");
    options.insert("data-dir".to_owned(), data_dir);
    Ok(Invocation {
        command,
        options,
        positional: rest,
    })
}

fn lexical_absolute(root: &Path, input: &str) -> PathBuf {
    let candidate = Path::new(input);
    let joined = if candidate.is_absolute() {
        candidate.to_path_buf()
    } else {
        root.join(candidate)
    };
    let mut normalized = PathBuf::new();
    for component in joined.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            other => normalized.push(other.as_os_str()),
        }
    }
    normalized
}

fn project_path(root: &Path, input: &str) -> Result<PathBuf, String> {
    let path = lexical_absolute(root, input);
    let relative = path
        .strip_prefix(root)
        .map_err(|_| "Matrix files must stay inside this project.")?;
    if relative
        .components()
        .any(|component| matches!(component, Component::ParentDir))
    {
        return Err("Matrix files must stay inside this project.".to_owned());
    }
    let mut parent = path.clone();
    while !parent.exists() {
        let Some(next) = parent.parent() else {
            return Err("Matrix files cannot escape through a symlink.".to_owned());
        };
        parent = next.to_path_buf();
    }
    let root_real = fs::canonicalize(root)
        .map_err(|_| "Matrix files cannot escape through a symlink.".to_owned())?;
    let parent_real = fs::canonicalize(&parent)
        .map_err(|_| "Matrix files cannot escape through a symlink.".to_owned())?;
    if !parent_real.starts_with(&root_real) {
        return Err("Matrix files cannot escape through a symlink.".to_owned());
    }
    Ok(path)
}

fn container_name(data_dir: &Path) -> String {
    let digest = Sha256::digest(data_dir.to_string_lossy().as_bytes());
    let hex = hex::encode(digest);
    format!("jait-matrix-{}", &hex[..10])
}

fn owner_args(rt: &dyn MatrixRuntime) -> Vec<String> {
    match (rt.uid(), rt.gid()) {
        (Some(uid), Some(gid)) if cfg!(not(windows)) => {
            vec!["--user".to_owned(), format!("{uid}:{gid}")]
        }
        _ => Vec::new(),
    }
}

fn runtime_args(rt: &dyn MatrixRuntime, data_dir: &Path, config: &MatrixConfig) -> Vec<String> {
    let mut values = vec!["--rm".to_owned()];
    values.extend(owner_args(rt));
    values.extend([
        "--env".to_owned(),
        "HOME=/data".to_owned(),
        "--mount".to_owned(),
        format!("type=bind,src={},dst=/data", data_dir.display()),
        config.image.clone(),
    ]);
    values
}

fn configure(
    rt: &dyn MatrixRuntime,
    root: &Path,
    data_dir: &Path,
    config: &MatrixConfig,
    source: &str,
) -> Result<(), String> {
    let mut values = runtime_args(rt, data_dir, config);
    let image = values.pop().expect("image is present");
    let mut args = vec!["run".to_owned()];
    args.extend(values);
    args.extend([
        "--entrypoint".to_owned(),
        "python".to_owned(),
        image,
        "-c".to_owned(),
        source.to_owned(),
    ]);
    rt.docker(root, &args, false, false)?;
    Ok(())
}

fn load_settings(path: &Path) -> Result<MatrixConfig, String> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Err(INIT_HINT.to_owned());
        }
        Err(error) => return Err(error.to_string()),
    };
    let value: serde_json::Value =
        serde_json::from_slice(&bytes).map_err(|error| error.to_string())?;
    let text = |key: &str| -> Result<String, String> {
        value
            .get(key)
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| format!("Invalid Matrix settings: {key}"))
    };
    let port = value
        .get("port")
        .and_then(serde_json::Value::as_u64)
        .and_then(|value| u16::try_from(value).ok())
        .ok_or_else(|| "Invalid Matrix settings: port".to_owned())?;
    Ok(MatrixConfig {
        server_name: text("serverName")?,
        port,
        image: text("image")?,
        container: text("container")?,
        network: text("network")?,
    })
}

fn docker_required(
    rt: &dyn MatrixRuntime,
    root: &Path,
    args: Vec<String>,
    capture: bool,
) -> Result<String, String> {
    let result = rt.docker(root, &args, capture, false)?;
    Ok(result.unwrap_or_default())
}

pub fn run(
    args: &[String],
    rt: &dyn MatrixRuntime,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    match execute(args, rt, out) {
        Ok(code) => code,
        Err(message) => {
            writeln!(err, "{message}").ok();
            1
        }
    }
}

fn execute(args: &[String], rt: &dyn MatrixRuntime, out: &mut dyn Write) -> Result<i32, String> {
    let invocation = parse_invocation(args)?;
    let command = invocation.command.as_str();
    let root_requested = invocation.options.get("project-root").cloned();
    if root_requested.is_none() && command != "help" {
        return Err(MISSING_ROOT.to_owned());
    }
    let root = match root_requested {
        Some(input) => fs::canonicalize(&input).map_err(|error| error.to_string())?,
        None => fs::canonicalize(crate::gateway_workspace_root().join("../..").as_path())
            .unwrap_or_else(|_| crate::gateway_workspace_root().to_path_buf()),
    };
    let data_dir_input = invocation
        .options
        .get("data-dir")
        .map(String::as_str)
        .unwrap_or(".jait/artifacts/matrix");
    let data_dir = project_path(&root, data_dir_input)?;
    let settings_path = data_dir.join("runtime.json");
    if !cfg!(windows) && rt.uid().is_none_or(|uid| uid == 0) {
        return Err("Run as your normal host user, not root.".to_owned());
    }
    let name = container_name(&data_dir);
    let owner = owner_args(rt);

    if command == "help" {
        writeln!(out, "{HELP}").ok();
        return Ok(0);
    }

    if command == "init" {
        let mut rest = invocation.positional.clone();
        let server_name = parse_option(&mut rest, "--server-name", Some("jait.local"))?
            .expect("fallback is present");
        let port_text =
            parse_option(&mut rest, "--port", Some("8008"))?.expect("fallback is present");
        let image = parse_option(
            &mut rest,
            "--image",
            Some("ghcr.io/element-hq/synapse:latest"),
        )?
        .expect("fallback is present");
        if !rest.is_empty() {
            return Err(format!("Unknown options: {}", rest.join(" ")));
        }
        let valid_name = server_name
            .chars()
            .next()
            .is_some_and(|first| first.is_ascii_alphanumeric())
            && server_name
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '.' || ch == '-');
        if !valid_name {
            return Err("Use a stable DNS hostname as the server name.".to_owned());
        }
        let port: u16 = port_text
            .parse()
            .ok()
            .filter(|port| (1024..=65535).contains(port))
            .ok_or_else(|| "Port must be between 1024 and 65535.".to_owned())?;
        if settings_path.exists() || data_dir.join("homeserver.yaml").exists() {
            return Err(
                "This runtime is already initialized. Existing configuration has been preserved."
                    .to_owned(),
            );
        }
        rt.create_dir_all_private(&data_dir)
            .map_err(|error| error.to_string())?;
        rt.docker(&root, &["pull".to_owned(), image.clone()], false, false)?;
        let digests_text = docker_required(
            rt,
            &root,
            vec![
                "image".to_owned(),
                "inspect".to_owned(),
                image.clone(),
                "--format".to_owned(),
                "{{json .RepoDigests}}".to_owned(),
            ],
            true,
        )?;
        let digests: serde_json::Value =
            serde_json::from_str(&digests_text).unwrap_or(serde_json::Value::Null);
        let pinned = digests
            .get(0)
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| "Could not resolve a pinned image digest.".to_owned())?
            .to_owned();
        let config = MatrixConfig {
            server_name: server_name.clone(),
            port,
            image: pinned.clone(),
            container: name.clone(),
            network: name.clone(),
        };
        let mut generate = vec!["run".to_owned(), "--rm".to_owned()];
        generate.extend(owner.clone());
        generate.extend([
            "--env".to_owned(),
            "HOME=/data".to_owned(),
            "--env".to_owned(),
            format!("SYNAPSE_SERVER_NAME={server_name}"),
            "--env".to_owned(),
            "SYNAPSE_REPORT_STATS=no".to_owned(),
            "--mount".to_owned(),
            format!("type=bind,src={},dst=/data", data_dir.display()),
            config.image.clone(),
            "generate".to_owned(),
        ]);
        rt.docker(&root, &generate, false, false)?;
        let source = [
            "from pathlib import Path".to_owned(),
            "import yaml".to_owned(),
            "p = Path(\"/data/homeserver.yaml\")".to_owned(),
            "c = yaml.safe_load(p.read_text())".to_owned(),
            format!(
                "c.update({{\"enable_registration\": False, \"report_stats\": False, \"public_baseurl\": \"http://localhost:{port}/\", \"federation_domain_whitelist\": [], \"max_upload_size\": \"20M\"}})"
            ),
            "c[\"listeners\"] = [{\"port\": 8008, \"tls\": False, \"type\": \"http\", \"x_forwarded\": True, \"bind_addresses\": [\"0.0.0.0\"], \"resources\": [{\"names\": [\"client\"], \"compress\": False}]}]".to_owned(),
            "c[\"app_service_config_files\"] = []".to_owned(),
            "p.write_text(yaml.safe_dump(c, sort_keys=False))".to_owned(),
        ]
        .join("\n");
        configure(rt, &root, &data_dir, &config, &source)?;
        let stored = serde_json::json!({
            "serverName": server_name,
            "port": port,
            "image": pinned,
            "container": name,
            "network": name,
        });
        rt.write_private(
            &settings_path,
            format!("{}\n", serde_json::to_string_pretty(&stored).unwrap()).as_bytes(),
        )
        .map_err(|error| error.to_string())?;
        writeln!(
            out,
            "Initialized Matrix at {}. Image pinned to {}",
            data_dir.display(),
            config.image
        )
        .ok();
        let suffix = if data_dir.ends_with("matrix") {
            String::new()
        } else {
            let relative = data_dir
                .strip_prefix(&root)
                .unwrap_or(&data_dir)
                .display()
                .to_string();
            format!(" --data-dir {relative}")
        };
        writeln!(
            out,
            "Start with: node scripts/matrix-stack.mjs start{suffix}"
        )
        .ok();
        return Ok(0);
    }

    let config = load_settings(&settings_path)?;

    match command {
        "start" => {
            if !invocation.positional.is_empty() {
                return Err(format!(
                    "Unknown options: {}",
                    invocation.positional.join(" ")
                ));
            }
            let existing = rt.docker(
                &root,
                &[
                    "inspect".to_owned(),
                    config.container.clone(),
                    "--format".to_owned(),
                    "{{.State.Status}}".to_owned(),
                ],
                true,
                true,
            )?;
            if existing.is_some_and(|value| !value.is_empty()) {
                rt.docker(
                    &root,
                    &["start".to_owned(), config.container.clone()],
                    false,
                    false,
                )?;
            } else {
                let network_exists = rt.docker(
                    &root,
                    &[
                        "network".to_owned(),
                        "inspect".to_owned(),
                        config.network.clone(),
                    ],
                    true,
                    true,
                )?;
                if network_exists.is_none() {
                    docker_required(
                        rt,
                        &root,
                        vec![
                            "network".to_owned(),
                            "create".to_owned(),
                            config.network.clone(),
                        ],
                        true,
                    )?;
                }
                let values = runtime_args(rt, &data_dir, &config);
                let image = values.last().cloned().expect("image is present");
                let mut args = vec![
                    "run".to_owned(),
                    "-d".to_owned(),
                    "--name".to_owned(),
                    config.container.clone(),
                    "--restart".to_owned(),
                    "unless-stopped".to_owned(),
                    "--network".to_owned(),
                    config.network.clone(),
                    "--network-alias".to_owned(),
                    "synapse".to_owned(),
                    "-p".to_owned(),
                    format!("127.0.0.1:{}:8008", config.port),
                ];
                for value in values
                    .into_iter()
                    .take_while(|value| value != &image)
                    .filter(|value| value != "--rm")
                {
                    args.push(value);
                }
                args.push(image);
                rt.docker(&root, &args, false, false)?;
            }
            writeln!(out, "Matrix client URL: http://localhost:{}", config.port).ok();
            writeln!(
                out,
                "Bridge Docker network: {}; internal homeserver: http://synapse:8008",
                config.network
            )
            .ok();
        }
        "stop" | "restart" | "logs" => {
            if !invocation.positional.is_empty() {
                return Err(format!(
                    "Unknown options: {}",
                    invocation.positional.join(" ")
                ));
            }
            let args = if command == "logs" {
                vec![
                    "logs".to_owned(),
                    "--tail".to_owned(),
                    "100".to_owned(),
                    config.container.clone(),
                ]
            } else {
                vec![command.to_owned(), config.container.clone()]
            };
            rt.docker(&root, &args, false, false)?;
        }
        "status" => {
            let status = docker_required(
                rt,
                &root,
                vec![
                    "inspect".to_owned(),
                    config.container.clone(),
                    "--format".to_owned(),
                    "{{.State.Status}}".to_owned(),
                ],
                true,
            )?;
            writeln!(out, "{status}").ok();
            let url = format!("http://127.0.0.1:{}/_matrix/client/versions", config.port);
            match rt.http_get(&url, Duration::from_millis(5000)) {
                Some((status, _)) if (200..300).contains(&status) => {
                    writeln!(out, "Matrix client API is ready.").ok();
                }
                _ => {
                    return Err("Matrix client API is not ready yet. Inspect logs.".to_owned());
                }
            }
        }
        "register" => {
            if !invocation.positional.is_empty() {
                return Err(
                    "Credentials are entered interactively, not as command arguments.".to_owned(),
                );
            }
            let mut args = vec!["exec".to_owned(), "-it".to_owned()];
            args.extend(owner);
            args.extend([
                config.container.clone(),
                "register_new_matrix_user".to_owned(),
                "-c".to_owned(),
                "/data/homeserver.yaml".to_owned(),
                "http://localhost:8008".to_owned(),
            ]);
            rt.docker(&root, &args, false, false)?;
        }
        "register-bridge" => {
            let [id, source] = invocation.positional.as_slice() else {
                return Err(
                    "Usage: register-bridge <bridge-id> <project-local registration.yaml>"
                        .to_owned(),
                );
            };
            if id.is_empty()
                || !id
                    .chars()
                    .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-')
            {
                return Err(
                    "Usage: register-bridge <bridge-id> <project-local registration.yaml>"
                        .to_owned(),
                );
            }
            let input = project_path(&root, source)?;
            let target_dir = project_path(&root, &data_dir.join("appservices").to_string_lossy())?;
            rt.create_dir_all_private(&target_dir)
                .map_err(|error| error.to_string())?;
            let target = target_dir.join(format!("{id}.yaml"));
            if target.exists() {
                return Err(
                    "That bridge is already registered. Existing registration preserved."
                        .to_owned(),
                );
            }
            rt.copy_exclusive(&input, &target)
                .map_err(|error| error.to_string())?;
            let source_code = [
                "from pathlib import Path",
                "import yaml",
                "p = Path(\"/data/homeserver.yaml\")",
                "c = yaml.safe_load(p.read_text())",
                &format!("registration = \"/data/appservices/{id}.yaml\""),
                "r = yaml.safe_load(Path(registration).read_text())",
                "assert all(k in r for k in [\"id\", \"url\", \"as_token\", \"hs_token\", \"sender_localpart\", \"namespaces\"]), \"Invalid appservice registration\"",
                "c.setdefault(\"app_service_config_files\", []).append(registration)",
                "p.write_text(yaml.safe_dump(c, sort_keys=False))",
            ]
            .join("\n");
            configure(rt, &root, &data_dir, &config, &source_code)?;
            writeln!(
                out,
                "Registered bridge. Restart Matrix after the bridge is configured and running."
            )
            .ok();
        }
        _ => {
            writeln!(out, "{HELP}").ok();
            return Ok(1);
        }
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::VecDeque;
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQUENCE: AtomicU64 = AtomicU64::new(0);

    struct TempProject(PathBuf);

    impl TempProject {
        fn new() -> Self {
            let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
            let path = crate::gateway_workspace_root()
                .join("../../.jait/artifacts/disposable/matrix-stack-tests")
                .join(format!("{}-{sequence}", std::process::id()));
            fs::create_dir_all(&path).unwrap();
            Self(path.canonicalize().unwrap())
        }
    }

    impl Drop for TempProject {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).ok();
        }
    }

    struct FakeRuntime {
        calls: RefCell<Vec<Vec<String>>>,
        responses: RefCell<VecDeque<Result<Option<String>, String>>>,
        http: Option<(u16, String)>,
        uid: Option<u32>,
    }

    impl FakeRuntime {
        fn new() -> Self {
            Self {
                calls: RefCell::new(Vec::new()),
                responses: RefCell::new(VecDeque::new()),
                http: Some((200, "[]".to_owned())),
                uid: Some(1000),
            }
        }

        fn push(&self, response: Result<Option<String>, String>) {
            self.responses.borrow_mut().push_back(response);
        }
    }

    impl MatrixRuntime for FakeRuntime {
        fn docker(
            &self,
            _root: &Path,
            args: &[String],
            _capture: bool,
            _allow_failure: bool,
        ) -> Result<Option<String>, String> {
            self.calls.borrow_mut().push(args.to_vec());
            self.responses.borrow_mut().pop_front().unwrap_or(Ok(None))
        }

        fn http_get(&self, _url: &str, _timeout: Duration) -> Option<(u16, String)> {
            self.http.clone()
        }

        fn uid(&self) -> Option<u32> {
            self.uid
        }

        fn gid(&self) -> Option<u32> {
            self.uid.map(|uid| uid + 1)
        }

        fn create_dir_all_private(&self, path: &Path) -> io::Result<()> {
            fs::create_dir_all(path)
        }

        fn write_private(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
            fs::write(path, bytes)
        }

        fn copy_exclusive(&self, source: &Path, target: &Path) -> io::Result<()> {
            let bytes = fs::read(source)?;
            let mut output = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(target)?;
            output.write_all(&bytes)
        }
    }

    fn invoke(args: &[&str], runtime: &FakeRuntime) -> (i32, String, String) {
        let args: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
        let mut out = Vec::new();
        let mut err = Vec::new();
        let code = run(&args, runtime, &mut out, &mut err);
        (
            code,
            String::from_utf8(out).unwrap(),
            String::from_utf8(err).unwrap(),
        )
    }

    fn init_project(project: &TempProject, runtime: &FakeRuntime) {
        runtime.push(Ok(Some(String::new())));
        runtime.push(Ok(Some(
            "[\"ghcr.io/element-hq/synapse@sha256:pinned\"]".to_owned(),
        )));
        runtime.push(Ok(Some(String::new())));
        runtime.push(Ok(Some(String::new())));
        let root = project.0.to_string_lossy().into_owned();
        let (code, out, err) = invoke(
            &[
                "init",
                "--project-root",
                &root,
                "--server-name",
                "chat.example.test",
                "--port",
                "18008",
            ],
            runtime,
        );
        assert_eq!(code, 0, "{err}");
        assert!(out.contains("Initialized Matrix at"));
        assert!(out.contains("ghcr.io/element-hq/synapse@sha256:pinned"));
    }

    // The test adapter records the requested Docker arguments. Neither
    // implementation starts a container or contacts a homeserver.
    fn compare_reference(project: &TempProject, argv: &[&str], replies: &[Option<&str>]) {
        use serde_json::{Value, json};
        let root = project.0.to_str().unwrap();
        let mut args = argv.to_vec();
        args.extend(["--project-root", root]);
        let fixture = FakeRuntime::new();
        for reply in replies {
            fixture.push(Ok(reply.map(str::to_owned)));
        }
        let output = Command::new("node")
            .current_dir(&project.0)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("MATRIX_FIXTURE_REPLIES", json!(replies).to_string())
            .args([
                "--input-type=module",
                "-e",
                r#"
                import child from 'node:child_process';
                import { syncBuiltinESMExports } from 'node:module';
                import { pathToFileURL } from 'node:url';
                import assert from 'node:assert/strict';
                // Also make external programs unavailable if the reference changes.
                process.env.PATH = process.cwd();
                const replies = JSON.parse(process.env.MATRIX_FIXTURE_REPLIES);
                const calls = [], out = [], err = [];
                child.spawnSync = (name, args, options) => {
                    assert.equal(name, 'docker');
                    assert.equal(options.cwd, process.cwd());
                    assert.ok(replies.length);
                    calls.push(args);
                    const reply = replies.shift();
                    return {status:reply === null ? 1 : 0, stdout:reply ?? ''};
                };
                syncBuiltinESMExports();
                globalThis.fetch = async url => {
                    assert.equal(url, 'http://127.0.0.1:18008/_matrix/client/versions');
                    return {ok:true};
                };
                // The mock runtime has the same synthetic user and group as Rust.
                process.getuid = () => 1000;
                process.getgid = () => 1001;
                console.log = text => out.push(text + '\n');
                console.error = text => err.push(text + '\n');
                await import(pathToFileURL(process.argv[1]));
                assert.equal(replies.length, 0);
                process.stdout.write(JSON.stringify({
                    code:process.exitCode ?? 0, calls, out:out.join(''), err:err.join('')
                }));
                process.exitCode = 0;
            "#,
                "--",
            ])
            .arg(crate::gateway_workspace_root().join("../gateway/bin/matrix-stack.mjs"))
            .args(&args)
            .output()
            .expect("Node is required for the Matrix CLI reference");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let expected: Value = serde_json::from_slice(&output.stdout).unwrap();
        // Recreate the same initial conditions for the two writing commands.
        let data = project.0.join(".jait/artifacts/matrix");
        let settings = data.join("runtime.json");
        let expected_settings = (argv[0] == "init" && expected["code"] == 0).then(|| {
            let bytes = fs::read(&settings).unwrap();
            fs::remove_file(&settings).unwrap();
            serde_json::from_slice::<Value>(&bytes).unwrap()
        });
        let registration = data.join("appservices/fixture.yaml");
        let expected_registration =
            (argv[0] == "register-bridge" && expected["code"] == 0).then(|| {
                let bytes = fs::read(&registration).unwrap();
                fs::remove_file(&registration).unwrap();
                bytes
            });
        let (code, out, err) = invoke(&args, &fixture);
        assert!(fixture.responses.borrow().is_empty());
        assert_eq!(
            json!({"code":code,"calls":*fixture.calls.borrow(),"out":out,"err":err}),
            expected,
            "{argv:?}"
        );
        if let Some(expected) = expected_settings {
            let saved: Value = serde_json::from_slice(&fs::read(settings).unwrap()).unwrap();
            assert_eq!(saved, expected);
        }
        if let Some(expected) = expected_registration {
            assert_eq!(fs::read(registration).unwrap(), expected);
            assert!(!out.contains("id: sample"));
        }
    }

    #[test]
    fn matrix_commands_match_the_node_cli_on_disposable_settings() {
        let project = TempProject::new();
        compare_reference(&project, &["--help"], &[]);
        compare_reference(&project, &["init", "--port", "80"], &[]);
        compare_reference(&project, &["init", "--server-name", "_bad"], &[]);
        compare_reference(
            &project,
            &[
                "init",
                "--port",
                "18008",
                "--server-name",
                "chat.example.test",
            ],
            &[
                Some(""),
                Some("[\"ghcr.io/element-hq/synapse@sha256:pinned\"]"),
                Some(""),
                Some(""),
            ],
        );
        compare_reference(&project, &["init"], &[]);
        compare_reference(&project, &["start"], &[None, None, Some(""), Some("")]);
        compare_reference(&project, &["start"], &[Some("exited"), Some("")]);
        compare_reference(&project, &["status"], &[Some("running")]);
        for command in ["restart", "logs", "stop", "register"] {
            compare_reference(&project, &[command], &[Some("")]);
        }
        compare_reference(&project, &["register", "unexpected"], &[]);
        fs::write(project.0.join("fixture.yaml"), "id: sample\n").unwrap();
        compare_reference(
            &project,
            &["register-bridge", "fixture", "fixture.yaml"],
            &[Some("")],
        );
    }

    #[test]
    fn help_and_missing_root_match_contract() {
        let runtime = FakeRuntime::new();
        let (code, out, err) = invoke(&["--help"], &runtime);
        assert_eq!(code, 0);
        assert!(out.starts_with("Optional Jait Matrix server (requires Docker):"));
        assert!(err.is_empty());

        let (code, _, err) = invoke(&["start"], &runtime);
        assert_eq!(code, 1);
        assert_eq!(
            err.trim_end(),
            "Pass --project-root /path/to/project. Matrix data is never anchored to the installed package or terminal CWD."
        );
    }

    #[test]
    fn root_user_is_rejected() {
        let mut runtime = FakeRuntime::new();
        runtime.uid = Some(0);
        let (code, _, err) = invoke(&["status", "--project-root", "/tmp"], &runtime);
        assert_eq!(code, 1);
        assert_eq!(err.trim_end(), "Run as your normal host user, not root.");
    }

    #[test]
    fn http_probe_is_localhost_only_and_parses_status() {
        use std::net::TcpListener;

        assert_eq!(
            parse_local_http_url("http://127.0.0.1:8008/_matrix/client/versions"),
            Some((
                "127.0.0.1".to_owned(),
                8008,
                "/_matrix/client/versions".to_owned()
            ))
        );
        assert!(parse_local_http_url("https://127.0.0.1:8008/").is_none());
        assert!(parse_local_http_url("http://example.com:8008/").is_none());
        assert!(parse_local_http_url("http://127.0.0.1:8008/\r\nX: y").is_none());

        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0u8; 256];
            let read = std::io::Read::read(&mut stream, &mut request).unwrap();
            assert!(
                String::from_utf8_lossy(&request[..read])
                    .starts_with("GET /_matrix/client/versions HTTP/1.1\r\n")
            );
            std::io::Write::write_all(
                &mut stream,
                b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\r\n[]",
            )
            .unwrap();
        });
        let response = NativeMatrixRuntime
            .http_get(
                &format!("http://127.0.0.1:{port}/_matrix/client/versions"),
                Duration::from_secs(2),
            )
            .unwrap();
        assert_eq!(response, (200, "[]".to_owned()));
        server.join().unwrap();
    }

    #[test]
    fn init_pins_digest_and_writes_private_settings() {
        let project = TempProject::new();
        let runtime = FakeRuntime::new();
        init_project(&project, &runtime);
        let calls = runtime.calls.borrow();
        assert_eq!(calls[0], vec!["pull", "ghcr.io/element-hq/synapse:latest"]);
        assert_eq!(calls[1][0], "image");
        let generate = &calls[2];
        assert!(generate.contains(&"SYNAPSE_SERVER_NAME=chat.example.test".to_owned()));
        assert!(generate.contains(&"--user".to_owned()));
        let configure = &calls[3];
        assert!(
            configure.contains(&"generate".to_owned()) || configure.contains(&"python".to_owned())
        );
        assert!(configure.contains(&"python".to_owned()));
        let source = configure.last().unwrap();
        assert!(source.contains("\"public_baseurl\": \"http://localhost:18008/\""));
        let settings_path = project.0.join(".jait/artifacts/matrix/runtime.json");
        let settings: serde_json::Value =
            serde_json::from_slice(&fs::read(&settings_path).unwrap()).unwrap();
        assert_eq!(settings["serverName"], "chat.example.test");
        assert_eq!(settings["port"], 18008);
        assert_eq!(
            settings["image"],
            "ghcr.io/element-hq/synapse@sha256:pinned"
        );
        let container = settings["container"].as_str().unwrap();
        assert!(container.starts_with("jait-matrix-"));
        assert_eq!(container.len(), "jait-matrix-".len() + 10);
    }

    #[test]
    fn start_creates_network_and_loopback_only_container() {
        let project = TempProject::new();
        let runtime = FakeRuntime::new();
        init_project(&project, &runtime);
        runtime.calls.borrow_mut().clear();
        // existing inspect (null), network inspect (null), network create, run -d
        runtime.push(Ok(None));
        runtime.push(Ok(None));
        runtime.push(Ok(None));
        runtime.push(Ok(None));
        let root = project.0.to_string_lossy().into_owned();
        let (code, out, err) = invoke(&["start", "--project-root", &root], &runtime);
        assert_eq!(code, 0, "{err}");
        assert!(out.contains("Matrix client URL: http://localhost:18008"));
        let network = container_name(&project.0.join(".jait/artifacts/matrix"));
        let calls = runtime.calls.borrow();
        assert_eq!(calls[1], ["network", "inspect", &network]);
        assert_eq!(calls[2], ["network", "create", &network]);
        let run = &calls[3];
        assert_eq!(run[0], "run");
        assert!(run.windows(2).any(|args| args == ["--network", &network]));
        assert!(run.contains(&"127.0.0.1:18008:8008".to_owned()));
        assert!(!run.contains(&"0.0.0.0:18008:8008".to_owned()));
        assert!(run.contains(&"unless-stopped".to_owned()));
        assert!(!run[3..].contains(&"--rm".to_owned()));
    }

    #[test]
    fn status_requires_ready_matrix_api() {
        let project = TempProject::new();
        let mut runtime = FakeRuntime::new();
        init_project(&project, &runtime);
        runtime.push(Ok(Some("running".to_owned())));
        runtime.http = Some((503, String::new()));
        let root = project.0.to_string_lossy().into_owned();
        let (code, out, err) = invoke(&["status", "--project-root", &root], &runtime);
        assert_eq!(code, 1);
        assert_eq!(out, "running\n");
        assert_eq!(
            err.trim_end(),
            "Matrix client API is not ready yet. Inspect logs."
        );
    }

    #[test]
    fn stop_and_register_bridge_cover_exact_effects() {
        let project = TempProject::new();
        let runtime = FakeRuntime::new();
        init_project(&project, &runtime);
        runtime.calls.borrow_mut().clear();
        let root = project.0.to_string_lossy().into_owned();
        let (code, _, err) = invoke(&["stop", "--project-root", &root], &runtime);
        assert_eq!(code, 0, "{err}");
        assert_eq!(runtime.calls.borrow()[0][0], "stop");

        let source = project.0.join("registration.yaml");
        fs::write(&source, "id: bridge\n").unwrap();
        runtime.calls.borrow_mut().clear();
        let (code, out, err) = invoke(
            &[
                "register-bridge",
                "bridge-1",
                "registration.yaml",
                "--project-root",
                &root,
            ],
            &runtime,
        );
        assert_eq!(code, 0, "{err}");
        assert!(out.contains("Registered bridge."));
        assert!(!out.contains("id: bridge"));
        let target = project
            .0
            .join(".jait/artifacts/matrix/appservices/bridge-1.yaml");
        assert_eq!(fs::read_to_string(&target).unwrap(), "id: bridge\n");
        let calls = runtime.calls.borrow();
        let configure = calls.last().unwrap();
        assert_eq!(configure[0], "run");
        assert!(configure.contains(&"python".to_owned()));
        assert!(
            configure
                .last()
                .unwrap()
                .contains("/data/appservices/bridge-1.yaml")
        );
        drop(calls);

        runtime.calls.borrow_mut().clear();
        let (code, _, err) = invoke(
            &[
                "register-bridge",
                "bridge-1",
                "registration.yaml",
                "--project-root",
                &root,
            ],
            &runtime,
        );
        assert_eq!(code, 1);
        assert_eq!(
            err.trim_end(),
            "That bridge is already registered. Existing registration preserved."
        );
        assert!(runtime.calls.borrow().is_empty());
        assert_eq!(fs::read_to_string(&target).unwrap(), "id: bridge\n");
    }
}
