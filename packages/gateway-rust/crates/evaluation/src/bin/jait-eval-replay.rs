use jait_gateway_evaluation::evaluation::agent_eval_batch::run_batch;
use std::{env, fs::File, io, process::ExitCode};

const USAGE: &str = "Usage: jait-eval-replay [--trajectory-jsonl] <batch.json>";

fn run() -> io::Result<bool> {
    let mut args = env::args_os().skip(1);
    let first = args.next();
    if first.as_deref() == Some("--help".as_ref()) && args.len() == 0 {
        println!("{USAGE}");
        return Ok(true);
    }
    let trajectory = first.as_deref() == Some("--trajectory-jsonl".as_ref());
    let path = if trajectory { args.next() } else { first };
    let path = path.filter(|path| !path.to_string_lossy().starts_with('-'));
    let Some(path) = path.filter(|_| args.len() == 0) else {
        return Err(io::Error::other(USAGE));
    };
    run_batch(File::open(path)?, io::stdout().lock(), trajectory)
}

fn main() -> ExitCode {
    match run() {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(error) => {
            eprintln!("{error}");
            ExitCode::from(2)
        }
    }
}
