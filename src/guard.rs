//! The decision behind `kova guard`: does the identity the next commit would
//! be made under belong to the account that owns the repository?
//!
//! Pure on purpose. The caller reads `git config`, the remotes and
//! `accounts.toml` and hands the facts over, so the decision is testable
//! without a repository and costs nothing on the commit path (R15).
//!
//! The rule is "not the wrong person", not "the identical email": a GitHub
//! noreply address and a company alias are legitimate ways to commit, and
//! refusing them would teach people to reach for `--no-verify` instead of for
//! the fix. Only an email that belongs to *another declared account* is
//! confusion, and only a pinned identity is refused -- one inherited from the
//! global config is a warning, because it is not something this repository
//! chose (R8).

use crate::config::{Account, Defaults};

/// The author identity git will use for the next commit in a repository.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Identity {
    /// `user.name` as git resolves it, or `None` when unset.
    pub name: Option<String>,
    /// `user.email` as git resolves it, or `None` when unset.
    pub email: Option<String>,
    /// Whether the repository settles its own identity -- a local `user.email`
    /// or a local `include.path`, as [`crate::git::identity_pinned`] reports.
    /// An inherited identity was never chosen here; a pinned one was.
    pub pinned: bool,
}

/// What the guard has to say about an identity.
///
/// The message is for a person about to commit: what was found, and a fix that
/// applies to this repository only. It never suggests `--global`, because
/// switching the account globally is what this project forbids (R9).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// The identity belongs to this repository's account, or to no account.
    Ok,
    /// The identity is not the account's, but it came from the global config
    /// rather than from this repository: worth saying, not worth blocking.
    Warn(String),
    /// The identity belongs to another account. The message carries the fix.
    Refuse(String),
}

/// The author name an account commits under: its own `gitName`, or the one
/// `[defaults]` supplies.
pub fn author_name<'a>(account: &'a Account, defaults: &'a Defaults) -> Option<&'a str> {
    account.git_name.as_deref().or(defaults.git_name.as_deref())
}

/// Decide what to say about `identity` for a repository owned by `account`.
///
/// `accounts` is every declared account, because a foreign email is only
/// recognisable against the others. `repo` is the repository path as the user
/// would type it; it appears in the fix command.
///
/// The name is judged against `account.git_name` alone. Callers holding the
/// whole [`Config`](crate::config::Config) should use
/// [`verdict_with_defaults`], which also honours `defaults.gitName`.
pub fn verdict(
    account: &Account,
    identity: &Identity,
    accounts: &[Account],
    repo: &str,
) -> Verdict {
    decide(
        account,
        account.git_name.as_deref(),
        identity,
        accounts,
        repo,
    )
}

/// [`verdict`], with `defaults.gitName` standing in for an account that
/// declares no name of its own -- the same resolution `sync` and `doctor` use,
/// so the guard cannot disagree with them about what the name should be.
pub fn verdict_with_defaults(
    account: &Account,
    defaults: &Defaults,
    identity: &Identity,
    accounts: &[Account],
    repo: &str,
) -> Verdict {
    decide(
        account,
        author_name(account, defaults),
        identity,
        accounts,
        repo,
    )
}

fn decide(
    account: &Account,
    expected_name: Option<&str>,
    identity: &Identity,
    accounts: &[Account],
    repo: &str,
) -> Verdict {
    let mut found: Vec<String> = Vec::new();
    let mut fixes: Vec<String> = Vec::new();
    // An identity the repository pins was chosen here, so a mismatch is a
    // mistake to stop; one inherited from the global config was never this
    // repository's decision, so it is a warning (spec: the guard's job is to
    // stop the wrong person, not to nag about where the right one came from).
    let blocking = identity.pinned;

    // An email that is this account's, or nobody's, is not a second account.
    if let Some(email) = identity.email.as_deref() {
        let foreign = !email.is_empty() && !email.eq_ignore_ascii_case(&account.email);
        if let Some(owner) = foreign
            .then(|| {
                accounts.iter().find(|other| {
                    other.name != account.name && other.email.eq_ignore_ascii_case(email)
                })
            })
            .flatten()
        {
            found.push(crate::cli_i18n::tf(
                "this commit would be authored as {}, which is the {} account's email",
                "这次提交会以 {} 署名，那是 {} 账号的邮箱",
                &[&email, &owner.name],
            ));
            fixes.push(format!(
                "git -C {} config user.email {}",
                quoted(repo),
                quoted(&account.email)
            ));
        }
    }

    // A name that was never declared is not a name to judge: git derives one
    // of its own, and doctor is where a missing name is reported.
    if let (Some(expected), Some(name)) = (expected_name, identity.name.as_deref()) {
        if !name.is_empty() && name != expected {
            found.push(crate::cli_i18n::tf(
                "this commit would be authored as {}, but the {} account commits as {}",
                "这次提交会以 {} 署名，但 {} 账号的提交署名是 {}",
                &[&name, &account.name, &expected],
            ));
            fixes.push(format!(
                "git -C {} config user.name {}",
                quoted(repo),
                quoted(expected)
            ));
        }
    }

    if found.is_empty() {
        return Verdict::Ok;
    }

    let mut message = if blocking {
        crate::cli_i18n::t(
            "kova guard: refusing to commit with an identity that is not this account's",
            "kova guard: 拒绝以不属于这个账号的身份提交",
        )
    } else {
        crate::cli_i18n::t(
            "kova guard: this repository inherits an identity from your global git config, and \
             it does not match the account that owns the repository",
            "kova guard: 本仓库继承全局 git 配置里的身份，它和拥有这个仓库的账号不一致",
        )
    }
    .to_string();
    for line in &found {
        message.push_str("\n  ");
        message.push_str(line);
    }
    message.push_str("\n  ");
    message.push_str(crate::cli_i18n::t(
        "fix (this repository only):",
        "修复（只改本仓库）：",
    ));
    for fix in &fixes {
        message.push_str("\n    ");
        message.push_str(fix);
    }
    message.push_str("\n  ");
    message.push_str(crate::cli_i18n::t(
        "or bypass this once: git commit --no-verify",
        "或临时绕过一次：git commit --no-verify",
    ));

    if blocking {
        Verdict::Refuse(message)
    } else {
        Verdict::Warn(message)
    }
}

/// A shell word for a path or a name, quoted only when it has to be -- a plain
/// path stays exactly as the user would type it.
///
/// The fix is assembled here rather than written into the translated template,
/// so the command a person copies is the same string in every language: only
/// the label above it is translated.
fn quoted(value: &str) -> String {
    let plain = !value.is_empty()
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "/._-@+=:,%~".contains(c));
    if plain {
        value.to_string()
    } else {
        crate::shim::shell_quote(value)
    }
}

#[cfg(test)]
mod tests {
    use super::quoted;

    #[test]
    fn a_plain_path_is_left_as_typed_and_an_awkward_one_is_quoted() {
        assert_eq!(quoted("/repo"), "/repo");
        assert_eq!(quoted("me@example-corp.com"), "me@example-corp.com");
        assert_eq!(quoted("/Users/me/My Repo"), "'/Users/me/My Repo'");
        assert_eq!(quoted("it's here"), r#"'it'\''s here'"#);
        // An empty value would otherwise vanish from the command.
        assert_eq!(quoted(""), "''");
    }
}
