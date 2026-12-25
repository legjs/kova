//! The decision behind `kova guard`, checked without a repository.
//!
//! The rule is "not the wrong person", not "the identical email": a noreply
//! address and a company alias are legitimate, so only an email that belongs to
//! *another declared account* is refused. Every refusal and every warning has
//! to carry a fix that is per-repository, because switching the account
//! globally is exactly what this project refuses to do (R9).

use kova::config::{Account, Config};
use kova::guard::{ssh_verdict, verdict, Identity, Verdict};

const ACCOUNTS: &str = r#"
    [defaults]
    account = "Personal"

    [[accounts]]
    name = "Personal"
    provider = "github"
    login = "me"
    email = "me@personal.dev"
    match = ["github.com/me/**"]

    [[accounts]]
    name = "Work"
    provider = "github"
    login = "me-work"
    email = "me@example-corp.com"
    match = ["github.com/example-corp/**"]
"#;

/// The same shape, but with author names: one from `defaults.gitName`, one
/// overridden by the account.
const NAMED: &str = r#"
    [defaults]
    account = "Personal"
    gitName = "Jane Doe"

    [[accounts]]
    name = "Personal"
    provider = "github"
    login = "jane"
    email = "jane@personal.dev"
    match = ["github.com/jane/**"]

    [[accounts]]
    name = "Work"
    provider = "github"
    login = "jane-work"
    email = "jane@example-corp.com"
    gitName = "Jane Doe (Work)"
    match = ["github.com/example-corp/**"]
"#;

/// The same shape, but both accounts declare an ssh key: the fourth item on
/// the spec's guard checklist is that `core.sshCommand` points at it.
const SSH: &str = r#"
    [defaults]
    account = "Personal"

    [[accounts]]
    name = "Personal"
    provider = "github"
    login = "me"
    email = "me@personal.dev"
    sshKey = "~/.ssh/id_ed25519_personal"
    match = ["github.com/me/**"]

    [[accounts]]
    name = "Work"
    provider = "github"
    login = "me-work"
    email = "me@example-corp.com"
    sshKey = "~/.ssh/id_ed25519_work"
    match = ["github.com/example-corp/**"]
"#;

fn config(text: &str) -> Config {
    Config::parse(text).unwrap()
}

fn account(name: &str) -> Account {
    config(ACCOUNTS).account(name).cloned().unwrap()
}

fn named(name: &str) -> Account {
    config(NAMED).account(name).cloned().unwrap()
}

fn ssh(name: &str) -> Account {
    config(SSH).account(name).cloned().unwrap()
}

#[test]
fn a_personal_email_on_a_work_repository_is_refused_with_the_fix() {
    let config = config(ACCOUNTS);
    let verdict = verdict(
        &account("Work"),
        &Identity {
            name: Some("Me".into()),
            email: Some("me@personal.dev".into()),
            pinned: true,
        },
        &config.accounts,
        &config.defaults,
        "/repo",
    );

    match verdict {
        Verdict::Refuse(message) => {
            assert!(message.contains("me@personal.dev"), "{message}");
            assert!(
                message.contains("git -C /repo config user.email me@example-corp.com"),
                "{message}"
            );
            // Never a global switch: that is what R9 forbids.
            assert!(!message.contains("--global"), "{message}");
        }
        other => panic!("expected a refusal, got {other:?}"),
    }
}

#[test]
fn a_noreply_address_is_not_a_second_account() {
    // The口径: only cross-account confusion is refused.
    let config = config(ACCOUNTS);
    let verdict = verdict(
        &account("Work"),
        &Identity {
            name: Some("Me".into()),
            email: Some("12345+me@users.noreply.github.com".into()),
            pinned: true,
        },
        &config.accounts,
        &config.defaults,
        "/repo",
    );
    assert!(matches!(verdict, Verdict::Ok));
}

#[test]
fn an_identity_inherited_from_the_global_config_is_a_warning() {
    let config = config(ACCOUNTS);
    let verdict = verdict(
        &account("Work"),
        &Identity {
            name: None,
            email: Some("me@personal.dev".into()),
            pinned: false,
        },
        &config.accounts,
        &config.defaults,
        "/repo",
    );
    assert!(matches!(verdict, Verdict::Warn(_)), "got {verdict:?}");
}

// ---------------------------------------------------------------------------
// The ssh half of the checklist: an account that declares a key expects
// `core.sshCommand` to point at it, because that is what makes the push
// authenticate as this account rather than as whoever ssh picks.
// ---------------------------------------------------------------------------

#[test]
fn an_account_without_an_ssh_key_makes_no_claim_about_ssh() {
    // `Work` in ACCOUNTS declares no `sshKey`, so whatever the repository pins
    // is none of the guard's business.
    assert!(matches!(
        ssh_verdict(&account("Work"), Some("ssh -i /tmp/anything"), "/repo"),
        Verdict::Ok
    ));
    assert!(matches!(
        ssh_verdict(&account("Work"), None, "/repo"),
        Verdict::Ok
    ));

    // An empty `sshKey = ""` is not a claim either.
    let mut blank = account("Work");
    blank.ssh_key = Some(String::new());
    assert!(matches!(ssh_verdict(&blank, None, "/repo"), Verdict::Ok));
}

#[test]
fn a_repository_that_pins_no_ssh_key_is_a_warning() {
    for unpinned in [None, Some(""), Some("   ")] {
        let verdict = ssh_verdict(&ssh("Work"), unpinned, "/repo");
        match verdict {
            Verdict::Warn(message) => {
                assert!(
                    message.contains("~/.ssh/id_ed25519_work"),
                    "the key the account declares is missing from: {message}"
                );
                assert!(
                    message.contains("git -C /repo config core.sshCommand"),
                    "{message}"
                );
                assert!(!message.contains("--global"), "{message}");
            }
            other => panic!("expected a warning, got {other:?}"),
        }
    }
}

#[test]
fn the_accounts_own_ssh_key_passes() {
    for command in [
        "ssh -i ~/.ssh/id_ed25519_work",
        "ssh -i ~/.ssh/id_ed25519_work -o IdentitiesOnly=yes",
        "ssh -o StrictHostKeyChecking=yes -i ~/.ssh/id_ed25519_work",
        // The spellings `identity_file` parses: no space after `-i`, and a
        // quoted path. A correct configuration must never be refused (R8).
        "ssh -i~/.ssh/id_ed25519_work",
        "ssh -i~/.ssh/id_ed25519_work -o IdentitiesOnly=yes",
        "ssh -i '~/.ssh/id_ed25519_work'",
        "ssh -i \"~/.ssh/id_ed25519_work\"",
    ] {
        assert!(
            matches!(
                ssh_verdict(&ssh("Work"), Some(command), "/repo"),
                Verdict::Ok
            ),
            "{command} should pass"
        );
    }
}

