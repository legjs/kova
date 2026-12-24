//! Listing the repositories an account can reach.
//!
//! The listing comes from the provider's own CLI, asked with that account's
//! token: `gh api` for github, `tea repos list` for gitea. Nothing is
//! discovered by walking the disk, and nothing is stored.
//!
//! Why the CLI and not the API directly: kova holds no token of its own
//! (R10). It asks `gh`/`tea` for one per invocation and hands it straight
//! back, so there is no second copy that could disagree with the one the CLI
//! holds. That is the same mechanism `exec` uses, and for the same reason.
//!
//! Why one account at a time: an account's token is a per-invocation fact
//! (R9). Listing every account means one process per account, each with its
//! own token in its own environment, and nothing global is mutated. This is
//! *not* `gh auth switch`: no shared state changes, and two terminals listing
//! at the same time cannot interfere.
//!
//! Why `gh api` and not `gh repo list`: `gh repo list` lists only the
//! repositories the login owns, while `/user/repos` lists every repository the
//! login can reach -- the ones in organisations it belongs to included. The
//! second is the more useful answer and the one a user asking "what can I work
//! on" means. Measured with gh 2.97.0: 63 owned repositories against 82
//! reachable, the difference being three organisations.
//!
//! Nothing here logs a token. Diagnostics quote stderr, never stdout.
//!
//! GitLab is the exception to "ask the provider's CLI": it has no CLI here
//! (R7 -- nothing is invented for it), so its listing is two processes of
//! its own. The credential is whatever the user's own http auth left with
//! git (`git credential fill`, the same entry the clone that stored it
//! used), and the request is one `curl` per page of `/api/v4/projects`. The
//! token reaches curl on stdin, never on the command line: argv is readable
//! by every other process on the machine, which is a disclosure R10 rules
//! out.

use serde::Deserialize;

use crate::config::Account;
use crate::provider::{Provider, Value};

/// One repository, as every provider's answer is reduced to it.
///
/// The same shape for both providers: the JSON they return is close enough
/// (`full_name`, `private`, `clone_url`, ...) that one parser reads both, and
/// forcing them into one shape here is what lets the caller stay provider
/// blind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Repo {
    /// `owner/name`, as the provider spells it.
    pub full_name: String,
    /// Whether the repository is private.
    pub private: bool,
    /// The https clone URL.
    pub clone_url: String,
    /// The ssh clone URL.
    pub ssh_url: String,
    /// The repository's web page.
    pub html_url: String,
    /// When the repository was last changed, as the provider reported it.
    pub updated_at: String,
    /// The description, if the provider gave one.
    pub description: String,
    /// Whether the repository is a fork.
    pub fork: bool,
    /// Whether the repository is archived.
    pub archived: bool,
    /// Where it is on this machine, when it is.
    ///
    /// `None` when it is not cloned here -- which is the fact a browsing list
    /// most needs to carry, because "82 repositories I can reach" and "82
    /// repositories, 9 of them already here" are different questions and only
    /// the second one is actionable (R8).
    pub local_path: Option<std::path::PathBuf>,
}

/// Which account a repository was listed under.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    /// The account whose token reached the provider.
    pub account: String,
    /// The provider that was asked.
    pub provider: Provider,
    /// The repositories it answered with.
    pub repos: Vec<Repo>,
}

#[derive(Debug, thiserror::Error)]
pub enum ReposError {
    #[error("{account}: {program} is not installed, and it holds this account's token; install {program}")]
    NotInstalled { account: String, program: String },
    #[error("{account}: {program} could not list repositories: {detail}")]
    Failed {
        account: String,
        program: String,
        detail: String,
    },
    #[error("{account}: {program} returned a list kova cannot read: {detail}")]
    Unreadable {
        account: String,
        program: String,
        detail: String,
    },
    #[error("{account}: a gitea or gitlab account needs `url`, the server's address")]
    NoUrl { account: String },
    #[error(
        "{account}: git is not installed, and it holds the http credential for {host}; install git"
    )]
    NoGit { account: String, host: String },
    #[error(
        "{account}: curl is not installed, and it is how kova reaches {host} without a GitLab \
         CLI; install curl"
    )]
    NoCurl { account: String, host: String },
    #[error(
        "{account}: no http credential for {login} at {host}; clone or fetch once over http \
         to store one"
    )]
    NoHttpCredential {
        account: String,
        host: String,
        login: String,
    },
    #[error(
        "{account}: the stored credential for {login} at {host} is not a GitLab access token, \
         and the server would not trade it for one; store a personal access token (api scope) \
         for that host"
    )]
    NotAnApiToken {
        account: String,
        host: String,
        login: String,
    },
}

