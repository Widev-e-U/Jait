//! Network I/O is outside the database lane. All destinations get the same
//! bounded worker and result decoder. A failed transport cannot become local.
use super::{BLOCKED, Dispatch, Machines, UNAVAILABLE};
use crate::{
    execution::process_runner::{ProcessCancellation, ProcessPool, ProcessRequest},
    services::machines::{ADMIN, LOGIN, Maintenance, Target, valid_secret},
    tools::ssh_tools::shell_single_quote,
    ws::ProviderDispatchCheck,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    io::{self, Cursor, Write},
    num::NonZeroU16,
    sync::LazyLock,
    time::Duration,
};

const WORKER_ERROR: &str =
    "Worker unavailable. Check Python 3, the non-root account and checkout folder.";
const ADMIN_ERROR: &str = "Maintenance failed. Check the service, admin grant and password.";
const PREFIX: &str = "JAIT_MACHINE_V1 ";
const COMMON: &str = include_str!("worker/common.py");

/// The command is also used on desktop nodes where cmd.exe has a short
/// command-line limit. Package only the selected entry point, once.
fn packed(source: &str) -> String {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file(
        "worker.py",
        zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated),
    )
    .expect("in-memory worker");
    writeln!(zip, "{COMMON}\n{source}").expect("in-memory worker");
    let bytes = zip.finish().expect("in-memory worker").into_inner();
    format!(
        "import io,base64,zipfile;exec(zipfile.ZipFile(io.BytesIO(base64.b64decode('{}'))).read('worker.py'))",
        STANDARD.encode(bytes)
    )
}

#[derive(Clone, Copy)]
pub(super) enum Operation {
    Doctor,
    Job,
    Frame,
    Control,
}
impl Operation {
    fn source(self, windows: bool) -> &'static str {
        static DOCTOR: LazyLock<String> =
            LazyLock::new(|| packed(include_str!("worker/doctor.py")));
        static JOB: LazyLock<String> = LazyLock::new(|| {
            packed(concat!(
                include_str!("worker/posix.py"),
                "\n",
                include_str!("worker/job.py")
            ))
        });
        static WINDOWS_JOB: LazyLock<String> = LazyLock::new(|| {
            packed(concat!(
                include_str!("worker/windows.py"),
                "\n",
                include_str!("worker/job.py")
            ))
        });
        static CONTROL: LazyLock<String> =
            LazyLock::new(|| packed(include_str!("worker/control.py")));
        static FRAME: LazyLock<String> = LazyLock::new(|| packed(include_str!("worker/frame.py")));
        match self {
            Self::Doctor => &DOCTOR,
            Self::Job if windows => &WINDOWS_JOB,
            Self::Job => &JOB,
            Self::Frame => &FRAME,
            Self::Control => &CONTROL,
        }
    }
}

#[cfg(test)]
#[test]
fn windows_launchers_fit_cmd_with_a_normal_task_and_full_cleanup_batch() {
    let job = "018da568-72d8-775c-8379-fbc1ac664055";
    for (op, mut args) in [
        (
            Operation::Doctor,
            json!({"tools":crate::services::machines::CHECK_TOOLS,
            "expired":vec![job;32],"service":null}),
        ),
        (
            Operation::Job,
            json!({"job":job, "command":"cargo test --workspace", "budget":{
            "cpu":4, "memoryMib":8192, "diskMib":8192, "reserveDiskMib":16384,
            "timeoutSeconds":3600,"isolated":true,"strictLimits":false
        }, "desktop":false,"leaseSeconds":65,"revision":"a".repeat(64)}),
        ),
        (Operation::Control, json!({"job":job,"signal":"stop"})),
    ] {
        args["directory"] = json!(r"C:\Users\worker\Projects\Development\example");
        let payload = STANDARD.encode(serde_json::to_vec(&args).unwrap());
        let command = format!(r#"python -I -c "{}" {payload}"#, op.source(true));
        assert!(
            command.len() < 8100,
            "Windows launcher size: {}",
            command.len()
        );
    }
}

/// The service's job and probe permits bound concurrency. ProcessPool
/// closes on a dropped capture with uncertain cleanup, so keep that failure
/// scoped to one operation. An unrelated machine can still stop its job.
fn capture_pool() -> ProcessPool {
    ProcessPool::new(NonZeroU16::MIN)
}

fn environment() -> HashMap<String, String> {
    [
        "PATH",
        "HOME",
        "LANG",
        "LC_ALL",
        "RUSTUP_HOME",
        "SystemRoot",
        "SYSTEMROOT",
        "WINDIR",
        "COMSPEC",
        "PATHEXT",
        "USERPROFILE",
        "XDG_RUNTIME_DIR",
        "DBUS_SESSION_BUS_ADDRESS",
    ]
    .into_iter()
    .filter_map(|k| std::env::var(k).ok().map(|v| (k.to_owned(), v)))
    .collect()
}

fn decode(op: Operation, data: &[u8]) -> Result<Value, &'static str> {
    if data.len() > 512 * 1024 {
        return Err(WORKER_ERROR);
    }
    let raw = std::str::from_utf8(data).map_err(|_| WORKER_ERROR)?.trim();
    let result: Value = serde_json::from_str(raw.strip_prefix(PREFIX).ok_or(WORKER_ERROR)?)
        .map_err(|_| WORKER_ERROR)?;
    if let Some(reason) = result.get("error") {
        // These are explicit pre-dispatch refusals from the embedded
        // worker. The job owner can safely release its reservation.
        if matches!(op, Operation::Job)
            && matches!(reason.as_str(), Some("revision" | "disk" | "checkout"))
        {
            return Ok(result);
        }
        return Err(match reason.as_str() {
            Some("frame") => "Private display is not ready.",
            _ => WORKER_ERROR,
        });
    }
    Ok(result)
}