#[test]
fn another_accounts_ssh_key_is_refused_with_the_fix() {
    let verdict = ssh_verdict(
        &ssh("Work"),
        Some("ssh -i ~/.ssh/id_ed25519_personal"),
        "/repo",
    );

    match verdict {
        Verdict::Refuse(message) => {
            // The key that would be used, and the one that should be.
            assert!(message.contains("~/.ssh/id_ed25519_personal"), "{message}");
            assert!(message.contains("~/.ssh/id_ed25519_work"), "{message}");
            assert!(
                message.contains("git -C /repo config core.sshCommand"),
                "{message}"
            );
            // Per repository, never a global switch (R9).
            assert!(!message.contains("--global"), "{message}");
        }
        other => panic!("expected a refusal, got {other:?}"),
    }
}

#[test]
fn the_fix_pins_the_key_and_says_what_it_replaces() {
    // `-i` alone does not settle it -- ssh still offers the agent and its
    // default keys -- and replacing `core.sshCommand` wholesale drops a
    // ProxyCommand, a port or a wrapper's flags. So the fix carries
    // `IdentitiesOnly=yes` and the message names the command being replaced
    // instead of half-merging options it does not understand.
    let current = "ssh -o ProxyCommand='ssh -W %h:%p bastion' -i ~/.ssh/id_ed25519_personal";
    let verdict = ssh_verdict(&ssh("Work"), Some(current), "/repo");

    match verdict {
        Verdict::Refuse(message) => {
            assert!(message.contains("IdentitiesOnly=yes"), "{message}");
            assert!(
                message.contains("ssh -i ~/.ssh/id_ed25519_work -o IdentitiesOnly=yes"),
                "{message}"
            );
            assert!(message.contains(current), "{message}");
            assert!(message.contains("replaces it"), "{message}");
        }
        other => panic!("expected a refusal, got {other:?}"),
    }
}

#[test]
fn a_key_path_that_merely_prefixes_another_is_not_a_match() {
    // `~/.ssh/id_ed25519` is a prefix of `~/.ssh/id_ed25519_work`. Accepting
    // that as "the same key" is the wrong-but-silent failure this rule exists
    // to prevent.
    let mut account = ssh("Work");
    account.ssh_key = Some("~/.ssh/id_ed25519".into());

    assert!(matches!(
        ssh_verdict(&account, Some("ssh -i ~/.ssh/id_ed25519_work"), "/repo"),
        Verdict::Refuse(_)
    ));
    assert!(matches!(
        ssh_verdict(&account, Some("ssh -i ~/.ssh/id_ed25519"), "/repo"),
        Verdict::Ok
    ));
}

#[test]
fn an_ssh_command_without_a_visible_key_still_names_the_right_one() {
    // A wrapper or a `ProxyCommand` gives us no key to point at, so the message
    // cannot name what was found -- but it must still say what to set.
    let verdict = ssh_verdict(
        &ssh("Work"),
        Some("ssh -o ProxyCommand=none -F /dev/null"),
        "/repo",
    );

    match verdict {
        Verdict::Refuse(message) => {
            assert!(message.contains("~/.ssh/id_ed25519_work"), "{message}");
            assert!(
                message.contains("git -C /repo config core.sshCommand"),
                "{message}"
            );
        }
        other => panic!("expected a refusal, got {other:?}"),
    }
}

#[test]
fn a_matching_identity_passes() {
    let config = config(ACCOUNTS);
    let verdict = verdict(
        &account("Work"),
        &Identity {
            name: Some("Me".into()),
            email: Some("me@example-corp.com".into()),
            pinned: true,
        },
        &config.accounts,
        &config.defaults,
        "/repo",
    );
    assert!(matches!(verdict, Verdict::Ok));
}

#[test]
fn a_warning_carries_the_same_copyable_fix_as_a_refusal() {
    // A warning that names the problem but not the fix teaches people to
    // reach for `--no-verify` instead of for the fix.
    let config = config(ACCOUNTS);
    let verdict = verdict(
        &account("Work"),
        &Identity {
            name: None,
            email: Some("me@personal.dev".into()),
            pinned: false,
        },
        &config.accounts,
        &config.defaults,
        "/repo",
    );

    match verdict {
        Verdict::Warn(message) => {
            assert!(message.contains("me@personal.dev"), "{message}");
            assert!(
                message.contains("git -C /repo config user.email me@example-corp.com"),
                "{message}"
            );
            assert!(!message.contains("--global"), "{message}");
        }
        other => panic!("expected a warning, got {other:?}"),
    }
}

#[test]
fn the_accounts_own_email_in_another_case_is_not_a_foreign_email() {
    // Emails are matched the way the rest of the CLI matches them, so a
    // capitalised spelling of the account's own address is not a second account.
    let config = config(ACCOUNTS);
    let verdict = verdict(
        &account("Work"),
        &Identity {
            name: Some("Me".into()),
            email: Some("ME@Example-Corp.com".into()),
            pinned: true,
        },
        &config.accounts,
        &config.defaults,
        "/repo",
    );
    assert!(matches!(verdict, Verdict::Ok), "got {verdict:?}");
}

#[test]
fn a_name_pinned_in_the_repository_is_refused_with_the_fix() {
    let config = config(NAMED);
    let verdict = verdict(
        &named("Work"),
        &Identity {
            name: Some("Jane Doe".into()),
            email: Some("jane@example-corp.com".into()),
            pinned: true,
        },
        &config.accounts,
        &config.defaults,
        "/repo",
    );

    match verdict {
        Verdict::Refuse(message) => {
            assert!(message.contains("Jane Doe"), "{message}");
            assert!(
                message.contains("git -C /repo config user.name"),
                "{message}"
            );
            // The name it should be, not the one that was found.
            assert!(message.contains("Jane Doe (Work)"), "{message}");
        }
        other => panic!("expected a refusal, got {other:?}"),
    }
}

#[test]
fn an_inherited_name_is_a_warning() {
    let config = config(NAMED);
    let verdict = verdict(
        &named("Work"),
        &Identity {
            name: Some("Jane Doe".into()),
            email: Some("jane@example-corp.com".into()),
            pinned: false,
        },
        &config.accounts,
        &config.defaults,
        "/repo",
    );
    assert!(matches!(verdict, Verdict::Warn(_)), "got {verdict:?}");
}

#[test]
fn defaults_git_name_is_the_accounts_name_when_it_declares_none() {
    // `verdict` is the only entry point, and it is defaults-aware: an account
    // that relies on `defaults.gitName` is checked, not skipped (R8).
    let config = config(NAMED);
    let personal = config.account("Personal").cloned().unwrap();
    let expected = Identity {
        name: Some("Jane Doe".into()),
        email: Some("jane@personal.dev".into()),
        pinned: true,
    };
    let found = Identity {
        name: Some("Someone Else".into()),
        ..expected.clone()
    };

    assert!(matches!(
        verdict(
            &personal,
            &expected,
            &config.accounts,
            &config.defaults,
            "/repo"
        ),
        Verdict::Ok
    ));
    assert!(matches!(
        verdict(
            &personal,
            &found,
            &config.accounts,
            &config.defaults,
            "/repo"
        ),
        Verdict::Refuse(_)
    ));
}