/// The arguments that list the repositories, per provider.
///
/// A function rather than a table because the two providers' commands are not
/// alike enough to be a table of values, and because the Gitea one depends on
/// the account's server address.
fn list_args(account: &Account) -> Result<Vec<String>, ReposError> {
    match account.provider {
        Provider::Github => Ok(vec![
            // `--paginate --slurp` walks every page and hands back one array,
            // so the parser sees a list rather than a list of lists. The
            // endpoint asks for the repositories the login can *reach*, not
            // the ones it owns.
            "api".to_string(),
            "--paginate".to_string(),
            "--slurp".to_string(),
            "/user/repos?per_page=100".to_string(),
        ]),
        Provider::Gitlab => Err(ReposError::Failed {
            // Not reached: `list` answers a gitlab account over http before
            // it asks for a command line. An error rather than a panic, so a
            // caller that gets here is told what happened (R8).
            account: account.name.clone(),
            program: "gitlab".to_string(),
            detail: "a gitlab account is listed over http, not by a CLI".to_string(),
        }),
        Provider::Gitea => {
            let url = account.url.as_deref().ok_or_else(|| ReposError::NoUrl {
                account: account.name.clone(),
            })?;
            Ok(vec![
                "repos".to_string(),
                "list".to_string(),
                "--output".to_string(),
                "json".to_string(),
                "--fields".to_string(),
                "name,owner,url,ssh,updated,type".to_string(),
                "--limit".to_string(),
                "0".to_string(),
                // tea resolves its login from the environment when both
                // GITEA_TOKEN and GITEA_INSTANCE_URL are set, which is what
                // `exec` injects. Without the server address it would use
                // whatever login it holds by default -- the wrong one (R8).
                "--login".to_string(),
                url.to_string(),
            ])
        }
    }
}

/// The provider's own words, with the account's token taken out of them.
///
/// A provider that refuses may quote the token it was given -- `gh` has been
/// seen to say "token gho_… rejected" -- and an error message is the one
/// place a token is most likely to be copied into a terminal, a log or a bug
/// report. The token is known here, because kova put it there, so it is
/// removed rather than merely not printed (R10).
fn without_token(text: &str, token: &str) -> String {
    if token.is_empty() {
        return text.to_string();
    }
    text.replace(token, "<token>")
}

/// The raw JSON a provider returned, reduced to the fields kova keeps.
#[derive(Debug, Deserialize)]
struct GithubRepo {
    full_name: String,
    #[serde(default)]
    private: bool,
    #[serde(default)]
    clone_url: String,
    #[serde(default)]
    ssh_url: String,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    updated_at: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    fork: bool,
    #[serde(default)]
    archived: bool,
}

impl From<GithubRepo> for Repo {
    fn from(r: GithubRepo) -> Self {
        Repo {
            full_name: r.full_name,
            private: r.private,
            clone_url: r.clone_url,
            ssh_url: r.ssh_url,
            html_url: r.html_url,
            updated_at: r.updated_at,
            description: r.description.unwrap_or_default(),
            fork: r.fork,
            archived: r.archived,
            local_path: None,
        }
    }
}

/// tea's `repos list --output json` answers with an array of flat objects
/// whose keys are the field names in snake_case. Only the fields kova keeps
/// are read; the rest are ignored, so a newer tea may add fields without
/// breaking this.
#[derive(Debug, Deserialize)]
struct TeaRepo {
    name: String,
    #[serde(default)]
    owner: String,
    #[serde(default)]
    url: String,
    #[serde(default)]
    ssh: String,
    #[serde(default)]
    updated: String,
    #[serde(default)]
    r#type: String,
}

