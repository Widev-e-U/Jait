use jait_gateway_build_tools::matrix_stack_cli::{NativeMatrixRuntime, run};
use std::io;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let runtime = NativeMatrixRuntime;
    let mut stdout = io::stdout().lock();
    let mut stderr = io::stderr().lock();
    let code = run(&args, &runtime, &mut stdout, &mut stderr);
    ExitCode::from(u8::try_from(code).unwrap_or(1))
}