#[test]
fn an_account_that_declares_no_name_anywhere_does_not_judge_the_name() {
    // With no name in the account and none in `[defaults]` there is nothing to
    // compare against -- refusing on a guess would block every commit for an
    // account that simply has not set a name (doctor reports that separately).
    let config = config(ACCOUNTS);
    let verdict = verdict(
        &account("Work"),
        &Identity {
            name: Some("Anything".into()),
            email: Some("me@example-corp.com".into()),
            pinned: true,
        },
        &config.accounts,
        &config.defaults,
        "/repo",
    );
    assert!(matches!(verdict, Verdict::Ok), "got {verdict:?}");
}

// ---------------------------------------------------------------------------
// The hook in the repository: a chained `pre-commit` that runs whatever was
// already there and then asks kova. These tests shell out to real git.
// ---------------------------------------------------------------------------

use kova::guard::{install, remove, status, Guarded, MARKER};
use kova::installed::{Journal, Kind};

/// Run a program in `dir` and fail loudly when it does not succeed.
fn run(dir: &std::path::Path, command: &[&str]) {
    let output = std::process::Command::new(command[0])
        .args(&command[1..])
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{command:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// A fresh repository, plus a journal directory of its own.
///
/// Two directories on purpose: the journal is the caller's and is never derived
/// from the repository, so a test that handed the repository over as well would
/// not notice if the implementation started deriving it.
fn guarded() -> (tempfile::TempDir, tempfile::TempDir) {
    let repo = tempfile::tempdir().unwrap();
    run(repo.path(), &["git", "init", "-q"]);
    (repo, tempfile::tempdir().unwrap())
}

/// Where git looks for the hook `name` of `repo`.
fn hook(repo: &std::path::Path, name: &str) -> std::path::PathBuf {
    repo.join(".git").join("hooks").join(name)
}

/// The husky-shaped hook the chaining tests start from.
const ORIGINAL: &str = "#!/bin/sh\necho husky\n";

/// Put a hook kova did not write where git will find it.
fn foreign_hook(repo: &std::path::Path) -> std::path::PathBuf {
    let hook = hook(repo, "pre-commit");
    std::fs::write(&hook, ORIGINAL).unwrap();
    hook
}

#[test]
fn installing_chains_an_existing_hook_instead_of_eating_it() {
    // Review Focus 2: husky, lefthook and git-lfs all write this file, and a
    // guard that replaced it would silently stop running someone's tests.
    let (repo, journal) = guarded();
    let hook = foreign_hook(repo.path());
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    let installed = install(repo.path(), "/usr/local/bin/kova", journal.path()).unwrap();

    assert!(installed.chained);
    let script = std::fs::read_to_string(&hook).unwrap();
    assert!(script.starts_with("#!/bin/sh"), "{script}");
    assert!(script.contains("kova guard"), "{script}");
    assert!(script.contains("pre-commit.kova-original"), "{script}");
    assert_eq!(
        std::fs::read_to_string(hook.with_file_name("pre-commit.kova-original")).unwrap(),
        ORIGINAL
    );
}

#[test]
fn removing_a_chained_hook_puts_the_original_back_byte_for_byte() {
    // The undo has to be exact: a "restored" hook that differs by a newline is
    // a hook that behaves differently.
    let (repo, journal) = guarded();
    let hook = foreign_hook(repo.path());

    install(repo.path(), "/usr/local/bin/kova", journal.path()).unwrap();
    remove(repo.path(), journal.path()).unwrap();

    assert_eq!(std::fs::read_to_string(&hook).unwrap(), ORIGINAL);
    assert!(!hook.with_file_name("pre-commit.kova-original").exists());
}

#[test]
fn the_hook_exits_non_zero_and_names_the_fix_when_the_identity_is_wrong() {
    let (repo, journal) = guarded();
    run(
        repo.path(),
        &[
            "git",
            "remote",
            "add",
            "origin",
            "git@github.com:example-corp/app.git",
        ],
    );
    run(
        repo.path(),
        &["git", "config", "user.email", "me@personal.dev"],
    );
    install(repo.path(), env!("CARGO_BIN_EXE_kova"), journal.path()).unwrap();

    // The guard's check reads accounts through KOVA_CONFIG, like every other command.
    let accounts = repo.path().join("accounts.toml");
    std::fs::write(&accounts, ACCOUNTS).unwrap();

    let output = std::process::Command::new(hook(repo.path(), "pre-commit"))
        .current_dir(repo.path())
        .env("KOVA_CONFIG", &accounts)
        .output()
        .unwrap();

    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("me@example-corp.com"), "{stderr}");
}

#[test]
fn installing_records_one_hook_row_per_hook_written() {
    // Nothing else forgets a hook row: uninstall refuses to touch Kind::Hook
    // and points at `kova guard remove`, so the bookkeeping is this pair's.
    let (repo, dir) = guarded();

    install(repo.path(), "/usr/local/bin/kova", dir.path()).unwrap();

    let journal = Journal::load(dir.path());
    assert!(!journal.damaged());
    let rows: Vec<_> = journal
        .entries()
        .iter()
        .filter(|entry| entry.kind == Kind::Hook)
        .collect();
    let mut paths: Vec<std::path::PathBuf> = rows.iter().map(|row| row.path.clone()).collect();
    paths.sort();
    // Canonical, because the hooks directory is what git itself names -- a
    // temporary directory on macOS lives under a symlinked `/var`.
    let expected: Vec<std::path::PathBuf> = ["pre-commit", "pre-push"]
        .iter()
        .map(|name| std::fs::canonicalize(hook(repo.path(), name)).unwrap())
        .collect();
    assert_eq!(paths, expected, "{rows:?}");
    for row in &rows {
        assert_eq!(row.marker.as_deref(), Some(MARKER), "{row:?}");
        assert!(
            !row.at.is_empty(),
            "a row with no date cannot be told fresh: {row:?}"
        );
        // A hook is kova's own artefact and the chained original lives beside
        // it, so there is nothing to copy.
        assert_eq!(row.backup, None, "{row:?}");
    }

    remove(repo.path(), dir.path()).unwrap();
    assert!(
        Journal::load(dir.path())
            .entries()
            .iter()
            .all(|entry| entry.kind != Kind::Hook),
        "a removed hook left a row pointing at a file that is gone"
    );
}

#[test]
fn status_tells_absent_ours_and_ours_chaining_apart() {
    // Read from the file, not from the journal: the journal moves with
    // KOVA_CONFIG, the hook stays in the repository.
    let (repo, journal) = guarded();
    assert_eq!(status(repo.path()), Guarded::Absent);

    // Someone else's hook is not kova's, so there is no guard here.
    foreign_hook(repo.path());
    assert_eq!(status(repo.path()), Guarded::Absent);

    install(repo.path(), "/usr/local/bin/kova", journal.path()).unwrap();
    assert_eq!(status(repo.path()), Guarded::OursChaining);

    // A second install over kova's own hook is an update, not a second chain.
    let again = install(repo.path(), "/usr/local/bin/kova", journal.path()).unwrap();
    assert!(again.chained);
    assert_eq!(status(repo.path()), Guarded::OursChaining);

    remove(repo.path(), journal.path()).unwrap();
    assert_eq!(status(repo.path()), Guarded::Absent);

    // And a repository with no hook of its own gets a plain kova hook.
    let (plain, journal) = guarded();
    let installed = install(plain.path(), "/usr/local/bin/kova", journal.path()).unwrap();
    assert!(!installed.chained);
    assert_eq!(status(plain.path()), Guarded::Ours);
}

#[test]
fn remove_leaves_a_hook_that_is_not_kova_s_alone() {
    // Deleting someone else's hook is the "touched something I did not expect"
    // failure; `guard remove` reports that there is nothing of kova's instead.
    let (repo, journal) = guarded();
    let hook = foreign_hook(repo.path());

    let removed = remove(repo.path(), journal.path()).unwrap();

    assert!(!removed.restored);
    assert_eq!(std::fs::read_to_string(&hook).unwrap(), ORIGINAL);
}

#[test]
fn an_original_kova_did_not_move_there_is_reported_rather_than_overwritten() {
    // `pre-commit.kova-original` next to a hook kova did not write is a state
    // kova never creates; overwriting it would destroy a file it cannot put
    // back.
    let (repo, journal) = guarded();
    let hook = foreign_hook(repo.path());
    let stranded = hook.with_file_name("pre-commit.kova-original");
    std::fs::write(&stranded, "someone else's copy\n").unwrap();

    let error = install(repo.path(), "/usr/local/bin/kova", journal.path()).unwrap_err();

    assert!(error.contains("pre-commit.kova-original"), "{error}");
    assert_eq!(std::fs::read_to_string(&hook).unwrap(), ORIGINAL);
    assert_eq!(
        std::fs::read_to_string(&stranded).unwrap(),
        "someone else's copy\n"
    );
}

#[test]
fn a_custom_hooks_path_is_reported_rather_than_silently_bypassed() {
    // With `core.hooksPath` set, a hook in `.git/hooks` never runs. Reporting
    // success there would be a guard that is not guarding anything (R8).
    let (repo, journal) = guarded();
    run(repo.path(), &["git", "config", "core.hooksPath", ".husky"]);

    let error = install(repo.path(), "/usr/local/bin/kova", journal.path()).unwrap_err();

    assert!(error.contains(".husky"), "{error}");
    assert!(!hook(repo.path(), "pre-commit").exists());
}

#[test]
fn installing_from_a_subdirectory_finds_the_repository_s_hooks() {
    let (repo, journal) = guarded();
    let nested = repo.path().join("src/deep");
    std::fs::create_dir_all(&nested).unwrap();

    install(&nested, "/usr/local/bin/kova", journal.path()).unwrap();

    assert!(hook(repo.path(), "pre-commit").exists());
}

#[test]
fn the_hook_still_runs_when_the_binary_sits_under_a_path_with_a_space() {
    // The path is baked into the script, so an unquoted one would run the
    // wrong thing and fail on every commit.
    let (repo, journal) = guarded();
    let bin = tempfile::tempdir().unwrap();
    let dir = bin.path().join("with space");
    std::fs::create_dir_all(&dir).unwrap();
    let kova = dir.join("kova");
    std::fs::write(&kova, "#!/bin/sh\nexit 0\n").unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&kova, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    install(repo.path(), kova.to_str().unwrap(), journal.path()).unwrap();

    let output = std::process::Command::new(hook(repo.path(), "pre-commit"))
        .current_dir(repo.path())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn the_hook_runs_the_chained_original_first() {
    // The chain is the whole point, so run it: the original writes a file, and
    // kova's check is a no-op script here, so the marker has to appear.
    let (repo, journal) = guarded();
    let hook = hook(repo.path(), "pre-commit");
    std::fs::write(&hook, "#!/bin/sh\necho chained > ran.txt\n").unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let bin = tempfile::tempdir().unwrap();
    let kova = bin.path().join("kova");
    std::fs::write(&kova, "#!/bin/sh\nexit 0\n").unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&kova, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    install(repo.path(), kova.to_str().unwrap(), journal.path()).unwrap();

    let output = std::process::Command::new(&hook)
        .current_dir(repo.path())
        .output()
        .unwrap();

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(repo.path().join("ran.txt")).unwrap(),
        "chained\n"
    );
}

#[test]
fn installing_from_a_linked_worktree_lands_where_git_runs_hooks() {
    // A linked worktree's `.git` is a file pointing at the main repository's,
    // and a commit made in the worktree runs the *main* repository's hooks. A
    // hook written into the worktree's own git dir would be installed, recorded
    // and reported as kova's, and never run once (R8).
    let root = tempfile::tempdir().unwrap();
    let main = root.path().join("main");
    std::fs::create_dir(&main).unwrap();
    run(&main, &["git", "init", "-q"]);
    run(
        &main,
        &["git", "config", "user.email", "me@example-corp.com"],
    );
    run(&main, &["git", "config", "user.name", "Example"]);
    run(
        &main,
        &[
            "git",
            "remote",
            "add",
            "origin",
            "git@github.com:example-corp/app.git",
        ],
    );
    run(
        &main,
        &["git", "commit", "-q", "--allow-empty", "-m", "init"],
    );
    let checkout = root.path().join("checkout");
    run(
        &main,
        &[
            "git",
            "worktree",
            "add",
            "-q",
            checkout.to_str().unwrap(),
            "-b",
            "topic",
        ],
    );

    let journal = tempfile::tempdir().unwrap();
    install(&checkout, env!("CARGO_BIN_EXE_kova"), journal.path()).unwrap();

    // The hook is the main repository's, because that is where git looks.
    assert!(
        hook(&main, "pre-commit").exists(),
        "the hook git actually runs is missing"
    );
    assert!(
        hook(&main, "pre-push").exists(),
        "the hook git actually runs is missing"
    );
    // And nothing went into the worktree's own git dir, which no commit reads.
    let stranded = main.join(".git/worktrees/checkout/hooks");
    assert!(
        !stranded.exists(),
        "kova wrote a hook git never runs: {}",
        stranded.display()
    );
    assert_eq!(status(&checkout), Guarded::Ours);

    // The property the finding is about: the hook has to *run* from here.
    run(
        &checkout,
        &["git", "config", "user.email", "me@personal.dev"],
    );
    std::fs::write(checkout.join("file.txt"), "x\n").unwrap();
    run(&checkout, &["git", "add", "file.txt"]);
    let accounts = root.path().join("accounts.toml");
    std::fs::write(&accounts, ACCOUNTS).unwrap();
    let output = std::process::Command::new("git")
        .args(["commit", "-q", "-m", "wrong identity"])
        .current_dir(&checkout)
        .env("KOVA_CONFIG", &accounts)
        .output()
        .unwrap();
    assert!(
        !output.status.success(),
        "the hook did not run in the worktree; stdout={} stderr={}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("me@example-corp.com"), "{stderr}");
}

#[test]
fn status_reports_a_hooks_path_that_bypasses_the_guard_instead_of_claiming_ours() {
    // The state `install` refuses to create: kova's hook is in the repository's
    // own hooks directory, git runs hooks from somewhere else, and it will never
    // run. `Ours` here would be a guard reported as installed and never
    // executed (R8).
    let (repo, journal) = guarded();
    install(repo.path(), "/usr/local/bin/kova", journal.path()).unwrap();
    run(repo.path(), &["git", "config", "core.hooksPath", ".husky"]);

    assert_eq!(status(repo.path()), Guarded::Bypassed(".husky".to_string()));

    // The undo still finds the hook, stranded in the repository's own hooks
    // directory, rather than reporting "nothing of kova's here".
    let removed = remove(repo.path(), journal.path()).unwrap();
    assert!(!removed.restored);
    assert!(!hook(repo.path(), "pre-commit").exists());
    assert!(!hook(repo.path(), "pre-push").exists());
    assert_eq!(status(repo.path()), Guarded::Absent);
}

#[test]
fn a_hook_that_only_mentions_the_marker_is_still_someone_else_s() {
    // Matching the marker *text* anywhere in the file would take this hook over,
    // and taking over a hook is how a guard stops someone's tests from running.
    let (repo, journal) = guarded();
    let hook = hook(repo.path(), "pre-commit");
    let theirs = "#!/bin/sh\n# copied from # kova guard docs\necho husky\n";
    std::fs::write(&hook, theirs).unwrap();

    assert_eq!(status(repo.path()), Guarded::Absent);
    let installed = install(repo.path(), "/usr/local/bin/kova", journal.path()).unwrap();
    assert!(installed.chained);
    assert_eq!(
        std::fs::read_to_string(hook.with_file_name("pre-commit.kova-original")).unwrap(),
        theirs
    );
}

// ---------------------------------------------------------------------------
// The CLI: `kova guard install|remove|status`, the `check` a hook runs, and the
// line `init` prints about it. These spawn the binary, because what is under
// test is the command's contract -- exit codes, which stream, and whether
// anything was written.
// ---------------------------------------------------------------------------

#[test]
fn guard_install_outside_a_repository_is_an_error() {
    // The config is written here and pointed at, so nothing in this test reads
    // the developer's own accounts.toml: the question is the repository, and a
    // config file that happens to exist must not be what answers it.
    let dir = tempfile::tempdir().unwrap();
    let accounts = dir.path().join("accounts.toml");
    std::fs::write(&accounts, ACCOUNTS).unwrap();
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_kova"))
        .args(["guard", "install"])
        .current_dir(dir.path())
        .env("KOVA_CONFIG", &accounts)
        .output()
        .unwrap();

    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("not a git repository"), "{stderr}");
}

#[test]
fn outside_a_repository_the_missing_config_is_not_what_gets_reported() {
    // Why the repository is asked for before the config is read: the mistake a
    // person can act on in a scratch directory is that this is not a repository,
    // and a first run with no accounts.toml yet would otherwise hear about a
    // file that the next command (`kova init`) is what creates.
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("accounts.toml");

    let output = kova(dir.path(), &missing, &["guard", "install"]);
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert_eq!(output.status.code(), Some(1));
    assert!(stderr.contains("not a git repository"), "{stderr}");
    assert!(
        !stderr.contains("cannot read"),
        "the config is not what is wrong here: {stderr}"
    );
}

#[test]
fn guard_install_without_an_accounts_file_names_the_config() {
    // The message a first run meets: the repository is fine, and the file that
    // is missing is the config, so that is what the error has to name. The
    // repository question is asked first, so this one is only reached from
    // inside a repository -- which is where it belongs.
    let repo = tempfile::tempdir().unwrap();
    clean_repo(repo.path(), "app");
    let missing = repo.path().join("not-written-yet-accounts.toml");

    let output = kova(repo.path(), &missing, &["guard", "install"]);
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert_eq!(output.status.code(), Some(1));
    assert!(
        !hook(repo.path(), "pre-commit").exists(),
        "nothing was installed"
    );
    assert!(
        stderr.contains("cannot read") && stderr.contains("not-written-yet-accounts.toml"),
        "the error names the file it could not read: {stderr}"
    );
}

#[test]
fn installing_where_the_identity_is_inherited_says_the_warning_out_loud() {
    // A warning changes nothing about whether the hook lands, and it is still
    // news: `guard check` prints this same message on every commit, so an
    // install that stayed quiet would be the one place a person is not told
    // what they just installed (R8).
    let home = tempfile::tempdir().unwrap();
    let global = home.path().join(".gitconfig");
    std::fs::write(&global, "[user]\n\temail = me@personal.dev\n").unwrap();

    // No local identity, so git's answer comes from the global config: an
    // identity the repository did not pin, which is a warning rather than a
    // refusal.
    let repo = tempfile::tempdir().unwrap();
    run(repo.path(), &["git", "init", "-q"]);
    run(
        repo.path(),
        &[
            "git",
            "remote",
            "add",
            "origin",
            "git@github.com:example-corp/app.git",
        ],
    );
    let accounts = repo.path().join("accounts.toml");
    std::fs::write(&accounts, ACCOUNTS).unwrap();

    let output = std::process::Command::new(env!("CARGO_BIN_EXE_kova"))
        .args(["guard", "install"])
        .current_dir(repo.path())
        .env("KOVA_CONFIG", &accounts)
        .env("KOVA_LANG", "en")
        .env("HOME", home.path())
        .env("GIT_CONFIG_GLOBAL", &global)
        .output()
        .unwrap();

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(
        output.status.code(),
        Some(0),
        "a warning does not block: {stderr}"
    );
    assert!(
        hook(repo.path(), "pre-commit").exists(),
        "the hook still landed"
    );

    let warning = stdout
        .find("inherits an identity")
        .unwrap_or_else(|| panic!("the install did not carry the warning through: {stdout}"));
    let installed = stdout
        .find("installed the guard")
        .expect("the install report");
    assert!(
        warning < installed,
        "the warning comes before the report of what was installed: {stdout}"
    );
}

#[test]
fn guard_check_exits_one_and_explains_on_stderr() {
    let repo = tempfile::tempdir().unwrap();
    run(repo.path(), &["git", "init", "-q"]);
    run(
        repo.path(),
        &[
            "git",
            "remote",
            "add",
            "origin",
            "git@github.com:example-corp/app.git",
        ],
    );
    run(
        repo.path(),
        &["git", "config", "user.email", "me@personal.dev"],
    );
    let accounts = repo.path().join("accounts.toml");
    std::fs::write(&accounts, ACCOUNTS).unwrap();

    let wrong = check(repo.path(), &accounts);
    assert_eq!(wrong.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&wrong.stderr).contains("me@example-corp.com"));

    run(
        repo.path(),
        &["git", "config", "user.email", "me@example-corp.com"],
    );
    let right = check(repo.path(), &accounts);
    assert_eq!(right.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&right.stderr).is_empty());
}