pub(super) fn permit_spawn(
    check: ProviderDispatchCheck,
) -> impl for<'a> Fn(&'a ProcessRequest) -> futures_util::future::BoxFuture<'a, io::Result<()>>
+ Send
+ Sync {
    move |_| {
        let check = check.clone();
        Box::pin(async move {
            if check().await {
                Ok(())
            } else {
                Err(io::Error::other(BLOCKED))
            }
        })
    }
}

impl Machines {
    async fn secret(
        &self,
        dispatch: &Dispatch,
        kind: &'static str,
    ) -> Result<String, &'static str> {
        let id = dispatch.machine.id.clone();
        let owner = dispatch.owner.clone();
        let vault = self.vault.clone();
        self.auth
            .with_database(move |db| vault.machine_value(db, &owner, kind, &id))
            .await
            .ok()
            .flatten()
            .filter(|s| valid_secret(s))
            .ok_or("Saved machine credential unavailable. Review the connection.")
    }

    async fn local(
        &self,
        d: &Dispatch,
        argv: Vec<String>,
        input: Option<Vec<u8>>,
        cancel: ProcessCancellation,
        private: bool,
    ) -> Result<Vec<u8>, &'static str> {
        let error = if private { ADMIN_ERROR } else { WORKER_ERROR };
        let check = permit_spawn(d.check.clone());
        let reply = capture_pool()
            .run_captured_revalidated_async(
                ProcessRequest {
                    argv,
                    cwd: d.machine.config.directory.clone().into(),
                    environment: if private {
                        HashMap::from([
                            ("PATH".into(), "/usr/bin:/bin".into()),
                            ("LANG".into(), "C".into()),
                        ])
                    } else {
                        environment()
                    },
                    input,
                    timeout: d.timeout,
                    output_limit: 512 * 1024,
                },
                cancel,
                &check,
            )
            .await
            .map_err(|_| error)?;
        if reply.cancelled
            || reply.timed_out
            || reply.exit_code != Some(0)
            || (!private && reply.truncated)
        {
            return Err(error);
        }
        Ok(reply.stdout)
    }

    #[cfg(unix)]
    async fn ssh(
        &self,
        d: &Dispatch,
        command: String,
        input: Option<Vec<u8>>,
        cancel: ProcessCancellation,
    ) -> Result<Vec<u8>, &'static str> {
        let login = if d.machine.config.target.login_key().is_some() {
            Some(self.secret(d, LOGIN).await?)
        } else {
            None
        };
        super::ssh::run(&capture_pool(), d, command, login, input, cancel).await
    }
    #[cfg(not(unix))]
    async fn ssh(
        &self,
        _: &Dispatch,
        _: String,
        _: Option<Vec<u8>>,
        _: ProcessCancellation,
    ) -> Result<Vec<u8>, &'static str> {
        Err("SSH workers require an OpenSSH gateway on Unix.")
    }

    async fn paired(
        &self,
        d: &Dispatch,
        node: &str,
        tool: &str,
        args: Value,
        cancel: ProcessCancellation,
    ) -> Result<Value, &'static str> {
        let hub = self.hub().ok_or(UNAVAILABLE)?;
        let reply = tokio::select! {biased;
            _=cancel.wait_cancelled()=>return Err(BLOCKED),
            reply=hub.request_tool_op_with_timeout(&d.owner,node,tool,args,&d.session,Some(&d.machine.config.directory),
                d.timeout+Duration::from_secs(3),Some(d.check.clone()))=>reply.map_err(|_|UNAVAILABLE)?
        };
        if reply["ok"] != true
            || reply["data"]["timedOut"] == true
            || reply["data"]["truncated"] == true
        {
            return Err(WORKER_ERROR);
        }
        Ok(reply)
    }

    pub(super) async fn worker(
        &self,
        d: &Dispatch,
        op: Operation,
        mut args: Value,
        cancel: ProcessCancellation,
    ) -> Result<Value, &'static str> {
        if !(d.check)().await {
            return Err(BLOCKED);
        }
        args["directory"] = json!(d.machine.config.directory);
        let binary = if d.windows { "python" } else { "python3" };
        let program = op.source(d.windows);
        let payload = STANDARD.encode(serde_json::to_vec(&args).map_err(|_| WORKER_ERROR)?);
        // Program and base64 use no command substitution or interpolation.
        let command = format!(r#"{binary} -I -c "{program}" {payload}"#);
        if d.windows && command.len() > 8100 && !matches!(d.machine.config.target, Target::Gateway)
        {
            if matches!(op, Operation::Job) {
                return Ok(json!({"error":"commandLength"}));
            }
            return Err("This command is too long for the Windows shell.");
        }
        let response = match &d.machine.config.target {
            Target::Gateway => {
                self.local(
                    d,
                    vec![
                        binary.into(),
                        "-I".into(),
                        "-c".into(),
                        program.into(),
                        payload,
                    ],
                    None,
                    cancel,
                    false,
                )
                .await?
            }
            Target::Ssh { .. } => self.ssh(d, command, None, cancel).await?,
            Target::Node { node_id } => {
                let reply = self
                    .paired(
                        d,
                        node_id,
                        "execute",
                        json!({"command":command,"timeout":d.timeout.as_millis() as u64,
                    "cwd":d.machine.config.directory}),
                        cancel,
                    )
                    .await?;
                let output = reply["data"]["output"]
                    .as_str()
                    .or_else(|| reply["message"].as_str())
                    .ok_or(WORKER_ERROR)?;
                return decode(op, output.as_bytes());
            }
        };
        decode(op, &response)
    }

    /// The caller selects only a checked enum. A privileged run never gets
    /// model text, a terminal, task environment or a captured result.
    pub(super) async fn maintenance(
        &self,
        mut d: Dispatch,
        action: Maintenance,
    ) -> Result<(), &'static str> {
        if d.windows || !(d.check)().await {
            return Err(BLOCKED);
        }
        if let Maintenance::Restart { unit } = &action
            && d.machine.config.policy.service.as_ref() != Some(unit)
        {
            return Err(BLOCKED);
        }
        d.timeout = Duration::from_secs(action.seconds() + 5);
        let password = if d.machine.uses_admin_password {
            Some(self.secret(&d, ADMIN).await?)
        } else {
            None
        };
        let argv = action.argv(password.is_some())?;
        let cancel = ProcessCancellation::default();
        if let Target::Node { node_id } = &d.machine.config.target {
            if !d.private_admin {
                return Err(
                    "Use a paired Linux node with an encrypted connection for maintenance.",
                );
            }
            self.paired(
                &d,
                node_id,
                "terminal.machine-service",
                json!({"action":action,"password":password}),
                cancel,
            )
            .await
            .map_err(|_| ADMIN_ERROR)?;
            return Ok(());
        }
        let input = password.map(|p| format!("{p}\n").into_bytes());
        match &d.machine.config.target {
            Target::Gateway => self.local(&d, argv, input, cancel, true).await.map(|_| ()),
            Target::Ssh { .. } => {
                let command = argv
                    .iter()
                    .map(|s| shell_single_quote(s))
                    .collect::<Vec<_>>()
                    .join(" ");
                self.ssh(&d, format!("exec {command}"), input, cancel)
                    .await
                    .map(|_| ())
                    .map_err(|_| ADMIN_ERROR)
            }
            Target::Node { .. } => Err(BLOCKED),
        }
    }
}
