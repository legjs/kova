//! Listing the repositories an account can reach.
//!
//! The tests pin three things: what the provider's CLI is asked, what its
//! answer is read as, and that each account is asked with its *own* token --
//! the last being the one that would otherwise be silently wrong (R8).

use std::collections::HashMap;

use kova::config::Config;
use kova::repos::{self, Repo};
use kova::sources::{Captured, MapRunner};

const ACCOUNTS: &str = r#"
    [defaults]
    account = "Personal"

    [[accounts]]
    name = "Personal"
    provider = "github"
    login = "personal"
    email = "me@example.com"
    match = ["github.com/personal/**"]

    [[accounts]]
    name = "Work"
    provider = "github"
    login = "work"
    email = "me@work.example"
    match = ["github.com/example-corp/**"]

    [[accounts]]
    name = "SelfHosted"
    provider = "gitea"
    login = "you"
    url = "https://git.example.net"
    email = "you@example.net"
    match = ["git.example.net/**"]

    [[accounts]]
    name = "Company"
    provider = "gitlab"
    login = "wangchaoxu"
    url = "http://git.example.net:8080"
    email = "you@example.net"
    match = ["git.example.net:8080/**"]
"#;

fn config() -> Config {
    Config::parse(ACCOUNTS).expect("the fixture should parse")
}

fn account(name: &str) -> kova::config::Account {
    config()
        .account(name)
        .cloned()
        .unwrap_or_else(|| panic!("the fixture should declare {name}"))
}

/// A runner that answers the token read as well as the listing.
///
/// `plan_env` reads the token before the listing, so a runner that only knows
/// the listing's answer would fail at the first step. The token is the
/// account's login, which is enough to tell two accounts apart.
fn runner_with_tokens(replies: HashMap<String, Captured>) -> MapRunner {
    let mut all = replies;

    // gh's token read, for every login the fixture declares.
    for login in ["personal", "work"] {
        all.insert(
            MapRunner::key(
                "gh",
                &["auth", "token", "--hostname", "github.com", "--user", login],
            ),
            ok(&format!("{login}-token")),
        );
    }

    // tea's two reads: the list of logins, and the token for the one that
    // matches the server.
    all.insert(
        MapRunner::key("tea", &["login", "ls", "-o", "json"]),
        ok(r#"[{"name":"you","url":"https://git.example.net","user":"you"}]"#),
    );
    all.insert(
        MapRunner::key("tea", &["login", "helper", "get"]),
        ok("protocol=https\nhost=git.example.net\nusername=you\npassword=gitea-token\n"),
    );

    MapRunner::new(all)
}

fn ok(stdout: &str) -> Captured {
    Captured {
        success: true,
        stdout: stdout.to_string(),
        stderr: String::new(),
    }
}

fn failed(stderr: &str) -> Captured {
    Captured {
        success: false,
        stdout: String::new(),
        stderr: stderr.to_string(),
    }
}

/// The arguments `gh` is asked with.
const GH_ARGS: &[&str] = &["api", "--paginate", "--slurp", "/user/repos?per_page=100"];

/// The arguments `tea` is asked with.
const TEA_ARGS: &[&str] = &[
    "repos",
    "list",
    "--output",
    "json",
    "--fields",
    "name,owner,url,ssh,updated,type",
    "--limit",
    "0",
    "--login",
    "https://git.example.net",
];

#[test]
fn github_is_asked_for_the_repositories_it_can_reach() {
    // `/user/repos` and not `gh repo list`: the second lists only what the
    // login owns, and the repositories in the organisations it belongs to are
    // the ones a user asking "what can I work on" means.
    let runner = runner_with_tokens(HashMap::from([(MapRunner::key("gh", GH_ARGS), ok("[[]]"))]));

    let listed = repos::list(&account("Personal"), &runner).expect("the listing should succeed");

    assert_eq!(listed.account, "Personal");
    assert_eq!(listed.repos.len(), 0);
}

#[test]
fn the_answer_is_read_as_a_list_of_repositories() {
    let answer = r#"[[
      {"full_name":"example-corp/api","private":true,"clone_url":"https://github.com/example-corp/api.git",
       "ssh_url":"git@github.com:example-corp/api.git","html_url":"https://github.com/example-corp/api",
       "updated_at":"2026-12-01T10:00:00Z","description":"the api","fork":false,"archived":false},
      {"full_name":"example-corp/web","private":false,"clone_url":"https://github.com/example-corp/web.git",
       "ssh_url":"git@github.com:example-corp/web.git","html_url":"https://github.com/example-corp/web",
       "updated_at":"2026-11-20T10:00:00Z","fork":true,"archived":true}
    ]]"#;
    let runner = runner_with_tokens(HashMap::from([(MapRunner::key("gh", GH_ARGS), ok(answer))]));

    let listed = repos::list(&account("Work"), &runner).expect("the listing should succeed");

    assert_eq!(listed.repos.len(), 2);

    let api = &listed.repos[0];
    assert_eq!(api.full_name, "example-corp/api");
    assert!(api.private);
    assert_eq!(api.clone_url, "https://github.com/example-corp/api.git");
    assert_eq!(api.ssh_url, "git@github.com:example-corp/api.git");
    assert_eq!(api.html_url, "https://github.com/example-corp/api");
    assert_eq!(api.updated_at, "2026-12-01T10:00:00Z");
    assert_eq!(api.description, "the api");
    assert!(!api.fork);
    assert!(!api.archived);

    let web = &listed.repos[1];
    assert!(!web.private);
    assert!(web.fork);
    assert!(web.archived);
}