#[test]
fn init_mentions_the_guard_without_installing_it() {
    let home = tempfile::tempdir().unwrap();
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_kova"))
        .args(["init"])
        .current_dir(home.path())
        .env("HOME", home.path())
        .env("KOVA_CONFIG", home.path().join("accounts.toml"))
        .output()
        .unwrap();

    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("guard"),
        "init should mention the guard: {stdout}"
    );
    assert!(
        !home.path().join(".gitconfig").exists(),
        "init without --write must write nothing"
    );
    assert!(
        !home.path().join(".local/share/kova/shims").exists(),
        "not even a shim: a dry run writes no file at all"
    );
}

/// `kova guard check pre-commit` in `repo`, as the hook would run it.
fn check(repo: &std::path::Path, accounts: &std::path::Path) -> std::process::Output {
    check_hook(repo, accounts, &["pre-commit"])
}

/// `kova guard check <hook> [remote]` in `repo`, as the hook would run it.
fn check_hook(
    repo: &std::path::Path,
    accounts: &std::path::Path,
    args: &[&str],
) -> std::process::Output {
    std::process::Command::new(env!("CARGO_BIN_EXE_kova"))
        .args(["guard", "check"])
        .args(args)
        .current_dir(repo)
        .env("KOVA_CONFIG", accounts)
        .env("KOVA_LANG", "en")
        .output()
        .unwrap()
}

