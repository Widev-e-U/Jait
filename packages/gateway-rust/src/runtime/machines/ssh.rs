//! OpenSSH is only run against an enrolled target. No config, implicit host
//! enrollment, agent forwarding, interactive prompts or destination fallback.
use super::{Dispatch, permit_spawn};
use crate::{
    execution::process_runner::{ProcessCancellation, ProcessPool, ProcessRequest},
    services::machines::{Target, permitted_ip, valid_secret},
};
use std::{
    collections::HashMap,
    io::{self, Read, Write},
    net::IpAddr,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::{io::AsyncWriteExt, net::UnixListener, time::timeout};

const SOCKET: &str = "JAIT_MACHINE_ASKPASS_SOCKET";
const FAILED: &str = "SSH connection failed. Check the host key, login method and network.";
const ACCESS: &str = "SSH authentication or host verification failed. Review the saved connection.";

/// The gateway executable doubles as OpenSSH's private askpass helper.
/// No secret or user material is placed in its command line or environment.
pub fn askpass_entry() -> Option<bool> {
    let socket = std::env::var_os(SOCKET)?;
    let prompt = std::env::args_os().nth(1)?;
    let allowed = prompt
        .to_string_lossy()
        .trim_end()
        .to_ascii_lowercase()
        .ends_with("password:")
        && std::env::var("SSH_ASKPASS_REQUIRE").as_deref() == Ok("force");
    Some(allowed && answer(Path::new(&socket)).is_ok())
}

fn answer(socket: &Path) -> io::Result<()> {
    let mut stream = std::os::unix::net::UnixStream::connect(socket)?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    write_answer(&mut stream, io::stdout().lock())
}

fn write_answer(mut stream: impl Read, mut out: impl Write) -> io::Result<()> {
    let mut line = String::new();
    Read::by_ref(&mut stream)
        .take(1026)
        .read_to_string(&mut line)?;
    if !valid_secret(&line) {
        return Err(io::Error::other("Private input unavailable"));
    }
    out.write_all(line.as_bytes())?;
    out.write_all(b"\n")
}

struct TrustDir(PathBuf);
impl TrustDir {
    fn new(key: &str) -> io::Result<Self> {
        let path = std::env::temp_dir().join(format!("jm-{}", uuid::Uuid::new_v4().simple()));
        // OpenSSH expands special characters in known-hosts paths.
        if !path.is_absolute()
            || !path
                .as_os_str()
                .as_encoded_bytes()
                .iter()
                .all(|b| b.is_ascii_alphanumeric() || b"/_-.".contains(b))
        {
            return Err(io::Error::other("Unsafe SSH temporary path"));
        }
        std::fs::DirBuilder::new().mode(0o700).create(&path)?;
        let dir = Self(path);
        std::fs::write(dir.0.join("hosts"), format!("jait-pinned {key}\n"))?;
        Ok(dir)
    }
}
impl Drop for TrustDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(self.0.join("input"));
        let _ = std::fs::remove_file(self.0.join("hosts"));
        let _ = std::fs::remove_dir(&self.0);
    }
}

async fn destination(host: &str, port: u16) -> Result<IpAddr, &'static str> {
    if let Ok(ip) = host.parse() {
        return permitted_ip(ip).then_some(ip).ok_or(FAILED);
    }
    let mut answers = timeout(
        Duration::from_secs(4),
        tokio::net::lookup_host((host, port)),
    )
    .await
    .map_err(|_| FAILED)?
    .map_err(|_| FAILED)?;
    let ip = answers.next().ok_or(FAILED)?.ip();
    if !permitted_ip(ip) || answers.any(|a| !permitted_ip(a.ip())) {
        return Err(FAILED);
    }
    // Connect by literal address. The name is never resolved a second time.
    Ok(ip)
}