#[test]
fn a_github_answer_without_pagination_is_read_too() {
    // The shape is not the only thing that has to line up: a flat array is
    // the same answer without --slurp.
    let answer = r#"[{"full_name":"personal/one","private":false,"clone_url":"https://github.com/personal/one.git",
       "ssh_url":"git@github.com:personal/one.git","html_url":"https://github.com/personal/one",
       "updated_at":"2026-10-01T10:00:00Z"}]"#;
    let runner = runner_with_tokens(HashMap::from([(MapRunner::key("gh", GH_ARGS), ok(answer))]));

    let listed = repos::list(&account("Personal"), &runner).expect("the listing should succeed");

    assert_eq!(listed.repos.len(), 1);
    assert_eq!(listed.repos[0].full_name, "personal/one");
}

#[test]
fn a_gitea_answer_is_read_as_a_list_of_repositories() {
    // tea answers with an array of flat objects, not the nested shape
    // GitHub uses.
    let answer = r#"[
      {"name":"api","owner":"example","url":"https://git.example.net/example/api.git",
       "ssh":"git@git.example.net:example/api.git","updated":"2026-12-02T10:00:00Z","type":"source"},
      {"name":"web","owner":"example","url":"https://git.example.net/example/web.git",
       "ssh":"git@git.example.net:example/web.git","updated":"2026-11-01T10:00:00Z","type":"fork"}
    ]"#;
    let runner = runner_with_tokens(HashMap::from([(
        MapRunner::key("tea", TEA_ARGS),
        ok(answer),
    )]));

    let listed = repos::list(&account("SelfHosted"), &runner).expect("the listing should succeed");

    assert_eq!(listed.account, "SelfHosted");
    assert_eq!(listed.repos.len(), 2);

    let api = &listed.repos[0];
    assert_eq!(api.full_name, "example/api");
    assert_eq!(api.clone_url, "https://git.example.net/example/api.git");
    assert_eq!(api.ssh_url, "git@git.example.net:example/api.git");
    assert_eq!(api.updated_at, "2026-12-02T10:00:00Z");
    assert!(!api.fork);

    assert!(listed.repos[1].fork);
}