#[test]
fn a_push_to_a_fork_warns_and_is_not_refused() {
    // The spec's pre-push rule. A work repository pushed to a personal fork is
    // legitimate -- the fork is the user's own -- and `core.sshCommand` alone
    // cannot tell that push from one to the work remote, which is why the hook
    // passes the remote and this decides from its URL.
    let config = config(SSH);
    let verdict = kova::guard::push_verdict(
        &config,
        &ssh("Work"),
        "fork",
        "git@github.com:me/app.git",
        Some("ssh -i ~/.ssh/id_ed25519_personal"),
        "/repo",
    );

    match verdict {
        Verdict::Warn(message) => {
            assert!(message.contains("allowed"), "{message}");
            assert!(message.contains("id_ed25519_work"), "{message}");
        }
        other => panic!("a fork push must not be blocked, got {other:?}"),
    }
}

#[test]
fn a_push_to_this_accounts_own_remote_with_another_key_is_refused() {
    let config = config(SSH);
    let verdict = kova::guard::push_verdict(
        &config,
        &ssh("Work"),
        "origin",
        "git@github.com:example-corp/app.git",
        Some("ssh -i ~/.ssh/id_ed25519_personal"),
        "/repo",
    );

    match verdict {
        Verdict::Refuse(message) => {
            assert!(message.contains("id_ed25519_work"), "{message}");
            assert!(
                message.contains("git -C /repo config core.sshCommand"),
                "{message}"
            );
            assert!(!message.contains("--global"), "{message}");
        }
        other => panic!("expected a refusal, got {other:?}"),
    }
}

