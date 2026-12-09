//! The gitwho GUI: a desktop app for reading and editing `accounts.toml`.
//!
//! The tests in this crate run offscreen -- through `gpui`'s test context, with
//! no window opened -- so the whole suite runs in CI without a display. Only
//! `config_edit` is free of gpui entirely; the panels are gpui views, and
//! their tests drive them through the test context rather than through a
//! rendered frame.

pub mod accounts_panel;
pub mod app;
pub mod config_edit;
pub mod doctor_panel;
pub mod resolve_panel;