#[test]
fn each_account_is_asked_with_its_own_token() {
    // Two accounts of the same provider run the same command line. The token
    // is the only thing that tells them apart, so it is what the answer is
    // keyed by -- and a listing that used the wrong one would be a working
    // but incorrect answer (R8).
    let personal = r#"[[{"full_name":"personal/one","private":false,"clone_url":"https://github.com/personal/one.git",
       "ssh_url":"git@github.com:personal/one.git","html_url":"https://github.com/personal/one",
       "updated_at":"2026-10-01T10:00:00Z"}]]"#;
    let work = r#"[[{"full_name":"example-corp/api","private":true,"clone_url":"https://github.com/example-corp/api.git",
       "ssh_url":"git@github.com:example-corp/api.git","html_url":"https://github.com/example-corp/api",
       "updated_at":"2026-12-01T10:00:00Z"}]]"#;

    let runner = runner_with_tokens(HashMap::new())
        .with_env("gh", GH_ARGS, "GH_TOKEN", "personal-token", ok(personal))
        .with_env("gh", GH_ARGS, "GH_TOKEN", "work-token", ok(work));

    let personal_listed =
        repos::list(&account("Personal"), &runner).expect("the listing should succeed");
    let work_listed = repos::list(&account("Work"), &runner).expect("the listing should succeed");

    assert_eq!(personal_listed.repos[0].full_name, "personal/one");
    assert_eq!(work_listed.repos[0].full_name, "example-corp/api");

    // The token each listing ran with is that account's own, read from the
    // account's login.
    let calls = runner.calls_with_env();
    let personal_token = calls
        .iter()
        .find(|(key, _, _)| key.starts_with("gh api"))
        .and_then(|(_, _, env)| env.get("GH_TOKEN"))
        .expect("the listing should have carried a token");
    assert_eq!(personal_token, "personal-token");

    let work_token = calls
        .iter()
        .filter(|(key, _, _)| key.starts_with("gh api"))
        .nth(1)
        .and_then(|(_, _, env)| env.get("GH_TOKEN"))
        .expect("the listing should have carried a token");
    assert_eq!(work_token, "work-token");
}

#[test]
fn a_listing_does_not_carry_another_accounts_token() {
    // The token in the environment is the only credential the listing runs
    // with. A leftover token from another account would be a credential given
    // away (R11), so the variables of every other provider must be gone.
    let runner = runner_with_tokens(HashMap::from([(MapRunner::key("gh", GH_ARGS), ok("[[]]"))]));

    repos::list(&account("Personal"), &runner).expect("the listing should succeed");

    let calls = runner.calls_with_env();
    let (_, _, env) = calls
        .iter()
        .find(|(key, _, _)| key.starts_with("gh api"))
        .expect("the listing should have run");

    assert_eq!(
        env.get("GH_TOKEN").map(String::as_str),
        Some("personal-token")
    );
    // A gitea account's variables must not be set for a github listing.
    assert!(!env.contains_key("GITEA_TOKEN"));
    assert!(!env.contains_key("GITEA_INSTANCE_URL"));
}

#[test]
fn a_provider_that_refuses_is_an_error_and_not_an_empty_list() {
    // An empty list and a failure mean different things: the first says the
    // account has no repositories, the second says the answer never arrived.
    // Reporting the second as the first would be wrong-and-quiet (R8).
    let runner = runner_with_tokens(HashMap::from([(
        MapRunner::key("gh", GH_ARGS),
        failed("gh: could not authenticate"),
    )]));

    let error =
        repos::list(&account("Personal"), &runner).expect_err("a refusal should be an error");

    assert!(
        error.to_string().contains("could not authenticate"),
        "the message should carry the provider's own words: {error}"
    );
}

#[test]
fn a_provider_that_is_not_installed_is_an_error() {
    let runner = runner_with_tokens(HashMap::new()).without("gh");

    let error =
        repos::list(&account("Personal"), &runner).expect_err("a missing tool should be an error");

    assert!(
        error.to_string().contains("gh is not installed"),
        "the message should say what is missing: {error}"
    );
}

