//! Shared gateway configuration, contracts, and pure helpers.

pub mod app_config;
pub mod config;
pub mod contracts;
pub mod coordination;
pub mod health;
pub mod nodes;
pub mod observability;
pub mod prompts;
pub mod sessions;
pub mod state_directory;
pub mod text;
pub mod time;
pub mod transport;

pub const VERSION: &str = env!("JAIT_GATEWAY_VERSION");