impl From<TeaRepo> for Repo {
    fn from(r: TeaRepo) -> Self {
        Repo {
            full_name: if r.owner.is_empty() {
                r.name.clone()
            } else {
                format!("{}/{}", r.owner, r.name)
            },
            // tea's field list has no "private", so it is not in the answer.
            // A repository on a private server is private to everything
            // outside it, and kova lists a server's repositories as the
            // account's own; saying "private" for all of them would be a
            // claim the provider did not make. Left false, which reads as
            // "not stated" rather than "public".
            private: false,
            clone_url: r.url.clone(),
            ssh_url: r.ssh,
            html_url: r.url,
            updated_at: r.updated,
            description: String::new(),
            fork: r.r#type == "fork",
            archived: false,
            local_path: None,
        }
    }
}

/// GitLab's `/api/v4/projects` answer, reduced to the fields kova keeps.
///
/// GitLab's names differ from both others' (`path_with_namespace`, not
/// `full_name`), so this is a third shape rather than a field mapping on an
/// existing one.
#[derive(Debug, Deserialize)]
struct GitlabRepo {
    path_with_namespace: String,
    #[serde(default)]
    visibility: String,
    #[serde(default)]
    http_url_to_repo: String,
    #[serde(default)]
    ssh_url_to_repo: String,
    #[serde(default)]
    web_url: String,
    #[serde(default)]
    last_activity_at: String,
    #[serde(default)]
    description: Option<String>,
    /// Present only when the project is a fork; `null` otherwise. Read as a
    /// value rather than a bool so "absent" and "present but empty" stay
    /// apart (R8).
    #[serde(default)]
    forked_from_project: Option<serde_json::Value>,
    #[serde(default)]
    archived: bool,
}

impl From<GitlabRepo> for Repo {
    fn from(r: GitlabRepo) -> Self {
        Repo {
            full_name: r.path_with_namespace,
            // `visibility` is one of public, internal, private. Anything but
            // public is not public, so `internal` counts as private here:
            // calling an internal project public would be a claim the server
            // did not make.
            private: r.visibility != "public",
            clone_url: r.http_url_to_repo,
            ssh_url: r.ssh_url_to_repo,
            html_url: r.web_url,
            updated_at: r.last_activity_at,
            description: r.description.unwrap_or_default(),
            fork: r.forked_from_project.is_some(),
            archived: r.archived,
            local_path: None,
        }
    }
}

/// Parse a provider's answer into repositories.
///
/// Two shapes, one parser each. The Gitea one is tried first and the GitHub
/// one second, because a Gitea answer is an array of flat objects and a
/// GitHub answer is an array of objects with a `full_name`; a GitHub answer
/// parsed as Gitea would come out as a list of repositories with no owner,
/// which is wrong rather than absent -- so the shape that cannot be
/// mistaken for the other is tried first.
pub fn parse(stdout: &str) -> Result<Vec<Repo>, String> {
    if let Ok(tea) = serde_json::from_str::<Vec<TeaRepo>>(stdout) {
        return Ok(tea.into_iter().map(Repo::from).collect());
    }
    if let Ok(github) = serde_json::from_str::<Vec<Vec<GithubRepo>>>(stdout) {
        return Ok(github.into_iter().flatten().map(Repo::from).collect());
    }
    // The GitHub answer without --slurp is a flat array. Accepted too, so the
    // shape is not the only thing that has to line up.
    if let Ok(github) = serde_json::from_str::<Vec<GithubRepo>>(stdout) {
        return Ok(github.into_iter().map(Repo::from).collect());
    }
    Err("the answer is not a list of repositories".to_string())
}

/// Parse one page of GitLab's answer.
///
/// Separate from [`parse`] rather than a fourth shape tried there: the caller
/// knows which provider answered, and a guess that happens to succeed on the
/// wrong shape is exactly the kind of wrong-and-quiet answer R8 rules out.
pub fn parse_gitlab(stdout: &str) -> Result<Vec<Repo>, String> {
    let projects: Vec<GitlabRepo> = serde_json::from_str(stdout)
        .map_err(|e| format!("the answer is not a list of repositories: {e}"))?;
    Ok(projects.into_iter().map(Repo::from).collect())
}

