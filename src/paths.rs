//! Where gitwho keeps its own files.
//!
//! Split out of `main.rs` so the answer can be tested against an injected
//! environment. The bug this replaces defaulted a missing `HOME` to an empty
//! path, which made every location *relative* -- gitwho would read
//! `accounts.toml` out of whatever directory it was invoked from. A config
//! anyone can drop into a working tree decides which host is handed which
//! token, so that is a redirect vector, not just a porting gap (R8).

use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};

#[derive(Debug, thiserror::Error)]
pub enum PathError {
    #[error(
        "none of {} is set, so there is no home directory to put kova's files \
         under; set one, or point GITWHO_CONFIG at an explicit path",
        .consulted.join(", ")
    )]
    NoHome {
        /// The variables this layout would have used, in order. Named rather
        /// than fixed, because a Windows user told to set `HOME` would be sent
        /// to a variable the code never reads first.
        consulted: Vec<&'static str>,
    },
}

/// Which platform's convention for per-user files to follow.
///
/// A parameter rather than a `cfg!`, mirroring [`shim::ShimTarget`]: a
/// compile-time switch made the Windows branch unreachable from a test run
/// here, so it was documented as tested while nothing could reach it.
///
/// [`shim::ShimTarget`]: crate::shim::ShimTarget
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layout {
    Unix,
    Windows,
}

impl Layout {
    /// The platform this build runs on. `main` uses it; the tests do not, so
    /// both layouts stay reachable from one machine.
    pub const HOST: Layout = if cfg!(windows) {
        Layout::Windows
    } else {
        Layout::Unix
    };
}

/// How a single variable is looked up.
///
/// A function rather than a map of the whole environment, because building one
/// means decoding every variable in it: `std::env::vars` panics on a single
/// non-Unicode entry, and gitwho runs inside whatever environment git or a
/// shell happened to have. Only the names below are ever read.
pub type Lookup<'a> = dyn Fn(&str) -> Option<OsString> + 'a;

/// The real environment, one variable at a time.
pub fn from_process(var: &str) -> Option<OsString> {
    std::env::var_os(var)
}

/// gitwho's own directory, derived from the environment it is handed.
///
/// Values are taken in a stated order -- `APPDATA` (Windows layout only), then
/// `HOME`, then `USERPROFILE` -- rather than guessed from the platform, so a
/// machine with an unusual setup can be reasoned about from this list alone.
pub fn config_dir(env: &Lookup<'_>, layout: Layout) -> Result<PathBuf, PathError> {
    // Windows keeps per-user application data outside the profile root, and a
    // dotfile directory there would be invisible to every convention on that
    // platform. Unverified: there is no Windows machine to measure on.
    if layout == Layout::Windows {
        if let Some(appdata) = present(env, "APPDATA") {
            return Ok(PathBuf::from(appdata).join("gitwho"));
        }
    }

    let home = present(env, "HOME")
        .or_else(|| present(env, "USERPROFILE"))
        .ok_or_else(|| PathError::NoHome {
            consulted: consulted(layout),
        })?;

    Ok(PathBuf::from(home).join(".config").join("gitwho"))
}

/// What this layout would have read, in the order it would have read it.
fn consulted(layout: Layout) -> Vec<&'static str> {
    match layout {
        Layout::Unix => vec!["HOME", "USERPROFILE"],
        Layout::Windows => vec!["APPDATA", "HOME", "USERPROFILE"],
    }
}

/// The user's home directory.
///
/// `HOME`, or `USERPROFILE` where there is no `HOME` -- the same order
/// [`config_dir`] reads, so a machine with only one of them set behaves the
/// same way everywhere.
///
/// `None` when neither is set, or when the one that is set is empty: an
/// empty `HOME=` is a shell clearing the variable, and treating that as a
/// directory name would put gitwho's files in a directory called by the
/// empty string (R8).
pub fn home_dir(env: &Lookup<'_>) -> Option<PathBuf> {
    present(env, "HOME")
        .or_else(|| present(env, "USERPROFILE"))
        .map(PathBuf::from)
}

/// Expand a leading `~` into the home directory.
///
/// `accounts.toml` writes paths as `~/src/personal/`, which is how a person
/// writes them. The filesystem does not know that: `Path::new("~/src")` names
/// a directory called `~`, relative to the working directory, so a rule
/// written with a tilde never matches unless it is expanded first -- and a
/// rule that never matches is indistinguishable from one that was never
/// written (R8).
///
/// `None` for anything that needs no expansion, or that cannot be expanded:
/// a path with no tilde, a `~` that is not at the start, `~anotheruser`
/// (whose home gitwho cannot know), and any path when there is no home
/// directory to expand into. The caller keeps the original path in that case,
/// which is the right answer for a path that was never a tilde.
pub fn expand_tilde(path: &Path, env: &Lookup<'_>) -> Option<PathBuf> {
    let mut components = path.components();
    let first = components.next()?;

    if first != Component::Normal(std::ffi::OsStr::new("~")) {
        return None;
    }

    let home = home_dir(env)?;

    let rest: PathBuf = components.collect();
    if rest.as_os_str().is_empty() {
        Some(home)
    } else {
        Some(home.join(rest))
    }
}

/// The executable path generated wiring should bake in.
///
/// `kova` is the canonical command. When invoked through the short `kv`
/// alias or the legacy `gitwho` compatibility binary, a sibling `kova`
/// binary is preferred so regenerated gitconfig, shims and MCP wrappers
/// point at `kova` instead of baking an alias in by accident. If no sibling
/// exists (an old install that only has `gitwho`, or a lone `kv`), the
/// invoked path is kept so the wiring still works.
pub fn preferred_executable(exe: &Path) -> PathBuf {
    let Some(name) = exe.file_name().and_then(|name| name.to_str()) else {
        return exe.to_path_buf();
    };
    let sibling_name = match name {
        "kv" | "gitwho" => "kova",
        "kv.exe" | "gitwho.exe" => "kova.exe",
        _ => return exe.to_path_buf(),
    };
    let sibling = exe.with_file_name(sibling_name);
    if sibling.exists() {
        sibling
    } else {
        exe.to_path_buf()
    }
}

/// The current executable resolved through [`preferred_executable`].
pub fn current_executable() -> std::io::Result<PathBuf> {
    Ok(preferred_executable(&std::env::current_exe()?))
}

/// Set *and* non-empty. `HOME=` is how a shell clears a variable, and treating
/// that as a directory name reintroduces the relative-path bug exactly.
fn present(env: &Lookup<'_>, var: &str) -> Option<OsString> {
    env(var).filter(|value| !value.is_empty())
}
