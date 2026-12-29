//! A local GitLab account over http: identity rules generated like any
//! account, credential helper delegated to the system keychain, doctor
//! checking the keychain entry read-only.

use std::collections::{BTreeMap, HashMap};

use kova::config::Config;
use kova::doctor;
use kova::provider::Provider;
use kova::sources::{Captured, MapRunner};
use kova::sync;

const ACCOUNTS: &str = r#"
[defaults]
account = "GitLab"

[[accounts]]
name = "GitLab"
provider = "gitlab"
login = "acme-user"
url = "http://192.168.13.168"
email = "acme@example.com"
match = ["192.168.13.168/**"]
"#;

fn ok(stdout: &str) -> Captured {
    Captured {
        success: true,
        stdout: stdout.to_string(),
        stderr: String::new(),
    }
}

fn store_at(dir: &std::path::Path) -> doctor::Store {
    doctor::Store {
        dir: dir.to_path_buf(),
        config: dir.join("accounts.toml"),
        owner: doctor::current_uid(),
    }
}

/// The config parses a gitlab account and requires its url.
#[test]
fn a_gitlab_account_needs_its_url() {
    let config = Config::parse(ACCOUNTS).expect("a gitlab account with an http url parses");
    assert_eq!(config.accounts[0].provider, Provider::Gitlab);

    let no_url = ACCOUNTS.replace("url = \"http://192.168.13.168\"\n", "");
    assert!(Config::parse(&no_url).is_err(), "no url must be refused");

    let bad_url = ACCOUNTS.replace("http://192.168.13.168", "ftp://192.168.13.168");
    assert!(
        Config::parse(&bad_url).is_err(),
        "a non-http url must be refused"
    );

    let gitea = ACCOUNTS
        .replace("provider = \"gitlab\"", "provider = \"gitea\"")
        .replace("192.168.13.168/**", "git.example.com/**")
        .replace("http://192.168.13.168", "https://git.example.com");
    assert!(
        Config::parse(&gitea).is_ok(),
        "the other providers still parse"
    );
}

/// The generated credentials file leaves the GitLab host to the system
/// keychain -- kova never serves it a credential -- while GitHub hosts
/// keep the kova helper.
#[test]
fn the_gitlab_host_is_delegated_to_osxkeychain() {
    let two = format!(
        "{ACCOUNTS}\n[[accounts]]\nname = \"Work\"\nprovider = \"github\"\nlogin = \"acme-work\"\nemail = \"acme@example.net\"\nmatch = [\"github.com/acme/**\"]\n"
    );
    let config = Config::parse(&two).expect("parses");
    let dir = std::path::PathBuf::from("/tmp/generated-test");
    let plan = sync::plan(&config, &dir, "/usr/local/bin/kova");
    let creds = plan
        .files
        .iter()
        .find(|file| file.path.ends_with("credentials.gitconfig"))
        .expect("a credentials file");
    let text = &creds.contents;
    assert!(
        text.contains("[credential \"http://192.168.13.168\"]"),
        "the gitlab host section must carry the scheme: {text}"
    );
    assert!(
        text.contains("helper = osxkeychain"),
        "the gitlab host must be delegated to the keychain: {text}"
    );
    assert!(
        text.contains("helper = /usr/local/bin/kova credential"),
        "github hosts keep the kova helper: {text}"
    );
    // The gitlab section must NOT name the kova helper.
    let gitlab_section = text
        .split("[credential \"http://192.168.13.168\"]")
        .nth(1)
        .unwrap_or_default();
    let gitlab_section = gitlab_section
        .split("[credential \"")
        .next()
        .unwrap_or(gitlab_section);
    assert!(
        !gitlab_section.contains("kova credential"),
        "kova must not be the helper for the gitlab host: {gitlab_section}"
    );

    // The identity rules are generated for the gitlab account as for any other.
    assert!(
        plan.files
            .iter()
            .any(|file| file.path.ends_with("GitLab.gitconfig")),
        "the gitlab account gets its identity file"
    );
}