#[test]
fn a_push_over_https_is_not_judged_by_the_ssh_key() {
    // `core.sshCommand` has nothing to do with an https push, and refusing one
    // over it would block a legitimate push for a reason that does not apply.
    let config = config(SSH);
    let verdict = kova::guard::push_verdict(
        &config,
        &ssh("Work"),
        "origin",
        "https://github.com/example-corp/app.git",
        Some("ssh -i ~/.ssh/id_ed25519_personal"),
        "/repo",
    );

    assert_eq!(verdict, Verdict::Ok);
}

#[test]
fn a_push_to_this_accounts_remote_with_the_right_key_is_ok() {
    let config = config(SSH);
    for spelling in [
        "ssh -i ~/.ssh/id_ed25519_work",
        "ssh -i~/.ssh/id_ed25519_work",
    ] {
        let verdict = kova::guard::push_verdict(
            &config,
            &ssh("Work"),
            "origin",
            "git@github.com:example-corp/app.git",
            Some(spelling),
            "/repo",
        );
        assert_eq!(verdict, Verdict::Ok, "{spelling}");
    }
}

#[test]
fn a_push_to_an_account_that_declares_no_key_is_not_judged() {
    let config = config(ACCOUNTS);
    let verdict = kova::guard::push_verdict(
        &config,
        &account("Work"),
        "origin",
        "git@github.com:example-corp/app.git",
        Some("ssh -i ~/.ssh/id_ed25519_personal"),
        "/repo",
    );

    assert_eq!(verdict, Verdict::Ok);
}

#[test]
fn a_push_to_a_remote_no_account_claims_is_a_warning_not_a_refusal() {
    // kova cannot say whose push this is, and a push it cannot judge is not a
    // push it may block.
    let config = config(SSH);
    let verdict = kova::guard::push_verdict(
        &config,
        &ssh("Work"),
        "mirror",
        "git@git.example.net:someone/app.git",
        Some("ssh -i ~/.ssh/id_ed25519_personal"),
        "/repo",
    );

    match verdict {
        Verdict::Warn(message) => {
            assert!(message.contains("no declared account"), "{message}");
            assert!(message.contains("allowed"), "{message}");
        }
        other => panic!("expected a warning, got {other:?}"),
    }
}

/// The hook has to say which remote is being pushed to, or the check above is
/// deciding from a URL it never saw.
#[test]
fn the_pre_push_hook_tells_the_check_which_remote_is_being_pushed_to() {
    let push = kova::guard::script("/usr/local/bin/kova", "pre-push");
    assert!(push.contains("guard check pre-push \"$1\""), "{push}");

    let commit = kova::guard::script("/usr/local/bin/kova", "pre-commit");
    assert!(commit.contains("guard check pre-commit"), "{commit}");
    assert!(!commit.contains("$1"), "{commit}");
}

/// The CLI half of the same rule, in a real repository: the work remote refuses
/// with the personal key pinned, and the personal fork -- the same repository,
/// the same key -- only says so.
#[test]
fn the_cli_judges_a_push_by_the_remote_being_pushed_to() {
    let repo = tempfile::tempdir().unwrap();
    clean_repo(repo.path(), "app");
    run(
        repo.path(),
        &[
            "git",
            "config",
            "core.sshCommand",
            "ssh -i ~/.ssh/id_ed25519_personal",
        ],
    );
    run(
        repo.path(),
        &["git", "remote", "add", "fork", "git@github.com:me/app.git"],
    );
    let accounts = repo.path().join("accounts.toml");
    std::fs::write(&accounts, SSH).unwrap();

    let own = check_hook(repo.path(), &accounts, &["pre-push", "origin"]);
    let stderr = String::from_utf8_lossy(&own.stderr);
    assert_eq!(own.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("id_ed25519_work"), "{stderr}");

    let fork = check_hook(repo.path(), &accounts, &["pre-push", "fork"]);
    let stderr = String::from_utf8_lossy(&fork.stderr);
    assert_eq!(
        fork.status.code(),
        Some(0),
        "a fork push is not blocked: {stderr}"
    );
    assert!(stderr.contains("allowed"), "{stderr}");

    // A remote that does not exist has nothing to judge, and blocking on that
    // would be a hook that fails on a repository it does not understand.
    let missing = check_hook(repo.path(), &accounts, &["pre-push", "nope"]);
    assert_eq!(missing.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&missing.stderr).contains("no remote named nope"));
}