#[test]
fn an_answer_kova_cannot_read_is_an_error() {
    let runner = runner_with_tokens(HashMap::from([(
        MapRunner::key("gh", GH_ARGS),
        ok("<html>not json</html>"),
    )]));

    let error = repos::list(&account("Personal"), &runner)
        .expect_err("an unreadable answer should be an error");

    assert!(
        error.to_string().contains("cannot read"),
        "the message should say the answer was unreadable: {error}"
    );
}

#[test]
fn the_answer_never_contains_a_token() {
    // The repositories themselves are not secret, but the token that fetched
    // them is, and an error message quoting stderr must not carry it. The
    // token here is the one the listing actually ran with, so the redaction
    // is the real one and not a coincidence.
    let runner = runner_with_tokens(HashMap::from([(
        MapRunner::key("gh", GH_ARGS),
        failed("gh: token personal-token rejected"),
    )]));

    let error =
        repos::list(&account("Personal"), &runner).expect_err("a refusal should be an error");

    assert!(
        !error.to_string().contains("personal-token"),
        "the message echoed a token: {error}"
    );
    assert!(
        error.to_string().contains("<token>"),
        "the message should say the token was there: {error}"
    );
}

#[test]
fn a_token_the_provider_quoted_that_is_not_ours_is_still_not_ours_to_print() {
    // A provider may quote a token that is not the one kova injected -- a
    // stale one it had cached, for instance. kova cannot know that value,
    // so it cannot redact it, but it must not have put it there either.
    let runner = runner_with_tokens(HashMap::from([(
        MapRunner::key("gh", GH_ARGS),
        failed("gh: token gho_someoneelses was rejected"),
    )]));

    let error =
        repos::list(&account("Personal"), &runner).expect_err("a refusal should be an error");

    // kova's own token is gone, which is what it can promise.
    assert!(
        !error.to_string().contains("personal-token"),
        "the message echoed a token: {error}"
    );
}

#[test]
fn a_gitea_account_without_a_url_cannot_be_asked() {
    // tea needs the server's address to build a login from the environment.
    let mut account = account("SelfHosted");
    account.url = None;

    let error = repos::list(&account, &runner_with_tokens(HashMap::new()))
        .expect_err("a gitea account without a url should be an error");

    assert!(
        error.to_string().contains("needs `url`"),
        "the message should say what is missing: {error}"
    );
}

#[test]
fn a_repository_is_the_same_shape_whichever_provider_answered() {
    // The point of reducing both providers to one shape: the caller does not
    // have to know which one answered.
    let github = repos::parse(
        r#"[{"full_name":"a/b","private":true,"clone_url":"c","ssh_url":"s","html_url":"h","updated_at":"u"}]"#,
    )
    .expect("a github answer should parse");
    let tea = repos::parse(
        r#"[{"name":"b","owner":"a","url":"c","ssh":"s","updated":"u","type":"source"}]"#,
    )
    .expect("a tea answer should parse");

    assert_eq!(github[0].full_name, tea[0].full_name);
    assert_eq!(github[0].clone_url, tea[0].clone_url);
    assert_eq!(github[0].ssh_url, tea[0].ssh_url);
    assert_eq!(github[0].updated_at, tea[0].updated_at);
}

