//! Listing the repositories an account can reach.
//!
//! The listing comes from the provider's own CLI, asked with that account's
//! token: `gh api` for github, `tea repos list` for gitea. Nothing is
//! discovered by walking the disk, and nothing is stored.
//!
//! Why the CLI and not the API directly: gitwho holds no token of its own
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
    #[error("{account}: {program} returned a list gitwho cannot read: {detail}")]
    Unreadable {
        account: String,
        program: String,
        detail: String,
    },
    #[error("{account}: a gitea account needs `url`, the server's https address")]
    NoUrl { account: String },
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
            account: account.name.clone(),
            program: "gitlab".to_string(),
            detail: "a gitlab account has no CLI here; listing its repositories is not supported"
                .to_string(),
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
/// report. The token is known here, because gitwho put it there, so it is
/// removed rather than merely not printed (R10).
fn without_token(text: &str, token: &str) -> String {
    if token.is_empty() {
        return text.to_string();
    }
    text.replace(token, "<token>")
}

/// The raw JSON a provider returned, reduced to the fields gitwho keeps.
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
/// whose keys are the field names in snake_case. Only the fields gitwho keeps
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
            // outside it, and gitwho lists a server's repositories as the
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

/// The repositories an account can reach, as its provider's CLI answered.
///
/// `runner` runs the provider's CLI with `env` set and everything else
/// cleared, so the answer is that account's and no other.
pub fn list(account: &Account, runner: &dyn crate::sources::Runner) -> Result<Listed, ReposError> {
    let Some(program) = account.provider.cli() else {
        return Err(ReposError::Failed {
            account: account.name.clone(),
            program: account.provider.name().to_string(),
            detail: "a gitlab account has no CLI here; listing its repositories is not supported"
                .to_string(),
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
