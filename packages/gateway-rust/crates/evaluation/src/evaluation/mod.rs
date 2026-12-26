//! Evaluation support (native port of `packages/gateway/src/evaluation/*`).

pub mod agent_eval;
pub mod agent_eval_batch;
pub mod agent_eval_execution;
pub mod isolated_gateway;

// Compile the unregistered transport only for its focused draft tests.
#[cfg(test)]
// Staged chat transport for isolated evaluation runs; no caller wired yet.
#[allow(dead_code)]
mod agent_eval_chat;