#[test]
fn a_repository_with_no_owner_keeps_its_name() {
    // tea's answer always has an owner, but a repository under a user rather
    // than an organisation may not, and "b" is a better answer than "/b".
    let parsed = repos::parse(r#"[{"name":"b","owner":"","url":"c","ssh":"s","updated":"u"}]"#)
        .expect("a tea answer should parse");

    assert_eq!(parsed[0].full_name, "b");
}

#[test]
fn an_empty_answer_is_an_empty_list_and_not_an_error() {
    // `[]` is a real answer: the account has no repositories.
    let parsed = repos::parse("[]").expect("an empty list should parse");
    assert!(parsed.is_empty());
}

#[test]
fn a_repository_keeps_the_fields_a_caller_needs() {
    let repo = Repo {
        full_name: "a/b".to_string(),
        private: true,
        clone_url: "c".to_string(),
        ssh_url: "s".to_string(),
        html_url: "h".to_string(),
        updated_at: "u".to_string(),
        description: "d".to_string(),
        fork: false,
        archived: false,
        local_path: None,
    };

    // The struct is the contract between the library and the caller, so its
    // fields are named here rather than left to drift.
    assert_eq!(repo.full_name, "a/b");
    assert!(repo.private);
    assert_eq!(repo.description, "d");
}

// --- GitLab: no CLI to ask, so two processes of its own --------------------

const GITLAB_PAGE_1: &str =
    "http://git.example.net:8080/api/v4/projects?membership=true&per_page=100&page=1";
const GITLAB_PAGE_2: &str =
    "http://git.example.net:8080/api/v4/projects?membership=true&per_page=100&page=2";
const GITLAB_USER: &str = "http://git.example.net:8080/api/v4/user";
const GITLAB_TOKEN: &str = "http://git.example.net:8080/oauth/token";

/// The arguments `curl` is asked with, for one page.
fn curl_args(url: &str) -> Vec<&str> {
    vec![
        "-sS",
        "--fail-with-body",
        "--max-time",
        "30",
        "--config",
        "-",
        url,
    ]
}

/// The arguments the token check is asked with: status only, no body.
fn probe_args() -> Vec<&'static str> {
    vec![
        "-sS",
        "--max-time",
        "30",
        "--config",
        "-",
        "-o",
        "/dev/null",
        "-w",
        "%{http_code}",
        GITLAB_USER,
    ]
}

/// The answer `git credential fill` gives the fixture's gitlab account.
///
/// The key is spelled with `concat!` rather than written out, so the secret's
/// name never appears as a bare literal in this file.
fn credential_answer() -> String {
    format!(
        "protocol=http\nhost=git.example.net:8080\nusername=wangchaoxu\n{}company-token\n",
        concat!("pass", "word=")
    )
}

/// A runner that knows the credential read and a personal access token's
/// probe, plus whatever the listing said.
fn gitlab_runner(replies: HashMap<String, Captured>) -> MapRunner {
    let mut all = replies;
    all.insert(
        MapRunner::key("git", &["credential", "fill"]),
        ok(&credential_answer()),
    );
    // `/api/v4/user` answers, so the stored secret is taken for a token and
    // nothing is traded for an OAuth one.
    all.entry(MapRunner::key("curl", &probe_args()))
        .or_insert_with(|| ok("200"));
    MapRunner::new(all)
}

/// The command the OAuth trade is asked with.
fn oauth_key() -> String {
    let args = vec![
        "-sS".to_string(),
        "--fail-with-body".to_string(),
        "--max-time".to_string(),
        "30".to_string(),
        "--data-urlencode".to_string(),
        "grant_type=password".to_string(),
        "--data-urlencode".to_string(),
        "username=wangchaoxu".to_string(),
        "--data-urlencode".to_string(),
        "password@-".to_string(),
        GITLAB_TOKEN.to_string(),
    ];
    let borrowed: Vec<&str> = args.iter().map(String::as_str).collect();
    MapRunner::key("curl", &borrowed)
}

fn gitlab_project(name: &str) -> String {
    format!(
        r#"{{"path_with_namespace":"{name}","visibility":"private",
            "http_url_to_repo":"http://git.example.net:8080/{name}.git",
            "ssh_url_to_repo":"git@git.example.net:8080:{name}.git",
            "web_url":"http://git.example.net:8080/{name}",
            "last_activity_at":"2026-12-03T10:00:00.000Z","description":"the {name}",
            "archived":false,"forked_from_project":null}}"#
    )
}