fn argv(
    dir: &Path,
    username: &str,
    ip: IpAddr,
    port: u16,
    login: bool,
    command: String,
) -> Vec<String> {
    let mut args = vec![
        "/usr/bin/ssh".into(),
        "-F".into(),
        "/dev/null".into(),
        "-T".into(),
        "-a".into(),
        "-x".into(),
        "-p".into(),
        port.to_string(),
    ];
    for option in [
        "HostKeyAlias=jait-pinned",
        "StrictHostKeyChecking=yes",
        "VerifyHostKeyDNS=no",
        "CheckHostIP=no",
        "UpdateHostKeys=no",
        "GlobalKnownHostsFile=/dev/null",
        "KnownHostsCommand=none",
        "ControlMaster=no",
        "ControlPath=none",
        "ProxyCommand=none",
        "PermitLocalCommand=no",
        "ClearAllForwardings=yes",
        "ConnectTimeout=6",
        "ConnectionAttempts=1",
        "ServerAliveInterval=10",
        "ServerAliveCountMax=2",
        "NumberOfPasswordPrompts=1",
        "KbdInteractiveAuthentication=no",
        "IdentitiesOnly=yes",
        if login {
            "PreferredAuthentications=password"
        } else {
            "PreferredAuthentications=publickey"
        },
        if login {
            "BatchMode=no"
        } else {
            "BatchMode=yes"
        },
    ] {
        args.extend(["-o".to_owned(), option.to_owned()]);
    }
    args.extend([
        "-o".into(),
        format!("UserKnownHostsFile={}", dir.join("hosts").display()),
        "--".into(),
        format!("{username}@{ip}"),
        command,
    ]);
    args
}

/// Recheck the grant at the password prompt too. Approval can disappear
/// while the client and host are negotiating the connection.
async fn deliver_once(
    listener: UnixListener,
    password: String,
    check: crate::ws::ProviderDispatchCheck,
) -> io::Result<()> {
    let (mut client, _) = listener.accept().await?;
    if !check().await {
        return Err(io::Error::other("Machine access changed"));
    }
    client.write_all(password.as_bytes()).await?;
    client.shutdown().await
}

