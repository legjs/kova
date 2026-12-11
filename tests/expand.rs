//! Expanding a `~` in a configured path.
//!
//! `accounts.toml` writes paths as `~/src/personal/`, which is how a person
//! writes them. The filesystem does not know that: `Path::new("~/src")` is a
//! path whose first component is the *literal* directory `~`, relative to the
//! working directory. So a configured path with a tilde has to be expanded
//! before it can be compared with a real directory -- and until it is, the
//! rule silently never matches.
//!
//! This is not a detail. A rule that never matches is indistinguishable
//! from one that was never written (R8).

use std::path::{Path, PathBuf};

use gitwho::paths::{expand_tilde, home_dir};

/// The home directory, as the environment says.
fn env() -> &'static gitwho::paths::Lookup<'static> {
    &gitwho::paths::from_process
}

/// A leading `~` alone is the home directory.
#[test]
fn a_lone_tilde_is_the_home_directory() {
    let home = home_dir(&env()).expect("a home directory");

    assert_eq!(expand_tilde(Path::new("~"), &env()), Some(home));
}

/// A `~` followed by a separator is the home directory with the rest
/// appended.
#[test]
fn a_tilde_then_a_path_is_under_the_home_directory() {
    let home = home_dir(&env()).expect("a home directory");

    assert_eq!(
        expand_tilde(Path::new("~/src/personal"), &env()),
        Some(home.join("src").join("personal"))
    );
}

/// A path that does not start with a tilde is left alone.
///
/// The point of the function is the tilde; everything else must pass through
/// untouched, or a relative path would become an absolute one and stop
/// meaning what it said.
#[test]
fn a_path_without_a_tilde_is_left_alone() {
    assert_eq!(
        expand_tilde(Path::new("/usr/local/src"), &env()),
        None,
        "a path with no tilde needs no expansion"
    );
    assert_eq!(
        expand_tilde(Path::new("relative/src"), &env()),
        None,
        "a path with no tilde needs no expansion"
    );
}

/// A tilde that is not at the start is an ordinary character.
#[test]
fn a_tilde_in_the_middle_is_not_a_tilde() {
    assert_eq!(
        expand_tilde(Path::new("/usr/~backup/src"), &env()),
        None,
        "a tilde in the middle is part of a name"
    );
}

/// `~name` is another user's home, which gitwho cannot know.
///
/// It is left alone rather than guessed at: expanding `~alice` to something
/// wrong would be worse than not expanding it.
#[test]
fn another_users_home_is_not_expanded() {
    assert_eq!(
        expand_tilde(Path::new("~alice/src"), &env()),
        None,
        "another user's home cannot be known"
    );
}

/// With no home directory there is nothing to expand to.
#[test]
fn no_home_means_no_expansion() {
    let none = |_: &str| None;

    assert_eq!(expand_tilde(Path::new("~/src"), &none), None);
}

/// The home directory is `HOME`, or `USERPROFILE` where there is no `HOME`.
#[test]
fn the_home_directory_is_home_or_userprofile() {
    let only_profile = |var: &str| match var {
        "USERPROFILE" => Some(std::ffi::OsString::from("/home/someone")),
        _ => None,
    };

    assert_eq!(
        home_dir(&only_profile),
        Some(PathBuf::from("/home/someone")),
        "USERPROFILE is the home directory where HOME is not set"
    );
}

/// An empty `HOME=` is not a home directory.
///
/// A shell clears a variable by setting it to nothing, and treating that as
/// a directory name would put gitwho's files in a directory called by the
/// empty string -- the same bug the rest of `paths` refuses.
#[test]
fn an_empty_home_is_not_a_home_directory() {
    let empty = |var: &str| match var {
        "HOME" => Some(std::ffi::OsString::from("")),
        _ => None,
    };

    assert_eq!(home_dir(&empty), None);
}

// ---------------------------------------------------------------------------
// The rule that was silently dead
// ---------------------------------------------------------------------------

/// A path rule written with a tilde matches a directory under the home
/// directory.
///
/// This is the bug the expansion fixes: `~/src/personal` names a directory
/// called `~` to the filesystem, so the rule never matched and the account
/// it named was never selected -- silently, which is the failure this
/// project exists to prevent (R8).
#[test]
fn a_tilde_path_rule_matches_a_directory_under_the_home_directory() {
    use gitwho::config::Config;
    use gitwho::resolve::{resolve_repo, Reason};

    let home = home_dir(&env()).expect("a home directory");
    let root = home.join("gitwho-expand-test");
    let repo = root.join("scratch");
    std::fs::create_dir_all(&repo).expect("a directory");

    // The rule is written the way a person writes it.
    let config = Config::parse(&format!(
        r#"
    [defaults]
    account = "Personal"

    [[accounts]]
    name = "Personal"
    provider = "github"
    login = "personal"
    email = "me@example.com"

    [[accounts]]
    name = "Work"
    provider = "github"
    login = "work"
    email = "me@work.example"
    paths = ["{}"]
    "#,
        root.display()
    ))
    .expect("the fixture should parse");

    let resolved = resolve_repo(&config, &repo).expect("the repo should resolve");

    assert_eq!(
        resolved.account.name, "Work",
        "the path rule must match: the tilde was not expanded"
    );
    assert_eq!(resolved.reason, Reason::PathFallback);

    std::fs::remove_dir_all(&root).ok();
}
