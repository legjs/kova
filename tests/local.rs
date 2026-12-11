//! The repositories on this machine, and how they match the remote ones.
//!
//! The matching is by remote URL, not by name: a directory called `api` could
//! be anything, and matching by name would report a repository as cloned
//! because a directory happened to share its name -- wrong-and-quiet (R8).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use gitwho::local::{self, Limits, LocalRepo};

/// A `Remotes` that answers from a table rather than from git.
struct FakeRemotes {
    /// Directory name to origin URL.
    answers: BTreeMap<String, String>,
}

impl local::Remotes for FakeRemotes {
    fn origin_url(&self, dir: &Path) -> Option<String> {
        let name = dir.file_name()?.to_str()?;
        self.answers.get(name).cloned()
    }
}

/// A repository on disk, with a `.git` so the walk finds it.
fn repo_at(root: &Path, name: &str) -> PathBuf {
    let dir = root.join(name);
    std::fs::create_dir_all(dir.join(".git")).expect("a repository");
    dir
}

/// A local repository with the given remote.
fn local_repo(path: &Path, origin: &str) -> LocalRepo {
    LocalRepo {
        path: path.to_path_buf(),
        origin: origin.to_string(),
        normalized: gitwho::resolve::normalize(origin),
        account: Some("Personal".to_string()),
    }
}

/// The repositories under a root are found.
#[test]
fn the_repositories_under_a_root_are_found() {
    let root = tempfile::tempdir().expect("a temp dir");
    let api = repo_at(root.path(), "api");
    repo_at(root.path(), "not-a-repo");

    let remotes = FakeRemotes {
        answers: BTreeMap::from([(
            "api".to_string(),
            "https://github.com/acme-corp/api.git".to_string(),
        )]),
    };

    let found = local::scan(
        &[("Personal".to_string(), root.path().to_path_buf())],
        &Limits::default(),
        &remotes,
    );

    assert_eq!(found.len(), 1, "only the repository should be found");
    assert_eq!(found[0].path, api);
    assert_eq!(found[0].origin, "https://github.com/acme-corp/api.git");
}

/// The account whose path led to the repository is recorded.
#[test]
fn the_account_that_claimed_the_directory_is_recorded() {
    let root = tempfile::tempdir().expect("a temp dir");
    repo_at(root.path(), "api");

    let remotes = FakeRemotes {
        answers: BTreeMap::from([(
            "api".to_string(),
            "https://github.com/acme-corp/api.git".to_string(),
        )]),
    };

    let found = local::scan(
        &[("Work".to_string(), root.path().to_path_buf())],
        &Limits::default(),
        &remotes,
    );

    assert_eq!(found[0].account.as_deref(), Some("Work"));
}

/// A repository with no remote is not reported.
///
/// It has no remote to be matched against, so reporting it would be
/// reporting a repository of nothing (R8).
#[test]
fn a_repository_with_no_remote_is_not_reported() {
    let root = tempfile::tempdir().expect("a temp dir");
    repo_at(root.path(), "api");

    let remotes = FakeRemotes {
        answers: BTreeMap::new(),
    };

    let found = local::scan(
        &[("Personal".to_string(), root.path().to_path_buf())],
        &Limits::default(),
        &remotes,
    );

    assert!(found.is_empty());
}

/// The `.git` suffix is dropped, so a cloned repository matches the listing.
///
/// git writes the suffix; the provider's listing does not. Keeping it would
/// mean the two sides never matched, and every repository would look as
/// though it were absent (R8).
#[test]
fn the_git_suffix_is_dropped() {
    let repo = local_repo(
        Path::new("/tmp/api"),
        "https://github.com/acme-corp/api.git",
    );

    assert_eq!(repo.full_name(), Some("acme-corp/api"));
}

/// The ssh spelling of a remote gives the same answer as the https one.
///
/// A repository is cloned over ssh and listed over https, so the two have to
/// be recognised as the same repository (R8).
#[test]
fn the_ssh_spelling_gives_the_same_answer() {
    for origin in [
        "https://github.com/acme-corp/api.git",
        "git@github.com:acme-corp/api.git",
        "ssh://git@github.com/acme-corp/api.git",
        "https://github.com/acme-corp/api",
    ] {
        let repo = local_repo(Path::new("/tmp/api"), origin);
        assert_eq!(
            repo.full_name(),
            Some("acme-corp/api"),
            "{origin} should name the same repository"
        );
    }
}

/// A repository on the machine is marked as cloned.
#[test]
fn a_repository_on_the_machine_is_marked() {
    let mut listed = gitwho::repos::Listed {
        account: "Personal".to_string(),
        provider: gitwho::provider::Provider::Github,
        repos: vec![repo_row("acme-corp/api")],
    };

    let local = vec![local_repo(
        Path::new("/tmp/src/api"),
        "https://github.com/acme-corp/api.git",
    )];

    gitwho::repos::mark_local(&mut listed, &local);

    assert_eq!(
        listed.repos[0].local_path,
        Some(PathBuf::from("/tmp/src/api")),
        "the repository is on the machine and must say so"
    );
}

