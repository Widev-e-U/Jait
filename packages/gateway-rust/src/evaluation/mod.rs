//! Evaluation support (native port of `packages/gateway/src/evaluation/*`).

pub use jait_gateway_evaluation::evaluation::{
    agent_eval, agent_eval_batch, agent_eval_execution, isolated_gateway,
};

pub mod isolated_gateway_child;

// Linux capability primitives; runtime handoff and recovery are not yet wired.
#[cfg(target_os = "linux")]
pub mod cgroup_observation;
#[cfg(target_os = "linux")]
pub mod descriptor_transfer;
#[cfg(target_os = "linux")]
pub mod recovery;
