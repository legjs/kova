//! The kova GUI: a desktop app for reading and editing `accounts.toml`.
//!
//! The app is written with CPUI, an immediate-mode framework that renders on
//! the CPU. Every frame rebuilds the interface from the app's state, so there
//! is no retained widget tree and no callbacks: a button reports that it was
//! clicked by the value it evaluates to.
//!
//! The tests in this crate run offscreen -- through `Context` and `Offscreen`,
//! with no window opened and no display needed -- so the whole suite runs in
//! CI on a machine with no screen. `config_edit` and `model` are free of the
//! framework entirely.

pub mod accounts_dialog;
pub mod accounts_view;
pub mod app;
pub mod auth_session;
pub mod changelog;
pub mod config_edit;
pub mod credentials;
pub mod doctor_view;
pub mod file_icons;
pub mod files;
mod files_view;
pub mod highlight;
pub mod history;
pub mod i18n;
pub mod inspector;
pub mod macos_dialog;
pub mod macos_status;
pub mod macos_updates;
pub mod markdown;
pub mod material_icons;
pub mod messages;
pub mod model;
pub mod open_with;
pub mod remote_auth;
pub mod remote_http;
pub mod remote_repo;
pub mod remote_session;
pub mod repos_cache;
pub mod repos_view;
pub mod settings;
pub mod settings_dialog;
pub mod theme;
pub mod update_check;
pub mod widgets;
