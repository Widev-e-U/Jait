//! Process lifecycle and bounded work. Domain services do not own the runtime.
pub mod blocking;
pub mod boot_services;
pub(crate) mod external_mcp;
#[cfg(target_os = "linux")]
pub(crate) mod secret_files;
mod server;
mod utcp;

pub use server::Gateway;

pub mod command;

mod provider_updates;

pub mod application;
#[cfg(windows)]
mod windows_database_ownership;

mod skill_review;
pub mod skills_mount;

pub mod git_mount;
pub mod git_network;
pub mod team_chat_mount;
pub mod tools_mount;

pub(crate) mod account_tools;
pub(crate) mod acp_mcp;
pub(crate) mod auto_provider;
mod browser_cursor;
mod browser_fast_click;
mod browser_sessions;
mod browser_tools;
#[cfg(unix)]
mod browser_workflows;
pub mod channels_host;
pub mod channels_mount;
pub mod chat_acp;
pub(crate) mod chat_attachments;
mod chat_compaction;
pub(crate) mod chat_completion;
mod chat_history_import;
mod chat_instructions;
#[cfg(target_os = "linux")]
pub(crate) mod chat_loop_gate;
#[cfg(target_os = "linux")]
pub(crate) mod chat_loop_guard;
mod chat_memory;
pub(crate) use chat_memory::search_temporary;
mod chat_recovery;
pub mod chat_settings;
pub mod chat_terminal;
pub mod chat_tools;
pub mod consent_mount;
pub mod consent_ws;
mod floorplan_tools;
mod homeassistant;
pub(crate) mod machines;
#[cfg(unix)]
pub use machines::askpass_entry;
pub(crate) mod mail_tools;
pub mod maintenance_mount;
mod meeting_provider;
pub mod mobile_mount;
pub mod node_ws;
pub mod paired_provider;
pub(crate) mod plan_integration;
pub(crate) mod plan_tools;
pub(crate) mod plugins_host;
mod playwright_node_bridge;
#[cfg(unix)]
pub mod preview_authority;
#[cfg(unix)]
mod preview_chat;
#[cfg(unix)]
pub mod preview_docker;
#[cfg(unix)]
pub mod preview_managed;
pub mod preview_mount;
#[cfg(target_os = "linux")]
pub(crate) mod preview_native;
#[cfg(unix)]
mod preview_network;
#[cfg(unix)]
pub mod preview_origin_relay;
pub mod primary_link;
#[cfg(unix)]
mod project_search_tool;
mod project_watch;
pub(crate) mod query_tools;
mod repository_generation;
/// Per-chat waiting state (`session-wait.updated` / `session-wait.snapshot`).
mod session_title;
pub mod session_waits_host;
pub(crate) mod sub_agent;
pub mod terminal_ws;
pub mod ui_control;

pub mod chat_turn;

pub mod chat_store;

#[cfg(test)]
mod chat_flow_tests;

pub mod chat_sessions;
pub(crate) mod temporary_chat;

pub(crate) mod execution_sessions;

pub(crate) mod chat_edit_history;
pub mod chat_projection;

pub mod chat_config;

pub mod chat_events;

#[cfg(test)]
mod chat_application_tests;

pub mod api_contracts;

/// Inactive WebSocket transport; callers must supply trusted authority and supervise shutdown.
pub mod ws_transport;

/// GPT Live relay at `/ws/voice-assistant`, mounted with the WebSocket transport.
pub mod voice_assistant_ws;

pub mod web_ui;

#[cfg(all(test, target_os = "linux"))]
mod live_file_smoke;
