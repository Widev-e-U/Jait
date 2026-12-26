//! Native gateway. See docs/gateway-rust-architecture.md for ownership and stack decisions.
//! Reserved domain modules define boundaries; they do not represent migrated features.
//!
//! `result_large_err` is allowed crate-wide: axum handlers return `Response`
//! directly, and helper functions carry that same type in their `Err` variant.
#![allow(clippy::result_large_err)]
pub mod assessments;
pub mod bundle_web;
mod channels;
pub mod copy_shell_integration;
// Compiled in the lib as well as through src/bin/jait-embed-shell-integration.rs,
// so the contract crate can link the asset generator instead of it existing
// only behind a bin-local `#[path]` include.
pub mod embed_shell_integration;
pub mod evaluation;
pub mod execution;
pub mod integrations;
pub mod memory;
pub mod network_scan;
pub mod os_control;
pub mod packaging;
pub mod providers;
pub mod routes;
pub mod runtime;
pub mod scheduler;
pub mod security;
pub mod services;
pub mod surfaces;
pub mod tools;
pub mod update;
pub mod ws;
pub mod ws_user_authority;

pub use jait_gateway_core::{
    app_config, config, contracts, coordination, health, nodes, observability, prompts, sessions,
    state_directory, time, transport,
};
pub use jait_gateway_db::{db, identifiers};

use jait_gateway_core::text;

// Preserve the public API used by the existing native acceptance suite.
pub use runtime::Gateway;
pub use jait_gateway_core::VERSION;
pub mod plugins;

pub mod context_overhead;

pub mod small_utils;

pub mod cli_args;
pub mod cli_doctor;
pub mod cli_host;
pub mod matrix_stack_cli;

pub mod voice;

pub mod voice_assistant;

pub mod pty_broker_client;
