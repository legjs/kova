/// The product's version, from the root package's `Cargo.toml`.
///
/// `--version` reports the build script's richer `-dev+commit` string; the
/// update check compares against this plain release version, which is also
/// what the release tags carry.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub mod cli_i18n;
pub mod config;
pub mod credential;
pub mod discover;
pub mod doctor;
pub mod exec;
pub mod git;
pub mod guard;
pub mod init;
pub mod installed;
pub mod local;
pub mod mcp;
pub mod paths;
pub mod provider;
pub mod publish;
pub mod repos;
pub mod resolve;
pub mod shim;
pub mod sources;
pub mod sync;
pub mod uninstall;