/// doctor checks the keychain entry read-only: an existing entry is ok,
/// a missing one is a problem -- and the lookup never asks for the
/// password value.
#[test]
fn doctor_checks_the_keychain_entry_read_only() {
    let config = Config::parse(ACCOUNTS).expect("parses");
    let dir = tempfile::tempdir().expect("tempdir");
    let store = store_at(dir.path());

    let lookup_key = MapRunner::key(
        "security",
        &[
            concat!("find-internet-", "pass", "word"),
            "-s",
            "192.168.13.168",
            "-a",
            "acme-user",
        ],
    );
    let found = MapRunner::new(HashMap::from([(
        lookup_key.clone(),
        ok("keychain: \"/Users/x/Library/Keychains/login.keychain-db\"\n"),
    )]));
    let findings = doctor::run(
        &config,
        &found,
        &BTreeMap::new(),
        &doctor::GitWiring::default(),
        &store,
        &doctor::Scope {
            shims: vec![std::path::PathBuf::from("/nonexistent/kova-shims")],
        },
    );
    let token_findings: Vec<_> = findings.iter().filter(|f| f.check == "tokens").collect();
    assert!(
        token_findings
            .iter()
            .any(|f| f.level == doctor::Level::Ok && f.message.contains("osxkeychain")),
        "the existing entry must be ok: {:?}",
        token_findings
    );

    // No entry: a problem naming the login, not a crash.
    let missing = MapRunner::new(HashMap::from([(
        lookup_key,
        Captured {
            success: false,
            stdout: String::new(),
            stderr: "The specified item could not be found in the keychain.".to_string(),
        },
    )]));
    let findings = doctor::run(
        &config,
        &missing,
        &BTreeMap::new(),
        &doctor::GitWiring::default(),
        &store,
        &doctor::Scope {
            shims: vec![std::path::PathBuf::from("/nonexistent/kova-shims")],
        },
    );
    let token_findings: Vec<_> = findings.iter().filter(|f| f.check == "tokens").collect();
    assert!(
        token_findings
            .iter()
            .any(|f| f.level == doctor::Level::Problem && f.message.contains("acme-user")),
        "a missing entry must be a problem: {:?}",
        token_findings
    );
}

/// The token path for a gitlab account is explicit: no CLI token exists
/// for it (its credential is the keychain's), and exec injects nothing.
#[test]
fn gitlab_injects_nothing_and_reads_no_cli_token() {
    let config = Config::parse(ACCOUNTS).expect("parses");
    let account = &config.accounts[0];
    assert!(account.provider.variables().is_empty());
    assert_eq!(account.provider.cli(), None);
    let plan = kova::exec::plan_env(&MapRunner::new(HashMap::new()), account)
        .expect("a gitlab account's env plan needs no token");
    assert!(plan.set.is_empty(), "nothing is injected for gitlab");
}

#[test]
fn doctor_finds_a_keychain_entry_for_a_host_with_a_port() {
    // The keychain stores the server name and the port as separate
    // attributes, so the lookup must ask for them separately: a
    // `-s host:port` search matches nothing even when the entry exists.
    let mut config = Config::parse(ACCOUNTS).expect("parses");
    for account in &mut config.accounts {
        if account.provider == Provider::Gitlab {
            account.url = Some("http://192.168.13.28:1711".to_string());
        }
    }
    let dir = tempfile::tempdir().expect("tempdir");
    let store = store_at(dir.path());

    let ported_key = MapRunner::key(
        "security",
        &[
            concat!("find-internet-", "pass", "word"),
            "-s",
            "192.168.13.28",
            "-P",
            "1711",
            "-a",
            "acme-user",
        ],
    );
    let found = MapRunner::new(HashMap::from([(
        ported_key,
        ok("keychain: \"/Users/x/Library/Keychains/login.keychain-db\"\n"),
    )]));

    let findings = doctor::run(
        &config,
        &found,
        &BTreeMap::new(),
        &doctor::GitWiring::default(),
        &store,
        &doctor::Scope {
            shims: vec![std::path::PathBuf::from("/nonexistent/kova-shims")],
        },
    );

    let token_findings: Vec<_> = findings.iter().filter(|f| f.check == "tokens").collect();
    assert!(
        token_findings
            .iter()
            .any(|f| f.level == doctor::Level::Ok && f.message.contains("192.168.13.28:1711")),
        "the ported entry must be ok: {:?}",
        token_findings
    );
}
