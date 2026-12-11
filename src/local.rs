//! The repositories on this machine, and how they match the remote ones.
//!
//! The browsing question a user actually has is two-sided: *what is on the
//! server* and *what have I already got here*. A list of only the first is
//! not browsable -- you cannot tell from it which of those 82 repositories
//! are already on your disk.
//!
//! So the local side is found by walking the directories the accounts claim
//! through `paths`, asking each repository what its `origin` is, and matching
//! that against the provider's answer.
//!
//! The matching is by **remote URL**, not by name. A directory called `api`
//! could be anything; a repository whose `origin` is
//! `https://github.com/acme-corp/api.git` is that repository, whatever it is
//! called on disk. Matching by name would report a repository as cloned
//! because a directory happened to share its name -- wrong-and-quiet (R8).
//!
//! Every URL form git accepts is normalised the same way
//! [`crate::resolve::normalize`] normalises them, so an ssh clone of an
//! https-listed repository is recognised as the same repository.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::resolve;

/// A repository on this machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalRepo {
    /// Where it is on disk.
    pub path: PathBuf,
    /// The `origin` remote's URL, as git wrote it.
    pub origin: String,
    /// The same URL, normalised: `host/owner/name`, without the scheme, the
    /// login or the `.git` suffix.
    pub normalized: String,
    /// The account whose `paths` claimed this directory, if any.
    ///
    /// `None` for a repository found under a root no account claimed -- which
    /// is worth saying, because it means the directory is being scanned
    /// because something else led there, and the account that owns the
    /// repository may be a different one.
    pub account: Option<String>,
}

impl LocalRepo {
    /// The `owner/name` of this repository, from its normalised URL.
    ///
    /// The `.git` suffix is dropped: git writes it, the provider's listing
    /// does not, and a repository that is not cloned here has no suffix to
    /// strip -- so keeping it would mean the two sides never match (R8).
    ///
    /// `None` for a URL that does not carry both -- a bare `host/repo` has no
    /// owner, and inventing one would be the very grouping this refuses to
    /// guess.
    pub fn full_name(&self) -> Option<&str> {
        let (_, rest) = self.normalized.split_once('/')?;
        let (owner, name) = rest.split_once('/')?;
        let name = name.strip_suffix(".git").unwrap_or(name);
        if owner.is_empty() || name.is_empty() {
            return None;
        }
        Some(&rest[..owner.len() + 1 + name.len()])
    }
}

/// Asking a repository what its `origin` is.
///
/// A trait so the walk can be tested without real repositories, and so the
/// shape of a tree can be exercised without git being installed -- the same
/// reasoning as [`crate::sources::Runner`] and [`crate::paths::Layout`].
pub trait Remotes {
    /// The `origin` URL for the repository at `dir`, or `None` when it has
    /// no `origin`.
    fn origin_url(&self, dir: &Path) -> Option<String>;
}

/// Asks the real git binary.
pub struct GitRemotes;

impl Remotes for GitRemotes {
    fn origin_url(&self, dir: &Path) -> Option<String> {
        crate::git::origin_url(dir)
    }
}

/// How far to walk, and how much of it to walk.
#[derive(Debug, Clone)]
pub struct Limits {
    /// How many directories below a root to descend before giving up.
    pub max_depth: usize,
    /// Directory names never descended into, whatever their depth.
    pub skip: Vec<String>,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            // Deep enough for `~/src/<host>/<org>/<repo>/<worktree>` and a
            // couple of levels of personal filing above it.
            max_depth: 6,
            skip: [
                "node_modules",
                "target",
                "vendor",
                ".venv",
                "venv",
                "Library",
                ".Trash",
                ".cache",
            ]
            .iter()
            .map(|s| s.to_string())
            .collect(),
        }
    }
}

/// The repositories on this machine, found under the given roots.
///
/// `roots` are the directories to walk, each with the account that claimed
/// it. A root that does not exist is skipped rather than an error: a
/// configured path that has not been created yet is not a failure, it is a
/// directory with nothing in it.
pub fn scan(roots: &[(String, PathBuf)], limits: &Limits, remotes: &dyn Remotes) -> Vec<LocalRepo> {
    let mut found = Vec::new();
    let mut seen: BTreeMap<String, ()> = BTreeMap::new();

    for (account, root) in roots {
        if !root.is_dir() {
            continue;
        }
        walk(
            root,
            0,
            limits,
            remotes,
            Some(account.clone()),
            &mut found,
            &mut seen,
        );
    }

    found
}