/// A repository that is not on the machine is not marked.
#[test]
fn a_repository_that_is_not_on_the_machine_is_not_marked() {
    let mut listed = gitwho::repos::Listed {
        account: "Personal".to_string(),
        provider: gitwho::provider::Provider::Github,
        repos: vec![repo_row("acme-corp/api")],
    };

    let local = vec![local_repo(
        Path::new("/tmp/src/other"),
        "https://github.com/acme-corp/other.git",
    )];

    gitwho::repos::mark_local(&mut listed, &local);

    assert_eq!(listed.repos[0].local_path, None);
}

/// A local repository of somewhere else is not claimed by this listing.
///
/// A fork, a third-party clone or a server this account cannot see: it is not
/// one of the account's repositories, and marking it as one would be a claim
/// the listing does not make (R8).
#[test]
fn a_local_repository_of_elsewhere_is_not_claimed() {
    let mut listed = gitwho::repos::Listed {
        account: "Personal".to_string(),
        provider: gitwho::provider::Provider::Github,
        repos: vec![repo_row("acme-corp/api")],
    };

    let local = vec![local_repo(
        Path::new("/tmp/src/fork"),
        "https://github.com/someone-else/fork.git",
    )];

    gitwho::repos::mark_local(&mut listed, &local);

    assert_eq!(
        listed.repos[0].local_path, None,
        "a repository of another owner must not be marked as this account's"
    );
}

/// A directory that happens to share a repository's name is not it.
#[test]
fn a_directory_of_the_same_name_is_not_the_repository() {
    let mut listed = gitwho::repos::Listed {
        account: "Personal".to_string(),
        provider: gitwho::provider::Provider::Github,
        repos: vec![repo_row("acme-corp/api")],
    };

    // The directory is called `api`, but its remote is somewhere else.
    let local = vec![local_repo(
        Path::new("/tmp/src/api"),
        "https://github.com/someone-else/api.git",
    )];

    gitwho::repos::mark_local(&mut listed, &local);

    assert_eq!(
        listed.repos[0].local_path, None,
        "the name must not be what decides it -- the remote must"
    );
}

/// The roots to scan are the accounts' `paths`.
#[test]
fn the_roots_are_the_accounts_paths() {
    let config = gitwho::config::Config::parse(
        r#"
    [defaults]
    account = "Personal"

    [[accounts]]
    name = "Personal"
    provider = "github"
    login = "personal"
    email = "me@example.com"
    paths = ["/tmp/src/personal"]

    [[accounts]]
    name = "Work"
    provider = "github"
    login = "work"
    email = "me@work.example"
    paths = ["/tmp/src/work"]
    "#,
    )
    .expect("the fixture should parse");

    let roots = local::roots_for(&config);

    assert_eq!(roots.len(), 2);
    assert_eq!(roots[0].0, "Personal");
    assert_eq!(roots[0].1, PathBuf::from("/tmp/src/personal"));
    assert_eq!(roots[1].0, "Work");
}

/// The same root under two accounts is scanned once.
#[test]
fn a_root_claimed_twice_is_scanned_once() {
    let config = gitwho::config::Config::parse(
        r#"
    [defaults]
    account = "Personal"

    [[accounts]]
    name = "Personal"
    provider = "github"
    login = "personal"
    email = "me@example.com"
    paths = ["/tmp/src/shared"]

    [[accounts]]
    name = "Work"
    provider = "github"
    login = "work"
    email = "me@work.example"
    paths = ["/tmp/src/shared"]
    "#,
    )
    .expect("the fixture should parse");

    let roots = local::roots_for(&config);

    assert_eq!(roots.len(), 1, "the same directory is one root");
}

/// A repository with no owner in its URL is not matched.
#[test]
fn a_url_with_no_owner_is_not_matched() {
    let repo = local_repo(Path::new("/tmp/api"), "https://github.com/api.git");

    assert_eq!(repo.full_name(), None);
}

/// A repository, as the listing holds it.
fn repo_row(full_name: &str) -> gitwho::repos::Repo {
    gitwho::repos::Repo {
        full_name: full_name.to_string(),
        private: false,
        clone_url: format!("https://github.com/{full_name}.git"),
        ssh_url: format!("git@github.com:{full_name}.git"),
        html_url: format!("https://github.com/{full_name}"),
        updated_at: "2026-10-01T00:00:00Z".to_string(),
        description: String::new(),
        fork: false,
        archived: false,
        local_path: None,
    }
}