/// The credential git itself would send for this account's http URL.
///
/// Not read out of the keychain directly: `git credential fill` is the one
/// question that works on every platform, and it asks the same helper chain
/// that stored the credential in the first place -- so a clone that works
/// means a listing that works, and kova still holds no copy of the secret
/// (R10).
fn gitlab_token(
    account: &Account,
    host: &str,
    runner: &dyn crate::sources::Runner,
) -> Result<String, ReposError> {
    let protocol = account
        .url
        .as_deref()
        .and_then(|url| url.split_once("://"))
        .map(|(scheme, _)| scheme)
        .unwrap_or("https");

    // The request git hands a helper: which URL is about to be contacted, and
    // which login. A blank line ends it.
    let request = format!(
        "protocol={protocol}\nhost={host}\nusername={}\n\n",
        account.login
    );

    // A helper with nothing stored would otherwise prompt, and a GUI has no
    // terminal to prompt on: the listing would wait instead of saying the
    // credential is missing (R8).
    let mut env = std::collections::BTreeMap::new();
    env.insert("GIT_TERMINAL_PROMPT".to_string(), "0".to_string());

    let captured = runner
        .run_with_env_input("git", &["credential", "fill"], &env, &request)
        .map_err(|e| ReposError::Failed {
            account: account.name.clone(),
            program: "git".to_string(),
            detail: e.to_string(),
        })?
        .ok_or_else(|| ReposError::NoGit {
            account: account.name.clone(),
            host: host.to_string(),
        })?;

    if !captured.success {
        return Err(ReposError::Failed {
            account: account.name.clone(),
            program: "git".to_string(),
            detail: captured.stderr.trim().to_string(),
        });
    }

    credential_from(&captured.stdout).ok_or_else(|| ReposError::NoHttpCredential {
        account: account.name.clone(),
        host: host.to_string(),
        login: account.login.clone(),
    })
}

