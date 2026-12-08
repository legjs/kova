//! Pure-logic layers the gitwho GUI is built on, kept independent of gpui so
//! they can be tested offscreen (see `config_edit`).

pub mod accounts_panel;
pub mod app;
pub mod config_edit;
pub mod doctor_panel;
pub mod resolve_panel;