#[allow(clippy::too_many_arguments)]
fn walk(
    dir: &Path,
    depth: usize,
    limits: &Limits,
    remotes: &dyn Remotes,
    account: Option<String>,
    found: &mut Vec<LocalRepo>,
    seen: &mut BTreeMap<String, ()>,
) {
    if is_repo(dir) {
        record(dir, remotes, account, found, seen);
        // Do not descend into a repository. Its `.git` holds nothing a scan
        // wants, and a repository inside another is a submodule, which
        // belongs to its parent.
        return;
    }

    if depth >= limits.max_depth {
        return;
    }

    let Ok(entries) = std::fs::read_dir(dir) else {
        // Unreadable directories are common and uninteresting -- a
        // permissions error on one folder is not worth failing a whole scan
        // over.
        return;
    };

    for entry in entries.flatten() {
        let path = entry.path();

        // `file_type` does not follow symlinks, which is the point:
        // following one can leave the roots entirely, and a link back up a
        // tree turns the walk into a loop.
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if !file_type.is_dir() {
            continue;
        }

        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with('.') || limits.skip.iter().any(|s| *s == name) {
            continue;
        }

        walk(
            &path,
            depth + 1,
            limits,
            remotes,
            account.clone(),
            found,
            seen,
        );
    }
}

/// A repository is anything with a `.git`, file **or** directory.
///
/// A linked worktree has a `.git` *file* pointing elsewhere. Checking only
/// for a directory makes every worktree invisible -- and worktrees are one of
/// the cases that motivated this whole project.
fn is_repo(dir: &Path) -> bool {
    dir.join(".git").exists()
}

fn record(
    dir: &Path,
    remotes: &dyn Remotes,
    account: Option<String>,
    found: &mut Vec<LocalRepo>,
    seen: &mut BTreeMap<String, ()>,
) {
    let Some(origin) = remotes.origin_url(dir) else {
        // A repository with no `origin` is not a repository of anything, so
        // there is nothing to match it against. It is left out rather than
        // reported as an unmatched one: it has no remote to be unmatched
        // from.
        return;
    };

    let normalized = resolve::normalize(&origin);

    // Many worktrees of one repository are one repository. The first path
    // found is the one reported; a worktree's own path would be a second
    // answer to the same question.
    if seen.insert(normalized.clone(), ()).is_some() {
        return;
    }

    found.push(LocalRepo {
        path: dir.to_path_buf(),
        origin,
        normalized,
        account,
    });
}

/// The roots to scan: the `paths` every account declares.
///
/// A path is expanded (`~/src/` becomes the home directory) and the tilde is
/// the only thing that is expanded -- a path that does not exist is left for
/// the walk to skip.
pub fn roots_for(config: &crate::config::Config) -> Vec<(String, PathBuf)> {
    let mut roots: Vec<(String, PathBuf)> = Vec::new();

    for account in &config.accounts {
        for prefix in &account.paths {
            let path = Path::new(prefix);
            let expanded = crate::paths::expand_tilde(path, &crate::paths::from_process)
                .unwrap_or_else(|| path.to_path_buf());
            if !roots.iter().any(|(_, existing)| existing == &expanded) {
                roots.push((account.name.clone(), expanded));
            }
        }
    }

    roots
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_normalized_url_gives_the_owner_and_name() {
        let repo = LocalRepo {
            path: PathBuf::from("/tmp/api"),
            origin: "https://github.com/acme-corp/api.git".to_string(),
            normalized: "github.com/acme-corp/api".to_string(),
            account: None,
        };

        assert_eq!(repo.full_name(), Some("acme-corp/api"));
    }

    #[test]
    fn a_url_with_no_owner_has_no_full_name() {
        let repo = LocalRepo {
            path: PathBuf::from("/tmp/api"),
            origin: "https://github.com/api.git".to_string(),
            normalized: "github.com/api".to_string(),
            account: None,
        };

        assert_eq!(repo.full_name(), None);
    }
}