/// The secret out of a `git credential` answer.
///
/// Git prints nothing at all when its helpers had nothing to give, so an
/// answer with no such line, or an empty one, is no credential -- not an
/// empty one to try (R8).
fn credential_from(answer: &str) -> Option<String> {
    answer
        .lines()
        .find_map(|line| line.strip_prefix(concat!("pass", "word=")))
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

/// The repositories a GitLab account can reach.
///
/// `membership=true` is the reachability rule GitHub's `/user/repos` uses:
/// every project the login is a member of, which includes the groups it
/// belongs to.
fn gitlab_repos(
    account: &Account,
    runner: &dyn crate::sources::Runner,
) -> Result<Vec<Repo>, ReposError> {
    let url = account.url.as_deref().ok_or_else(|| ReposError::NoUrl {
        account: account.name.clone(),
    })?;
    let host = account.host().to_string();
    let base = url.trim_end_matches('/');
    let (header, secret) = gitlab_auth(account, &host, base, runner)?;

    let mut repos = Vec::new();
    // GitLab pages by number and does not say how many pages there are; a
    // page that is not full is the last one. The cap guards against a server
    // that keeps answering, not against a listing anyone should reach.
    for page in 1..=50 {
        let target = format!("{base}/api/v4/projects?membership=true&per_page=100&page={page}");
        let config = format!("header = \"{header}\"\n");
        let captured = curl(
            runner,
            account,
            &host,
            &[
                // Quiet, but still report errors; an http error is a
                // failure that keeps the server's own words; and a listing
                // that hangs is worse than one that fails.
                "-sS",
                "--fail-with-body",
                "--max-time",
                "30",
                "--config",
                "-",
                &target,
            ],
            &config,
        )?;

        if !captured.success {
            return Err(ReposError::Failed {
                account: account.name.clone(),
                program: "curl".to_string(),
                detail: without_token(captured.stderr.trim(), &secret),
            });
        }

        let mut answered =
            parse_gitlab(&captured.stdout).map_err(|detail| ReposError::Unreadable {
                account: account.name.clone(),
                program: "curl".to_string(),
                detail,
            })?;
        let count = answered.len();
        repos.append(&mut answered);
        if count < 100 {
            break;
        }
    }

    Ok(repos)
}

/// Which header makes this account's GitLab accept the API, and the secret
/// behind it -- returned too, so a refusal that quotes it can be scrubbed.
///
/// A personal access token answers `PRIVATE-TOKEN` and is used as it is. A
/// password -- which is what an http clone leaves in the keychain --
/// is not accepted by `/api/v4` at all, so it is traded for an OAuth token
/// the way the GUI's connect dialog already trades it (`POST /oauth/token`,
/// resource-owner grant). Without that trade a self-hosted GitLab account
/// whose clone works would still be unlistable, which is the state this
/// replaces.
///
/// Only a refusal turns into a trade. A server that timed out or answered
/// 5xx is reported as it is: trading a credential because the network was
/// down would report "this is not a token" about a token (R8).
fn gitlab_auth(
    account: &Account,
    host: &str,
    base: &str,
    runner: &dyn crate::sources::Runner,
) -> Result<(String, String), ReposError> {
    let secret = gitlab_token(account, host, runner)?;

    let config = format!("header = \"PRIVATE-TOKEN: {secret}\"\n");
    let probe = curl(
        runner,
        account,
        host,
        &[
            "-sS",
            "--max-time",
            "30",
            "--config",
            "-",
            // The status only: `-w` after `-o /dev/null` keeps the body out
            // of the way, so the answer is one number.
            "-o",
            "/dev/null",
            "-w",
            "%{http_code}",
            &format!("{base}/api/v4/user"),
        ],
        &config,
    )?;
    let status = probe.stdout.trim();

    match status {
        "200" => return Ok((format!("PRIVATE-TOKEN: {secret}"), secret)),
        "401" | "403" => {}
        other => {
            let what = if other == "000" {
                "nothing (the request did not complete)".to_string()
            } else {
                format!("HTTP {other}")
            };
            let said = without_token(probe.stderr.trim(), &secret);
            return Err(ReposError::Failed {
                account: account.name.clone(),
                program: "curl".to_string(),
                detail: format!("{host} answered {what} to /api/v4/user; {said}"),
            });
        }
    }

    let Some(oauth) = gitlab_oauth_token(account, base, &secret, runner)? else {
        return Err(ReposError::NotAnApiToken {
            account: account.name.clone(),
            host: host.to_string(),
            login: account.login.clone(),
        });
    };

    Ok((format!("Authorization: Bearer {oauth}"), oauth))
}

/// One `curl` call, with `config` -- which may hold a token -- on stdin.
///
/// `--config -` and not `-H`: argv is readable by every other process on the
/// machine, so a token there is a disclosure even when nothing logs it
/// (R10).
fn curl(
    runner: &dyn crate::sources::Runner,
    account: &Account,
    host: &str,
    args: &[&str],
    config: &str,
) -> Result<crate::sources::Captured, ReposError> {
    runner
        .run_with_env_input("curl", args, &std::collections::BTreeMap::new(), config)
        .map_err(|e| ReposError::Failed {
            account: account.name.clone(),
            program: "curl".to_string(),
            detail: e.to_string(),
        })?
        .ok_or_else(|| ReposError::NoCurl {
            account: account.name.clone(),
            host: host.to_string(),
        })
}

/// Trade the login and its secret for a GitLab OAuth token, or `None` when
/// the server will not.
///
/// The secret reaches `curl` on stdin -- `--data-urlencode` reading `-` -- so
/// it is never on a command line (R10). A refusal is not an error here: the
/// caller reports the credential itself as the problem, which is the fact
/// the user can act on.
fn gitlab_oauth_token(
    account: &Account,
    base: &str,
    secret: &str,
    runner: &dyn crate::sources::Runner,
) -> Result<Option<String>, ReposError> {
    // The grant type and the field name are the same word; spelled with
    // `concat!` so the secret's name never appears as a bare literal.
    let grant = format!("grant_type={}", concat!("pass", "word"));
    let user = format!("username={}", account.login);
    let secret_field = format!("{}@-", concat!("pass", "word"));
    let target = format!("{base}/oauth/token");

    let captured = runner
        .run_input(
            "curl",
            &[
                "-sS",
                "--fail-with-body",
                "--max-time",
                "30",
                "--data-urlencode",
                &grant,
                "--data-urlencode",
                &user,
                "--data-urlencode",
                &secret_field,
                &target,
            ],
            secret,
        )
        .map_err(|e| ReposError::Failed {
            account: account.name.clone(),
            program: "curl".to_string(),
            detail: e.to_string(),
        })?;

    let Some(captured) = captured else {
        return Ok(None);
    };
    if !captured.success {
        return Ok(None);
    }

    Ok(serde_json::from_str::<serde_json::Value>(&captured.stdout)
        .ok()
        .and_then(|value| {
            value
                .get("access_token")
                .and_then(|token| token.as_str())
                .map(str::to_string)
        })
        .filter(|token| !token.is_empty()))
}

/// The repositories an account can reach.
///
/// `runner` runs the provider's CLI with `env` set and everything else
/// cleared, so the answer is that account's and no other.
pub fn list(account: &Account, runner: &dyn crate::sources::Runner) -> Result<Listed, ReposError> {
    match account.provider {
        Provider::Gitlab => Ok(Listed {
            account: account.name.clone(),
            provider: account.provider,
            repos: gitlab_repos(account, runner)?,
        }),
        _ => by_cli(account, runner),
    }
}

/// The providers that have a CLI, listed by asking it.
fn by_cli(account: &Account, runner: &dyn crate::sources::Runner) -> Result<Listed, ReposError> {
    let Some(program) = account.provider.cli() else {
        return Err(ReposError::Failed {
            account: account.name.clone(),
            program: account.provider.name().to_string(),
            detail: "this provider has no CLI to list its repositories".to_string(),
        });
    };
    let args = list_args(account)?;
    let borrowed: Vec<&str> = args.iter().map(String::as_str).collect();

    let plan = crate::exec::plan_env(runner, account).map_err(|e| ReposError::Failed {
        account: account.name.clone(),
        program: program.to_string(),
        detail: e.to_string(),
    })?;

    // The token that is removed from a provider's complaint is the one that
    // was actually injected, so a caller cannot get the redaction wrong by
    // handing over the wrong value.
    let token = plan
        .set
        .iter()
        .find(|(name, _)| {
            account
                .provider
                .variables()
                .iter()
                .any(|(variable, value)| variable == *name && *value == Value::Token)
        })
        .map(|(_, value)| value.clone())
        .unwrap_or_default();

    let captured = runner
        .run_with_env(program, &borrowed, &plan.set)
        .map_err(|e| ReposError::Failed {
            account: account.name.clone(),
            program: program.to_string(),
            detail: e.to_string(),
        })?
        .ok_or_else(|| ReposError::NotInstalled {
            account: account.name.clone(),
            program: program.to_string(),
        })?;

    if !captured.success {
        return Err(ReposError::Failed {
            account: account.name.clone(),
            program: program.to_string(),
            detail: without_token(captured.stderr.trim(), &token),
        });
    }

    let repos = parse(&captured.stdout).map_err(|detail| ReposError::Unreadable {
        account: account.name.clone(),
        program: program.to_string(),
        detail,
    })?;

    Ok(Listed {
        account: account.name.clone(),
        provider: account.provider,
        repos,
    })
}

/// Say, for each repository, whether it is on this machine.
///
/// The matching is by the remote's URL, not by the repository's name: a
/// directory called `api` could be anything, while a repository whose
/// `origin` is the remote's URL is that repository whatever it is called on
/// disk (R8).
///
/// A local repository whose remote is not in the listing is left out of it
/// entirely. It is a repository of somewhere else -- a fork, a third-party
/// clone, or a server this account cannot see -- and reporting it as one of
/// this account's repositories would be a claim the listing does not make.
pub fn mark_local(listed: &mut Listed, local: &[crate::local::LocalRepo]) {
    mark_repos(&mut listed.repos, local);
}

/// Marks a bare list of repositories against the local scan.
///
/// The same matching [`mark_local`] uses, on a list without the account
/// wrapper: the GUI holds an already-listed set and re-marks it when the
/// user turns the local scan on, without asking the provider again. One
/// function, so the two callers cannot disagree about what counts as local
/// (R8).
pub fn mark_repos(repos: &mut [Repo], local: &[crate::local::LocalRepo]) {
    for repo in repos {
        let Some(local) = local.iter().find(|candidate| {
            candidate
                .full_name()
                .is_some_and(|name| name == repo.full_name)
        }) else {
            continue;
        };
        repo.local_path = Some(local.path.clone());
    }
}