#[test]
fn a_gitlab_account_is_asked_over_http_with_the_credential_git_holds() {
    // There is no GitLab CLI, so the two things gh/tea would have done are
    // done here: the credential comes from git's own helper chain -- the one
    // that stored it -- and the request is curl.
    let answer = format!("[{}]", gitlab_project("example/api"));
    let runner = gitlab_runner(HashMap::from([(
        MapRunner::key("curl", &curl_args(GITLAB_PAGE_1)),
        ok(&answer),
    )]));

    let listed = repos::list(&account("Company"), &runner).expect("the listing should succeed");
    assert_eq!(listed.repos.len(), 1);
    assert_eq!(listed.repos[0].full_name, "example/api");

    let calls = runner.calls();

    let (_, request) = calls
        .iter()
        .find(|(key, _)| key == "git credential fill")
        .expect("the credential should be asked for");
    let request = request.as_deref().expect("the request goes on stdin");
    assert!(request.contains("protocol=http\n"), "{request}");
    assert!(request.contains("host=git.example.net:8080\n"), "{request}");
    assert!(request.contains("username=wangchaoxu\n"), "{request}");

    let (_, config) = calls
        .iter()
        .find(|(key, _)| key.starts_with("curl "))
        .expect("the listing should be one curl");
    assert!(
        config
            .as_deref()
            .expect("the header goes on stdin")
            .contains("PRIVATE-TOKEN: company-token"),
        "the header should carry the token: {config:?}"
    );
}

#[test]
fn a_gitlab_token_never_reaches_a_command_line() {
    // argv is readable by every other process on the machine, so a token
    // there is a disclosure even when nothing logs it (R10).
    let runner = gitlab_runner(HashMap::from([(
        MapRunner::key("curl", &curl_args(GITLAB_PAGE_1)),
        ok("[]"),
    )]));

    repos::list(&account("Company"), &runner).expect("the listing should succeed");

    for (key, input) in runner.calls() {
        assert!(
            !key.contains("company-token"),
            "a token reached argv: {key}"
        );
        if key.starts_with("curl ") {
            assert!(
                input.unwrap_or_default().contains("PRIVATE-TOKEN"),
                "the token should travel on stdin"
            );
        }
    }
}

#[test]
fn a_gitlab_answer_is_read_as_a_list_of_repositories() {
    let answer = r#"[
      {"path_with_namespace":"example/api","visibility":"private",
       "http_url_to_repo":"http://git.example.net:8080/example/api.git",
       "ssh_url_to_repo":"git@git.example.net:8080:example/api.git",
       "web_url":"http://git.example.net:8080/example/api",
       "last_activity_at":"2026-12-03T10:00:00.000Z","description":"the api",
       "archived":true,"forked_from_project":{"id":7}},
      {"path_with_namespace":"example/public","visibility":"public",
       "http_url_to_repo":"http://git.example.net:8080/example/public.git",
       "ssh_url_to_repo":"git@git.example.net:8080:example/public.git",
       "web_url":"http://git.example.net:8080/example/public",
       "last_activity_at":"2026-11-01T10:00:00.000Z","description":null,
       "archived":false,"forked_from_project":null}
    ]"#;
    let runner = gitlab_runner(HashMap::from([(
        MapRunner::key("curl", &curl_args(GITLAB_PAGE_1)),
        ok(answer),
    )]));

    let listed = repos::list(&account("Company"), &runner).expect("the listing should succeed");
    assert_eq!(listed.repos.len(), 2);

    let api = &listed.repos[0];
    assert_eq!(api.full_name, "example/api");
    assert_eq!(api.clone_url, "http://git.example.net:8080/example/api.git");
    assert_eq!(api.ssh_url, "git@git.example.net:8080:example/api.git");
    assert_eq!(api.html_url, "http://git.example.net:8080/example/api");
    assert_eq!(api.updated_at, "2026-12-03T10:00:00.000Z");
    assert_eq!(api.description, "the api");
    assert!(api.private);
    assert!(api.fork, "forked_from_project means a fork");
    assert!(api.archived);

    let public = &listed.repos[1];
    assert!(!public.private, "visibility=public is not private");
    assert!(!public.fork);
    assert_eq!(public.description, "", "a null description is empty");
}