#[test]
fn installing_where_the_identity_is_already_wrong_is_refused() {
    // Refusing at install time is a CLI decision: the library installs
    // unconditionally, so a guard that would block every commit never lands.
    let repo = tempfile::tempdir().unwrap();
    run(repo.path(), &["git", "init", "-q"]);
    run(
        repo.path(),
        &[
            "git",
            "remote",
            "add",
            "origin",
            "git@github.com:example-corp/app.git",
        ],
    );
    run(
        repo.path(),
        &["git", "config", "user.email", "me@personal.dev"],
    );
    let accounts = repo.path().join("accounts.toml");
    std::fs::write(&accounts, ACCOUNTS).unwrap();

    let output = std::process::Command::new(env!("CARGO_BIN_EXE_kova"))
        .args(["guard", "install"])
        .current_dir(repo.path())
        .env("KOVA_CONFIG", &accounts)
        .output()
        .unwrap();

    assert_eq!(output.status.code(), Some(1));
    assert!(!repo.path().join(".git/hooks/pre-commit").exists());
    assert!(String::from_utf8_lossy(&output.stderr).contains("me@example-corp.com"));
}

/// `kova` in `dir`, with `accounts` as `KOVA_CONFIG` and the answer a prompt
/// would read on stdin. English on purpose: the assertions below are on the
/// words, and a developer machine's saved language must not decide them.
fn kova(dir: &std::path::Path, accounts: &std::path::Path, args: &[&str]) -> std::process::Output {
    kova_answering(dir, accounts, args, "")
}

fn kova_answering(
    dir: &std::path::Path,
    accounts: &std::path::Path,
    args: &[&str],
    answer: &str,
) -> std::process::Output {
    use std::io::Write;
    use std::process::Stdio;

    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_kova"))
        .args(args)
        .current_dir(dir)
        .env("KOVA_CONFIG", accounts)
        .env("KOVA_LANG", "en")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .as_mut()
        .unwrap()
        // A child that exits before reading its stdin (an error, or a command
        // that needs no answer) closes the pipe: writing is then an EPIPE, and
        // a panic here would hide the exit code this test is about.
        .write_all(answer.as_bytes())
        .ok();
    child.wait_with_output().unwrap()
}

/// A repository of `example-corp` whose identity already belongs to that
/// account, so the guard has something to agree with. The name is explicit
/// because two repositories with one origin URL are one repository to the
/// scan -- it deduplicates by URL.
fn clean_repo(dir: &std::path::Path, name: &str) {
    run(dir, &["git", "init", "-q"]);
    run(
        dir,
        &[
            "git",
            "remote",
            "add",
            "origin",
            &format!("git@github.com:example-corp/{name}.git"),
        ],
    );
    run(dir, &["git", "config", "user.email", "me@example-corp.com"]);
    run(dir, &["git", "config", "user.name", "Example"]);
}

#[test]
fn the_cli_installs_reports_and_removes_the_guard() {
    let repo = tempfile::tempdir().unwrap();
    clean_repo(repo.path(), "app");
    let accounts = repo.path().join("accounts.toml");
    std::fs::write(&accounts, ACCOUNTS).unwrap();

    let installed = kova(repo.path(), &accounts, &["guard", "install"]);
    let stdout = String::from_utf8_lossy(&installed.stdout);
    let stderr = String::from_utf8_lossy(&installed.stderr);
    assert_eq!(installed.status.code(), Some(0), "stderr={stderr}");
    assert!(stdout.contains("installed the guard"), "{stdout}");
    assert!(stdout.contains("Work"), "it names the account: {stdout}");
    assert!(hook(repo.path(), "pre-commit").exists());
    assert!(hook(repo.path(), "pre-push").exists());

    let reported = kova(repo.path(), &accounts, &["guard", "status"]);
    let stdout = String::from_utf8_lossy(&reported.stdout);
    assert_eq!(reported.status.code(), Some(0));
    assert!(stdout.contains("the guard is installed"), "{stdout}");

    let removed = kova(repo.path(), &accounts, &["guard", "remove"]);
    let stdout = String::from_utf8_lossy(&removed.stdout);
    assert_eq!(removed.status.code(), Some(0));
    assert!(stdout.contains("removed the guard"), "{stdout}");
    assert!(!hook(repo.path(), "pre-commit").exists());
    assert!(!hook(repo.path(), "pre-push").exists());

    let after = kova(repo.path(), &accounts, &["guard", "status"]);
    let stdout = String::from_utf8_lossy(&after.stdout);
    assert!(stdout.contains("the guard is not installed"), "{stdout}");

    // Removing what is not there is an answer, not a failure: it says so.
    let again = kova(repo.path(), &accounts, &["guard", "remove"]);
    let stdout = String::from_utf8_lossy(&again.stdout);
    assert_eq!(again.status.code(), Some(0));
    assert!(stdout.contains("nothing was removed"), "{stdout}");
}

#[test]
fn the_cli_status_names_a_hooks_path_that_bypasses_the_guard() {
    let repo = tempfile::tempdir().unwrap();
    clean_repo(repo.path(), "app");
    let accounts = repo.path().join("accounts.toml");
    std::fs::write(&accounts, ACCOUNTS).unwrap();
    kova(repo.path(), &accounts, &["guard", "install"]);
    run(repo.path(), &["git", "config", "core.hooksPath", ".husky"]);

    let reported = kova(repo.path(), &accounts, &["guard", "status"]);
    let stdout = String::from_utf8_lossy(&reported.stdout);

    assert!(
        stdout.contains(".husky"),
        "status must name where git runs hooks: {stdout}"
    );
    assert!(
        !stdout.contains("the guard is installed"),
        "a hook git never runs is not an installed guard: {stdout}"
    );

    // And the undo still finds it.
    let removed = kova(repo.path(), &accounts, &["guard", "remove"]);
    assert_eq!(removed.status.code(), Some(0));
    assert!(!hook(repo.path(), "pre-commit").exists());
}

/// The same two accounts, with the directory the repositories live under.
fn accounts_under(root: &std::path::Path) -> String {
    format!(
        r#"
        [defaults]
        account = "Personal"

        [[accounts]]
        name = "Personal"
        provider = "github"
        login = "me"
        email = "me@personal.dev"
        match = ["github.com/me/**"]
        paths = ["{}"]

        [[accounts]]
        name = "Work"
        provider = "github"
        login = "me-work"
        email = "me@example-corp.com"
        match = ["github.com/example-corp/**"]
        paths = ["{}"]
        "#,
        root.display(),
        root.display()
    )
}

#[test]
fn install_all_lists_the_repositories_and_writes_nothing_without_a_yes() {
    // One confirmation, before anything is written: this command writes into
    // every repository a person owns, and a `--all` that silently did that
    // would be the wrong side of an irreversible mistake.
    let root = tempfile::tempdir().unwrap();
    let one = root.path().join("one");
    let two = root.path().join("two");
    for (dir, name) in [(&one, "one"), (&two, "two")] {
        std::fs::create_dir(dir).unwrap();
        clean_repo(dir, name);
    }
    let accounts = root.path().join("accounts.toml");
    std::fs::write(&accounts, accounts_under(root.path())).unwrap();

    let declined = kova_answering(
        root.path(),
        &accounts,
        &["guard", "install", "--all"],
        "n\n",
    );
    let stdout = String::from_utf8_lossy(&declined.stdout);
    assert_eq!(declined.status.code(), Some(0));
    assert!(
        stdout.contains(&one.display().to_string()) && stdout.contains(&two.display().to_string()),
        "the list names the repositories it would touch: {stdout}"
    );
    assert!(!hook(&one, "pre-commit").exists(), "a no writes nothing");
    assert!(!hook(&two, "pre-commit").exists(), "a no writes nothing");

    let accepted = kova_answering(
        root.path(),
        &accounts,
        &["guard", "install", "--all"],
        "y\n",
    );
    let stdout = String::from_utf8_lossy(&accepted.stdout);
    let stderr = String::from_utf8_lossy(&accepted.stderr);
    assert_eq!(accepted.status.code(), Some(0), "stderr={stderr}");
    assert!(stdout.contains("installed the guard"), "{stdout}");
    assert!(hook(&one, "pre-commit").exists());
    assert!(hook(&two, "pre-commit").exists());
}