pub(super) async fn run(
    pool: &ProcessPool,
    dispatch: &Dispatch,
    command: String,
    login: Option<String>,
    private_input: Option<Vec<u8>>,
    cancel: ProcessCancellation,
) -> Result<Vec<u8>, &'static str> {
    let target = &dispatch.machine.config.target;
    let Target::Ssh {
        host,
        port,
        host_key,
        username,
        password_login,
        ..
    } = target
    else {
        return Err(FAILED);
    };
    target.validate()?;
    if *password_login != login.is_some() {
        return Err(ACCESS);
    }
    let ip = destination(host, *port).await?;
    let dir = TrustDir::new(host_key).map_err(|_| FAILED)?;
    let mut environment = HashMap::from([
        ("LANG".into(), "C".into()),
        ("PATH".into(), "/usr/bin:/bin".into()),
    ]);
    let listener = if *password_login {
        let path = dir.0.join("input");
        let socket = UnixListener::bind(&path).map_err(|_| FAILED)?;
        environment.insert(
            "SSH_ASKPASS".into(),
            std::env::current_exe()
                .map_err(|_| FAILED)?
                .to_str()
                .ok_or(FAILED)?
                .to_owned(),
        );
        environment.insert("SSH_ASKPASS_REQUIRE".into(), "force".into());
        environment.insert(SOCKET.into(), path.to_str().ok_or(FAILED)?.to_owned());
        Some(socket)
    } else {
        if let Ok(agent) = std::env::var("SSH_AUTH_SOCK") {
            environment.insert("SSH_AUTH_SOCK".into(), agent);
        }
        None
    };
    let request = ProcessRequest {
        argv: argv(&dir.0, username, ip, *port, *password_login, command),
        cwd: dir.0.clone(),
        environment,
        input: private_input,
        timeout: dispatch.timeout,
        output_limit: 512 * 1024,
    };
    let check = permit_spawn(dispatch.check.clone());
    let run = pool.run_captured_revalidated_async(request, cancel, &check);
    tokio::pin!(run);
    let response = if let (Some(socket), Some(secret)) = (listener, login) {
        let deliver = deliver_once(socket, secret, dispatch.check.clone());
        tokio::select! {
            biased;
            result=&mut run=>result,
            delivered=deliver=>{delivered.map_err(|_|ACCESS)?;run.await}
        }
    } else {
        run.await
    }
    .map_err(|_| FAILED)?;
    if response.timed_out || response.cancelled || response.truncated {
        return Err(FAILED);
    }
    if response.exit_code != Some(0) {
        if response.exit_code == Some(255) {
            let stderr = String::from_utf8_lossy(&response.stderr);
            if stderr.contains("Permission denied")
                || stderr.contains("Host key verification failed")
                || stderr.contains("REMOTE HOST IDENTIFICATION HAS CHANGED")
            {
                return Err(ACCESS);
            }
        }
        return Err(FAILED);
    }
    Ok(response.stdout)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn askpass_reads_a_single_bounded_line_or_writes_nothing() {
        let mut output = Vec::new();
        for bad in [
            "",
            "first\nsecond",
            "bad\0input",
            "bad\r",
            &"x".repeat(1025),
        ] {
            assert!(write_answer(bad.as_bytes(), &mut output).is_err());
            assert!(output.is_empty());
        }
        let (mut client, mut server) = std::os::unix::net::UnixStream::pair().unwrap();
        server.write_all(b"private-input").unwrap();
        server.shutdown(std::net::Shutdown::Write).unwrap();
        write_answer(&mut client, &mut output).unwrap();
        assert_eq!(output, b"private-input\n");
        assert!(write_answer(client, &mut output).is_err());
        assert_eq!(output, b"private-input\n");
    }

    #[test]
    fn host_pin_is_private_temporary_and_accepted_by_openssh_configuration() {
        use std::os::unix::fs::PermissionsExt;
        let target = crate::services::machines::tests::ssh();
        let key = target["hostKey"].as_str().unwrap();
        let trust = TrustDir::new(key).unwrap();
        let path = trust.0.clone();
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(
            std::fs::read_to_string(path.join("hosts")).unwrap(),
            format!("jait-pinned {key}\n")
        );
        // -G expands the effective client configuration and exits without
        // opening a connection. Some test builders do not include OpenSSH.
        if Path::new("/usr/bin/ssh").is_file() {
            for login in [false, true] {
                let cmd = argv(
                    &path,
                    "builder",
                    "192.0.2.14".parse().unwrap(),
                    2222,
                    login,
                    "true".into(),
                );
                let output = std::process::Command::new(&cmd[0])
                    .env_clear()
                    .arg("-G")
                    .args(&cmd[1..])
                    .output()
                    .unwrap();
                assert!(
                    output.status.success(),
                    "{}",
                    String::from_utf8_lossy(&output.stderr)
                );
                let options = String::from_utf8(output.stdout).unwrap();
                let has = |s: &str| options.lines().any(|l| l == s);
                assert!(has("stricthostkeychecking true") || has("stricthostkeychecking yes"));
                assert!(has("hostkeyalias jait-pinned"));
                assert!(has("port 2222") && has("user builder") && has("hostname 192.0.2.14"));
                assert!(has(if login {
                    "preferredauthentications password"
                } else {
                    "preferredauthentications publickey"
                }));
                assert!(has(&format!("userknownhostsfile {}/hosts", path.display())));
            }
        }
        drop(trust);
        assert!(!path.exists());
    }

    #[tokio::test]
    async fn password_handoff_rechecks_access_and_closes_after_one_client() {
        use tokio::{io::AsyncReadExt, net::UnixStream};
        for granted in [false, true] {
            let trust = TrustDir::new("fixture public key").unwrap();
            let path = trust.0.join("input");
            let listener = UnixListener::bind(&path).unwrap();
            let check: crate::ws::ProviderDispatchCheck =
                std::sync::Arc::new(move || Box::pin(async move { granted }));
            let client = async {
                let mut stream = UnixStream::connect(&path).await.unwrap();
                let mut received = vec![];
                stream.read_to_end(&mut received).await.unwrap();
                received
            };
            let (sent, received) = timeout(Duration::from_secs(3), async {
                tokio::join!(
                    deliver_once(listener, "fixture-input".into(), check),
                    client
                )
            })
            .await
            .unwrap();
            assert_eq!(sent.is_ok(), granted);
            if granted {
                assert_eq!(received, b"fixture-input");
            } else {
                assert!(received.is_empty());
            }
            assert!(UnixStream::connect(&path).await.is_err());
        }
    }

    #[test]
    fn ssh_pins_target_disables_fallback_and_never_takes_a_secret_argument() {
        let a = argv(
            Path::new("/example"),
            "worker",
            "192.0.2.12".parse().unwrap(),
            2222,
            true,
            "true".into(),
        );
        for option in [
            "BatchMode=no",
            "HostKeyAlias=jait-pinned",
            "StrictHostKeyChecking=yes",
            "PreferredAuthentications=password",
            "NumberOfPasswordPrompts=1",
            "ClearAllForwardings=yes",
            "UserKnownHostsFile=/example/hosts",
            "KbdInteractiveAuthentication=no",
        ] {
            assert!(a.contains(&option.to_owned()), "{option}");
        }
        assert_eq!(&a[a.len() - 3..], ["--", "worker@192.0.2.12", "true"]);
    }
}
