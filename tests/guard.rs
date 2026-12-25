//! The decision behind `kova guard`, checked without a repository.
//!
//! The rule is "not the wrong person", not "the identical email": a noreply
//! address and a company alias are legitimate, so only an email that belongs to
//! *another declared account* is refused. Every refusal and every warning has
//! to carry a fix that is per-repository, because switching the account
//! globally is exactly what this project refuses to do (R9).

use kova::config::{Account, Config};
use kova::guard::{verdict, verdict_with_defaults, Identity, Verdict};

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

fn account(name: &str) -> Account {
    Config::parse(ACCOUNTS)
        .unwrap()
        .account(name)
        .cloned()
        .unwrap()
}

fn named(name: &str) -> Account {
    Config::parse(NAMED)
        .unwrap()
        .account(name)
        .cloned()
        .unwrap()
}

#[test]
fn a_personal_email_on_a_work_repository_is_refused_with_the_fix() {
    let verdict = verdict(
        &account("Work"),
        &Identity {
            name: Some("Me".into()),
            email: Some("me@personal.dev".into()),
            pinned: true,
        },
        &Config::parse(ACCOUNTS).unwrap().accounts,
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
    let verdict = verdict(
        &account("Work"),
        &Identity {
            name: Some("Me".into()),
            email: Some("12345+me@users.noreply.github.com".into()),
            pinned: true,
        },
        &Config::parse(ACCOUNTS).unwrap().accounts,
        "/repo",
    );
    assert!(matches!(verdict, Verdict::Ok));
}

#[test]
fn an_identity_inherited_from_the_global_config_is_a_warning() {
    let verdict = verdict(
        &account("Work"),
        &Identity {
            name: None,
            email: Some("me@personal.dev".into()),
            pinned: false,
        },
        &Config::parse(ACCOUNTS).unwrap().accounts,
        "/repo",
    );
    assert!(matches!(verdict, Verdict::Warn(_)), "got {verdict:?}");
}

#[test]
fn a_matching_identity_passes() {
    let verdict = verdict(
        &account("Work"),
        &Identity {
            name: Some("Me".into()),
            email: Some("me@example-corp.com".into()),
            pinned: true,
        },
        &Config::parse(ACCOUNTS).unwrap().accounts,
        "/repo",
    );
    assert!(matches!(verdict, Verdict::Ok));
}

#[test]
fn a_warning_carries_the_same_copyable_fix_as_a_refusal() {
    // A warning that names the problem but not the fix teaches people to
    // reach for `--no-verify` instead of for the fix.
    let verdict = verdict(
        &account("Work"),
        &Identity {
            name: None,
            email: Some("me@personal.dev".into()),
            pinned: false,
        },
        &Config::parse(ACCOUNTS).unwrap().accounts,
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
    let verdict = verdict(
        &account("Work"),
        &Identity {
            name: Some("Me".into()),
            email: Some("ME@Example-Corp.com".into()),
            pinned: true,
        },
        &Config::parse(ACCOUNTS).unwrap().accounts,
        "/repo",
    );
    assert!(matches!(verdict, Verdict::Ok), "got {verdict:?}");
}

#[test]
fn a_name_pinned_in_the_repository_is_refused_with_the_fix() {
    let verdict = verdict(
        &named("Work"),
        &Identity {
            name: Some("Jane Doe".into()),
            email: Some("jane@example-corp.com".into()),
            pinned: true,
        },
        &Config::parse(NAMED).unwrap().accounts,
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
    let verdict = verdict(
        &named("Work"),
        &Identity {
            name: Some("Jane Doe".into()),
            email: Some("jane@example-corp.com".into()),
            pinned: false,
        },
        &Config::parse(NAMED).unwrap().accounts,
        "/repo",
    );
    assert!(matches!(verdict, Verdict::Warn(_)), "got {verdict:?}");
}

#[test]
fn defaults_git_name_is_the_accounts_name_when_it_declares_none() {
    let config = Config::parse(NAMED).unwrap();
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
        verdict_with_defaults(
            &personal,
            &config.defaults,
            &expected,
            &config.accounts,
            "/repo"
        ),
        Verdict::Ok
    ));
    assert!(matches!(
        verdict_with_defaults(
            &personal,
            &config.defaults,
            &found,
            &config.accounts,
            "/repo"
        ),
        Verdict::Refuse(_)
    ));
}

#[test]
fn an_account_that_declares_no_name_at_all_does_not_judge_the_name() {
    // `verdict` sees one account and no `[defaults]`, so with nothing declared
    // there is nothing to compare against -- refusing on a guess would block
    // every commit for an account that simply has not set a name.
    let verdict = verdict(
        &account("Work"),
        &Identity {
            name: Some("Anything".into()),
            email: Some("me@example-corp.com".into()),
            pinned: true,
        },
        &Config::parse(ACCOUNTS).unwrap().accounts,
        "/repo",
    );
    assert!(matches!(verdict, Verdict::Ok), "got {verdict:?}");
}
