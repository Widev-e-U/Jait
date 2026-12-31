pub use jait_gateway_security::{
    agent_sandbox_owner, assessment_lease, contracts, http_auth, ownership, path_guard,
    preview_token, request_origin, ssrf_guard, worktree_sandbox,
};

mod agent_outgoing;
pub mod control_access;
pub(crate) mod mcp_settings_access;
pub mod trust_engine;
pub mod ws_verifier;

pub mod trust_worker;

// Staged primitive only; no runtime authority or tool integration.
#[allow(dead_code)]
pub(crate) mod scoped_file;
pub(crate) mod project_source_restrictions;

pub mod tool_permissions;

pub mod consent_manager;
// Staged bookkeeping only; it grants no authority and has no route integration.
#[allow(dead_code)]
pub(crate) mod consent_batch_operation;
// Staged consent-replay surface: the store and lifecycle are not yet wired to
// request handling, so their items are dead code by construction.
#[allow(dead_code)]
pub(crate) mod consent_replay;
#[allow(dead_code)]
pub(crate) mod consent_replay_lifecycle;
#[allow(dead_code)]
pub(crate) mod consent_replay_store;

pub mod tool_profiles;

pub mod consent_executor;
pub(crate) mod project_tool_batch;

pub mod sandbox_background_process;

pub mod sandbox_host;
pub mod sandbox_manager;

pub mod engines;
pub mod host_software;
pub mod index;
pub mod protocols;
#[cfg(windows)]
pub(crate) mod windows_file;
