use jait_gateway::cli_host::{CliOutcome, HostEnv, NativeRuntime, run_cli};
use std::path::PathBuf;
use std::process::{Command, ExitCode};

fn delegate_to_gateway_binary(args: &[String]) -> ExitCode {
    let executable = std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(PathBuf::from))
        .map(|directory| {
            directory.join(if cfg!(windows) {
                "jait-gateway.exe"
            } else {
                "jait-gateway"
            })
        });
    let Some(executable) = executable else {
        eprintln!("Unable to locate the native gateway executable.");
        return ExitCode::from(1);
    };
    match Command::new(executable).args(args).status() {
        Ok(status) => ExitCode::from(
            status
                .code()
                .and_then(|code| u8::try_from(code).ok())
                .unwrap_or(1),
        ),
        Err(error) => {
            eprintln!("{error}");
            ExitCode::from(1)
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut env = HostEnv::from_process();
    let runtime = NativeRuntime::new();
    let outcome = {
        let mut stdout = std::io::stdout().lock();
        let mut stderr = std::io::stderr().lock();
        run_cli(&args, &mut env, &runtime, &mut stdout, &mut stderr)
    };
    match outcome {
        CliOutcome::Exit(code) => ExitCode::from(u8::try_from(code).unwrap_or(1)),
        CliOutcome::Serve(_) | CliOutcome::Doctor(_) | CliOutcome::Update(_) => {
            delegate_to_gateway_binary(&args)
        }
    }
}