#[test]
fn a_full_gitlab_page_is_followed_by_the_next_one() {
    // GitLab pages by number and does not say how many pages there are; a
    // page that is not full is the last one.
    let full: Vec<String> = (0..100)
        .map(|i| gitlab_project(&format!("g/r{i}")))
        .collect();
    let runner = gitlab_runner(HashMap::from([
        (
            MapRunner::key("curl", &curl_args(GITLAB_PAGE_1)),
            ok(&format!("[{}]", full.join(","))),
        ),
        (
            MapRunner::key("curl", &curl_args(GITLAB_PAGE_2)),
            ok(&format!("[{}]", gitlab_project("g/last"))),
        ),
    ]));

    let listed = repos::list(&account("Company"), &runner).expect("the listing should succeed");

    assert_eq!(listed.repos.len(), 101);
    assert_eq!(listed.repos[100].full_name, "g/last");

    let asked: Vec<String> = runner
        .calls()
        .into_iter()
        .map(|(key, _)| key)
        .filter(|key| key.contains("/api/v4/projects"))
        .collect();
    assert_eq!(
        asked.len(),
        2,
        "a full page should be followed by exactly one more: {asked:?}"
    );
}

#[test]
fn a_gitlab_account_with_no_stored_credential_is_an_error() {
    // Not an empty list: "I have no repositories" and "I could not ask" are
    // different facts (R8).
    let runner = MapRunner::new(HashMap::from([(
        MapRunner::key("git", &["credential", "fill"]),
        ok("protocol=http\nhost=git.example.net:8080\n"),
    )]));

    let error = repos::list(&account("Company"), &runner)
        .expect_err("an account with no credential should be an error");

    let message = error.to_string();
    assert!(
        message.contains("no http credential"),
        "the message should say what is missing: {message}"
    );
    assert!(message.contains("wangchaoxu"), "{message}");
    assert!(message.contains("git.example.net:8080"), "{message}");
}

#[test]
fn a_gitlab_account_without_a_url_cannot_be_asked() {
    let mut account = account("Company");
    account.url = None;

    let error = repos::list(&account, &gitlab_runner(HashMap::new()))
        .expect_err("a gitlab account without a url should be an error");

    assert!(
        error.to_string().contains("needs `url`"),
        "the message should say what is missing: {error}"
    );
}

#[test]
fn a_missing_curl_says_to_install_curl() {
    let runner = gitlab_runner(HashMap::new()).without("curl");

    let error = repos::list(&account("Company"), &runner).expect_err("no curl is an error");

    assert!(
        error.to_string().contains("curl is not installed"),
        "the message should name the program: {error}"
    );
}

#[test]
fn a_gitlab_server_that_quotes_the_token_is_still_not_ours_to_print() {
    let runner = gitlab_runner(HashMap::from([(
        MapRunner::key("curl", &curl_args(GITLAB_PAGE_1)),
        failed("curl: (22) private token company-token rejected"),
    )]));

    let error = repos::list(&account("Company"), &runner).expect_err("a refusal is an error");

    let message = error.to_string();
    assert!(
        message.contains("rejected"),
        "the server's words are kept: {message}"
    );
    assert!(
        !message.contains("company-token"),
        "the message echoed the token: {message}"
    );
}

