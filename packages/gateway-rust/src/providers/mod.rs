//! Model/provider protocols and capabilities belong here, behind a common stream API.
//! Reuse pooled HTTP clients; use local protocol peers for deterministic acceptance.

pub use jait_gateway_providers::providers::{
    acp_binary_launcher, acp_registry, codex_event_mapper, jait_mcp, provider_isolation,
    provider_retry, session_idle, session_process, session_supervisor, session_supervisor_registry,
    snapshot, usage,
};

pub mod acp_terminal;
pub mod paired_mcp;
pub mod registry;
pub mod todo_result;

pub mod opencode_credentials;

pub mod login_terminal;
pub mod provider_auth;

pub mod pi_mcp_provision;

pub mod model_fetchers;

pub mod remote_cli;

pub mod openai_stream;

pub mod copilot;

pub mod context_control;

pub mod steering_dispatcher;

pub(crate) mod account_process;
pub mod acp_adapter;
mod acp_code_mode;
pub mod acp_provider;
pub mod db_accounts;
pub mod http_probes;
pub mod registry_runtime;
#[cfg(target_os = "linux")]
pub(crate) mod vibe_usage;

pub(crate) mod tool_surface;

pub mod contracts;
pub mod index;
pub mod jait_provider;
pub mod ollama_stream;
