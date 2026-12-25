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
//!
//! The ssh half of the checklist is [`ssh_verdict`]: an account that declares
//! `sshKey` expects the repository's `core.sshCommand` to point at it. The
//! caller reads `git config` for the identity anyway, so it has that value too.
//!
//! Both functions are called by `kova guard check` (the same facts, two
//! questions).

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
/// recognisable against the others. `defaults` is the `[defaults]` table of the
/// same file, so the name is judged against `account.gitName` *or*
/// `defaults.gitName` -- the resolution `sync` and `doctor` use. `repo` is the
/// repository path as the user would type it; it appears in the fix command.
///
/// This is the only entry point on purpose: a variant that took no
/// [`Defaults`] would silently stop checking names for exactly the accounts
/// that rely on `defaults.gitName`, which is the wrong-but-quiet failure R8
/// rules out.
///
/// This answers the identity question only; call [`ssh_verdict`] with the
/// repository's `core.sshCommand` for the ssh question.
pub fn verdict(
    account: &Account,
    identity: &Identity,
    accounts: &[Account],
    defaults: &Defaults,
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

/// Decide what to say about the repository's `core.sshCommand` for an account
/// that pushes over ssh with `sshKey`.
///
/// Separate from [`verdict`] on purpose: the caller reads `git config` for
/// `user.name`/`user.email` anyway, so it has `core.sshCommand` in hand too,
/// and keeping this a second pure function leaves [`Identity`] -- which ten
/// call sites build -- alone.
///
/// The four answers, in order:
///
/// - The account declares no key (or an empty one): [`Verdict::Ok`]. kova makes
///   no claim about ssh for an account that never asked it to.
/// - The repository pins no command: [`Verdict::Warn`]. The account says which
///   key to use; ssh is free to pick another, so the push may authenticate as
///   the wrong person -- worth saying, not worth blocking, because it is also
///   how a host alias in `~/.ssh/config` is supposed to work.
/// - The command names the account's key: [`Verdict::Ok`].
/// - Anything else: [`Verdict::Refuse`], naming the key it found when the
///   command reveals one, with a per-repository fix.
///
/// A different spelling of the same file (`~/.ssh/id_ed25519_work` written as
/// `/Users/me/.ssh/id_ed25519_work`, or a symlink) reads as a mismatch: proving
/// two paths are the same key needs the filesystem, and this function is pure.
/// The refusal is not silent and its fix is the command that settles it:
/// `ssh -i <key> -o IdentitiesOnly=yes`. `-i` alone would not, because ssh
/// still offers the agent and its default identity files afterwards, so the
/// wrong account can win anyway; `IdentitiesOnly` is what pins the choice.
///
/// The fix replaces `core.sshCommand` wholesale, and the refusal says so and
/// names the command it replaces: merging options it does not understand
/// (a `ProxyCommand` for a bastion, a port, a wrapper's flags) by string
/// surgery would produce a half-correct command, and a user told plainly what
/// was replaced can put back what they still need.
pub fn ssh_verdict(account: &Account, ssh_command: Option<&str>, repo: &str) -> Verdict {
    let Some(key) = account
        .ssh_key
        .as_deref()
        .map(str::trim)
        .filter(|key| !key.is_empty())
    else {
        return Verdict::Ok;
    };

    let command = ssh_command.unwrap_or_default().trim();
    // `-i` alone leaves ssh free to try the agent and its default keys first;
    // `IdentitiesOnly` is the option that actually makes this key the one used.
    let fix = format!(
        "git -C {} config core.sshCommand {}",
        quoted(repo),
        quoted(&format!("ssh -i {key} -o IdentitiesOnly=yes"))
    );

    if command.is_empty() {
        return Verdict::Warn(compose(
            crate::cli_i18n::t(
                "kova guard: this repository does not pin an ssh key, and this account has one",
                "kova guard: 本仓库没有固定 ssh 密钥，但这个账号有一个",
            )
            .to_string(),
            &[crate::cli_i18n::tf(
                "the {} account pushes with {}, but this repository sets no core.sshCommand, \
                 so ssh will use whichever key it finds first",
                "{} 账号用 {} 推送，但本仓库没有设置 core.sshCommand，ssh 会用先找到的那把密钥",
                &[&account.name, &key],
            )],
            &[fix],
        ));
    }

    // The authoritative parse first: a command that spells the key out is
    // compared as a path, so `-i<key>` and `-i '<key>'` -- spellings a plain
    // text match refuses -- read the same as `-i <key>`. A correct
    // configuration must never be refused (R8).
    if identity_file(command).is_some_and(|found| found == key) {
        return Verdict::Ok;
    }
    // The text match stays as the fallback for the spellings `identity_file`
    // cannot parse (a key behind a wrapper, `IdentityFile` in an `-o` word it
    // does not split).
    if mentions(command, key) {
        return Verdict::Ok;
    }

    let problem = match identity_file(command) {
        Some(found) => crate::cli_i18n::tf(
            "this repository's core.sshCommand uses {}, but the {} account pushes with {}",
            "本仓库的 core.sshCommand 用的是 {}，但 {} 账号用 {} 推送",
            &[&found, &account.name, &key],
        ),
        None => crate::cli_i18n::tf(
            "this repository's core.sshCommand does not use {}, which is the {} account's \
             sshKey",
            "本仓库的 core.sshCommand 没有用 {}，那是 {} 账号的 sshKey",
            &[&key, &account.name],
        ),
    };

    let replaces = crate::cli_i18n::tf(
        "this repository's current core.sshCommand is {}, and the fix below replaces it \
         whole: put back anything it still needs (a ProxyCommand, a port, a wrapper's flags)",
        "本仓库现在的 core.sshCommand 是 {}，下面的修复会整条替换它：它还需要的东西\
         （ProxyCommand、端口、包装脚本的参数）请自行加回",
        &[&command],
    );

    Verdict::Refuse(compose(
        crate::cli_i18n::t(
            "kova guard: refusing to push with an ssh key that is not this account's",
            "kova guard: 拒绝用不属于这个账号的 ssh 密钥推送",
        )
        .to_string(),
        &[problem, replaces],
        &[fix],
    ))
}

/// Whether `command` names `key` as a whole path, rather than merely starting
/// with it: `~/.ssh/id_ed25519` is a prefix of `~/.ssh/id_ed25519_work`, and
/// calling those the same key would let the wrong one through quietly (R8).
fn mentions(command: &str, key: &str) -> bool {
    let boundary = |c: char| c.is_whitespace() || matches!(c, '=' | '"' | '\'');
    let mut from = 0;
    while let Some(at) = command[from..].find(key) {
        let start = from + at;
        let end = start + key.len();
        let before = at_boundary(command, start);
        let after = command[end..].chars().next().is_none_or(boundary);
        if before && after {
            return true;
        }
        from = end;
    }
    false
}

/// Whether the key starting at `start` begins a word: at the start of the
/// command, after whitespace or a quote, after `=`, or right after the `-i`
/// flag it is the argument of (`ssh -i~/.ssh/work`, which `identity_file`
/// parses too, so the two helpers must not disagree about it).
fn at_boundary(command: &str, start: usize) -> bool {
    let boundary = |c: char| c.is_whitespace() || matches!(c, '=' | '"' | '\'');
    match command[..start].chars().next_back() {
        None => true,
        Some(c) if boundary(c) => true,
        Some('i') => {
            // `-i` is two bytes and the `-` must open the word, or `foo-i` would
            // count as the flag.
            let flag = &command[..start - 1];
            flag.ends_with('-')
                && flag[..flag.len() - 1]
                    .chars()
                    .next_back()
                    .is_none_or(boundary)
        }
        Some(_) => false,
    }
}

/// The key `command` points at, when it is spelled out: `-i <path>`, `-i<path>`
/// or `-o IdentityFile=<path>`. `None` when the command hides it (a wrapper
/// script, a `ProxyCommand`), in which case there is nothing to name.
fn identity_file(command: &str) -> Option<String> {
    let words: Vec<&str> = command.split_whitespace().collect();
    for (at, word) in words.iter().enumerate() {
        let value = if let Some(rest) = word.strip_prefix("-i") {
            if rest.is_empty() {
                words.get(at + 1).copied()
            } else {
                Some(rest)
            }
        } else {
            word.strip_prefix("IdentityFile=")
        };
        let Some(value) = value else { continue };
        let value = value.trim_matches(|c| c == '"' || c == '\'');
        if !value.is_empty() {
            return Some(value.to_string());
        }
    }
    None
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

    let title = if blocking {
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
    let mut message = compose(title, &found, &fixes);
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

/// The shape every message has: what was found, then a fix that applies to
/// this repository only. The command lines are assembled in Rust rather than
/// written into the translated template, so the text a person copies is the
/// same bytes in every language and only the labels around it are translated.
fn compose(title: String, found: &[String], fixes: &[String]) -> String {
    let mut message = title;
    for line in found {
        message.push_str("\n  ");
        message.push_str(line);
    }
    message.push_str("\n  ");
    message.push_str(crate::cli_i18n::t(
        "fix (this repository only):",
        "修复（只改本仓库）：",
    ));
    for fix in fixes {
        message.push_str("\n    ");
        message.push_str(fix);
    }
    message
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
    use super::{identity_file, mentions, quoted};

    #[test]
    fn a_key_is_matched_as_a_path_and_not_as_a_prefix() {
        assert!(mentions("ssh -i ~/.ssh/work", "~/.ssh/work"));
        assert!(mentions(
            "ssh -o IdentitiesOnly=yes -i '~/.ssh/work'",
            "~/.ssh/work"
        ));
        assert!(!mentions("ssh -i ~/.ssh/working", "~/.ssh/work"));
        assert!(!mentions("ssh -i ~/.ssh/work-old", "~/.ssh/work"));
    }

    #[test]
    fn the_unspaced_i_flag_is_a_boundary_too() {
        // `identity_file` parses `-i<path>`, so `mentions` must not call it a
        // mismatch: a correct command may never be refused (R8).
        assert!(mentions("ssh -i~/.ssh/work", "~/.ssh/work"));
        assert!(mentions("ssh -o X=1 -i~/.ssh/work", "~/.ssh/work"));
        // The flag has to open the word: `x-i` is not `-i`.
        assert!(!mentions("ssh /bin/x-i~/.ssh/work", "~/.ssh/work"));
    }

    #[test]
    fn the_key_a_command_points_at_is_read_from_i_or_identityfile() {
        assert_eq!(
            identity_file("ssh -i ~/.ssh/work").as_deref(),
            Some("~/.ssh/work")
        );
        assert_eq!(
            identity_file("ssh -i~/.ssh/work").as_deref(),
            Some("~/.ssh/work")
        );
        assert_eq!(
            identity_file("ssh -o IdentityFile=~/.ssh/work").as_deref(),
            Some("~/.ssh/work")
        );
        // Nothing to name: a wrapper or an option-only command.
        assert_eq!(identity_file("ssh -F /dev/null"), None);
        assert_eq!(identity_file("~/bin/ssh-wrapper"), None);
    }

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