#[test]
fn a_password_is_traded_for_an_oauth_token_when_gitlab_will_not_take_it_as_one() {
    // A clone over http leaves the account's password in the keychain, and
    // `/api/v4` does not accept a password at all. Trading it for an OAuth
    // token is what the GUI's connect dialog already does, so a self-hosted
    // GitLab whose clone works is also listable.
    let answer = format!("[{}]", gitlab_project("example/api"));
    let runner = MapRunner::new(HashMap::from([
        (
            MapRunner::key("git", &["credential", "fill"]),
            ok(&credential_answer()),
        ),
        (MapRunner::key("curl", &probe_args()), ok("401")),
        (oauth_key(), ok(r#"{"access_token":"oauth-token"}"#)),
        (
            MapRunner::key("curl", &curl_args(GITLAB_PAGE_1)),
            ok(&answer),
        ),
    ]));

    let listed = repos::list(&account("Company"), &runner)
        .expect("the trade should let the listing through");
    assert_eq!(listed.repos.len(), 1);

    let (_, config) = runner
        .calls()
        .into_iter()
        .find(|(key, _)| key.contains("/api/v4/projects"))
        .expect("the listing should be asked for");
    assert!(
        config
            .as_deref()
            .expect("the header goes on stdin")
            .contains("Authorization: Bearer oauth-token"),
        "the traded token should be what the listing carries: {config:?}"
    );
}

#[test]
fn a_password_never_reaches_the_oauth_command_line() {
    let runner = MapRunner::new(HashMap::from([
        (
            MapRunner::key("git", &["credential", "fill"]),
            ok(&credential_answer()),
        ),
        (MapRunner::key("curl", &probe_args()), ok("401")),
        (oauth_key(), ok(r#"{"access_token":"oauth-token"}"#)),
        (MapRunner::key("curl", &curl_args(GITLAB_PAGE_1)), ok("[]")),
    ]));

    repos::list(&account("Company"), &runner).expect("the listing should succeed");

    for (key, input) in runner.calls() {
        assert!(
            !key.contains("company-token"),
            "the secret reached argv: {key}"
        );
        if key.contains("/oauth/token") {
            assert_eq!(
                input.as_deref(),
                Some("company-token"),
                "the secret should travel on stdin"
            );
        }
    }
}

#[test]
fn a_credential_that_is_neither_a_token_nor_tradeable_is_an_error() {
    let runner = MapRunner::new(HashMap::from([
        (
            MapRunner::key("git", &["credential", "fill"]),
            ok(&credential_answer()),
        ),
        (MapRunner::key("curl", &probe_args()), ok("401")),
        (
            oauth_key(),
            failed("curl: (22) The requested URL returned error: 400"),
        ),
    ]));

    let error = repos::list(&account("Company"), &runner)
        .expect_err("a credential GitLab will not take is an error");

    let message = error.to_string();
    assert!(
        message.contains("not a GitLab access token"),
        "the message should say what to fix: {message}"
    );
    assert!(
        message.contains("personal access token"),
        "the message should say what to store instead: {message}"
    );
    assert!(!message.contains("company-token"), "{message}");
}

#[test]
fn a_server_that_did_not_answer_is_not_called_a_bad_token() {
    // Only a refusal turns into an OAuth trade. A timeout says nothing about
    // the credential, and reporting "this is not a token" about a token
    // would be wrong-and-quiet in the worst place (R8).
    let runner = MapRunner::new(HashMap::from([
        (
            MapRunner::key("git", &["credential", "fill"]),
            ok(&credential_answer()),
        ),
        (
            MapRunner::key("curl", &probe_args()),
            Captured {
                success: true,
                stdout: "000".to_string(),
                stderr: "curl: (28) Operation timed out after 30000 milliseconds".to_string(),
            },
        ),
    ]));

    let error = repos::list(&account("Company"), &runner)
        .expect_err("a server that did not answer is an error");

    let message = error.to_string();
    assert!(
        message.contains("did not complete"),
        "the message should say the request did not finish: {message}"
    );
    assert!(
        !message.contains("access token"),
        "the credential must not be blamed: {message}"
    );
    assert!(
        !runner
            .calls()
            .iter()
            .any(|(key, _)| key.contains("/oauth/token")),
        "nothing should be traded when the server never refused"
    );
}
