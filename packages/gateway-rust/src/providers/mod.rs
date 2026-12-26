//! Model/provider protocols and capabilities belong here, behind a common stream API.
//! Reuse pooled HTTP clients; use local protocol peers for deterministic acceptance.

pub mod acp_terminal;
pub mod jait_mcp;
pub mod paired_mcp;
pub mod registry;
pub mod todo_result;

pub mod opencode_credentials;
pub mod snapshot;

pub mod login_terminal;
pub mod provider_auth;
pub mod provider_isolation;
pub mod provider_retry;

pub mod pi_mcp_provision;

pub mod codex_event_mapper;

pub mod usage;

pub mod acp_registry;

pub mod acp_binary_launcher;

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

pub mod session_idle;
pub mod session_process;
pub mod session_supervisor;
pub mod session_supervisor_registry;
pub(crate) mod tool_surface;

pub mod contracts;
pub mod index;
pub mod jait_provider;
pub mod ollama_stream;