#[test]
fn install_all_refuses_a_repository_whose_identity_is_already_wrong() {
    // The same refusal as the single-repository install, in a batch: the one
    // repository keeps no hook, the other one gets one, and the run says so.
    let root = tempfile::tempdir().unwrap();
    let good = root.path().join("good");
    let wrong = root.path().join("wrong");
    for (dir, name) in [(&good, "good"), (&wrong, "wrong")] {
        std::fs::create_dir(dir).unwrap();
        clean_repo(dir, name);
    }
    run(&wrong, &["git", "config", "user.email", "me@personal.dev"]);
    let accounts = root.path().join("accounts.toml");
    std::fs::write(&accounts, accounts_under(root.path())).unwrap();

    let output = kova_answering(
        root.path(),
        &accounts,
        &["guard", "install", "--all"],
        "y\n",
    );
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert_eq!(output.status.code(), Some(1), "one was left unguarded");
    assert!(
        stderr.contains("me@example-corp.com"),
        "the refusal carries the fix: {stderr}"
    );
    assert!(
        !hook(&wrong, "pre-commit").exists(),
        "nothing was installed"
    );
    assert!(hook(&good, "pre-commit").exists(), "the rest went ahead");
}

#[test]
fn install_all_counts_what_it_found_and_names_why_the_rest_is_not_guarded() {
    // The closing sentence is the one a person remembers, so its denominator is
    // what the scan found: "installed in 1 of 1" while two repositories were
    // skipped sends them counting repositories and finding no two.
    let root = tempfile::tempdir().unwrap();
    let good = root.path().join("good");
    let wrong = root.path().join("wrong");
    let stranger = root.path().join("stranger");
    for (dir, name) in [(&good, "good"), (&wrong, "wrong"), (&stranger, "stranger")] {
        std::fs::create_dir(dir).unwrap();
        clean_repo(dir, name);
    }
    // One refused: the identity there is another declared account's.
    run(&wrong, &["git", "config", "user.email", "me@personal.dev"]);
    // One unclaimed: an origin URL no account's `match` covers.
    run(
        &stranger,
        &[
            "git",
            "remote",
            "set-url",
            "origin",
            "git@github.com:someone-else/stranger.git",
        ],
    );
    let accounts = root.path().join("accounts.toml");
    std::fs::write(&accounts, accounts_under(root.path())).unwrap();

    let output = kova_answering(
        root.path(),
        &accounts,
        &["guard", "install", "--all"],
        "y\n",
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(
        stdout.contains("installed the guard in 1 of the 3 repositories found"),
        "the count is of what was found: {stdout}"
    );
    assert!(
        stderr.contains("the guard is not in 2 of the 3 repositories found"),
        "and so is the count of what was left alone: {stderr}"
    );
    assert!(
        stderr.contains("1 refused the guard"),
        "a refusal is counted: {stderr}"
    );
    assert!(
        stderr.contains("1 not claimed by any account"),
        "a repository no account claims is counted too: {stderr}"
    );
}

#[test]
fn install_all_counts_one_repository_in_the_singular() {
    // "1 repositories" is the kind of line that makes a careful reader stop and
    // wonder what else was not read back.
    let root = tempfile::tempdir().unwrap();
    let one = root.path().join("one");
    std::fs::create_dir(&one).unwrap();
    clean_repo(&one, "one");
    let accounts = root.path().join("accounts.toml");
    std::fs::write(&accounts, accounts_under(root.path())).unwrap();

    let output = kova_answering(
        root.path(),
        &accounts,
        &["guard", "install", "--all"],
        "y\n",
    );
    let stdout = String::from_utf8_lossy(&output.stdout);

    assert!(
        stdout.contains("installed the guard in 1 of the 1 repository found"),
        "one repository is one repository: {stdout}"
    );
    assert!(!stdout.contains("1 repositories"), "{stdout}");
}

#[test]
fn removing_where_no_guard_was_installed_does_not_claim_to_have_removed_it() {
    // An interrupted removal leaves the moved-aside original behind with no
    // kova hook beside it. Putting it back is the undo -- and reporting it as
    // "removed the guard" would be a claim about a hook that was never there.
    let repo = tempfile::tempdir().unwrap();
    clean_repo(repo.path(), "app");
    let accounts = repo.path().join("accounts.toml");
    std::fs::write(&accounts, ACCOUNTS).unwrap();
    let stranded = hook(repo.path(), "pre-commit").with_file_name("pre-commit.kova-original");
    std::fs::write(&stranded, ORIGINAL).unwrap();

    let output = kova(repo.path(), &accounts, &["guard", "remove"]);
    let stdout = String::from_utf8_lossy(&output.stdout);

    assert_eq!(output.status.code(), Some(0));
    assert!(
        !stdout.contains("removed the guard"),
        "there was no guard of kova's to remove: {stdout}"
    );
    assert!(stdout.contains("nothing was removed"), "{stdout}");
    assert_eq!(
        std::fs::read_to_string(hook(repo.path(), "pre-commit")).unwrap(),
        ORIGINAL,
        "the hook kova had moved aside is back where it was"
    );
}

#[test]
fn the_cli_installs_from_a_subdirectory_into_the_repository() {
    // A hook is a property of the repository, not of the directory a command
    // was run in, and the report has to name the repository it wrote into.
    let repo = tempfile::tempdir().unwrap();
    clean_repo(repo.path(), "app");
    let accounts = repo.path().join("accounts.toml");
    std::fs::write(&accounts, ACCOUNTS).unwrap();
    let nested = repo.path().join("src/deep");
    std::fs::create_dir_all(&nested).unwrap();

    let installed = kova(&nested, &accounts, &["guard", "install"]);
    let stdout = String::from_utf8_lossy(&installed.stdout);
    let stderr = String::from_utf8_lossy(&installed.stderr);
    assert_eq!(installed.status.code(), Some(0), "stderr={stderr}");
    assert!(hook(repo.path(), "pre-commit").exists());
    assert!(!hook(&nested, "pre-commit").exists());

    let root = repo.path().canonicalize().unwrap();
    assert!(
        stdout.contains(&root.display().to_string()),
        "the report names the repository: {stdout}"
    );

    // And the same for the two read-only commands.
    let reported = kova(&nested, &accounts, &["guard", "status"]);
    assert!(String::from_utf8_lossy(&reported.stdout).contains("the guard is installed"));
    let removed = kova(&nested, &accounts, &["guard", "remove"]);
    assert_eq!(removed.status.code(), Some(0));
    assert!(!hook(repo.path(), "pre-commit").exists());
}
