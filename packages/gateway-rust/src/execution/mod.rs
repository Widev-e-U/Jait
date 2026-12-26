//! Tool dispatch, child processes, PTY, filesystem and OS execution belong here.
//! Require validated policy/consent before effects; bound output and reap descendants.
//! Generic execution does not grant assessment scope. Execution remains unported.

// The gateway binary uses the host configuration and lifetime guards below.
#[allow(dead_code)]
pub(crate) mod desktop_host_config;
#[allow(dead_code)]
pub(crate) mod desktop_parent_pipe;

pub use desktop_host_config::{DesktopHostConfig, DesktopNetwork};
pub use desktop_parent_pipe::{
    DesktopHostSession, DesktopParentPipe, STOP_BACKSTOP, database_path,
};

#[cfg(unix)]
pub mod local_deploy;

pub use jait_gateway_execution::execution::{
    command_syntax, command_timeout, command_wait, completion_output, matrix_stack, process_runner,
    shell_prompt, smoke_process,
};
