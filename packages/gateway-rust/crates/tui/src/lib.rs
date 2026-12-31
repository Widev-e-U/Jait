//! Native Rust multi-pane workspace TUI for Jait (`jait-tui`).
//!
//! Pure-Rust MIT client built on `ratatui`, `crossterm`, and `vt100` (behind
//! [`emulator::TerminalEmulator`]), providing:
//! - urgency-sorted sidebar (`blocked > error > done > working > idle`),
//! - tabbed recursive split panes hosting Jait views and live embedded terminals,
//! - observe-only Peek overlays and persistent per-tab floating shells,
//! - declarative live-reloading JSON layout and keybinding configs with rollback
//!   and an unbindable emergency reset chord,
//! - gateway-native agent UI/TUI control with deterministic `tui.snapshot` rendering.

pub mod config;
pub mod control;
pub mod emulator;
pub mod gateway;
pub mod osc;
pub mod render;
pub mod workspace;
