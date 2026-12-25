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
//! [`push_verdict`] is the same question asked about a *push*, which has a
//! target: the remote being pushed to decides whether the key is the wrong one,
//! and only a push to that account's own remote is refused.
//!
//! All of them are called by `kova guard check` (the same facts, three
//! questions).
//!
//! The other half of the module is the hook those decisions run in: [`script`]
//! is what `git commit` and `git push` execute, and [`install`], [`remove`] and
//! [`status`] are its lifecycle. A hook that was already in the repository is
//! chained -- moved to `<hook>.kova-original` and run first -- rather than
//! replaced, because husky, lefthook and git-lfs all write that file and eating
//! one of them is the silent failure that makes a guard worse than none.

use std::path::{Path, PathBuf};

use crate::config::{Account, Defaults};
use crate::installed::{self, Entry, Journal, Kind};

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
    let Some(key) = account_key(account) else {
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

    let Some(problem) = key_problem(account, key, command) else {
        return Verdict::Ok;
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

/// Decide what to say about a push to `remote`, whose URL is `url`.
///
/// The spec's pre-push rule, and the reason this is not [`ssh_verdict`] on its
/// own: a push has a *target*, and the URL being pushed to is what says whether
/// the push leaves as the right person. `core.sshCommand` is per repository, so
/// judging it alone would refuse every push of a work repository to a personal
/// fork -- a legitimate thing to do -- with a fix that breaks the work remote.
///
/// So the remote's own URL decides, in this order:
///
/// - It is not an ssh URL: [`Verdict::Ok`]. `core.sshCommand` is not in play.
/// - The account declares no ssh key, or the repository pins none:
///   [`Verdict::Ok`]. `guard install` already said so once; saying it on every
///   push is the noise that teaches `--no-verify`.
/// - The key is this account's: [`Verdict::Ok`].
/// - The key is someone else's and the URL is this account's:
///   [`Verdict::Refuse`]. That push would land as the wrong person, and the fix
///   is this repository's.
/// - The key is someone else's and the URL is anyone else's -- a personal fork,
///   an upstream, a host no account claims: [`Verdict::Warn`]. The push is
///   allowed, because a personal key on a personal fork is exactly how a fork
///   is used, and blocking it would teach `--no-verify` on the one command the
///   guard exists to protect.
pub fn push_verdict(
    config: &crate::config::Config,
    account: &Account,
    remote: &str,
    url: &str,
    ssh_command: Option<&str>,
    repo: &str,
) -> Verdict {
    let Some(key) = account_key(account) else {
        return Verdict::Ok;
    };
    if !is_ssh_url(url) || !ssh_command.is_some_and(|command| !command.trim().is_empty()) {
        return Verdict::Ok;
    }

    let command = ssh_command.unwrap_or_default().trim();
    let Some(problem) = key_problem(account, key, command) else {
        return Verdict::Ok;
    };
    let fix = format!(
        "git -C {} config core.sshCommand {}",
        quoted(repo),
        quoted(&format!("ssh -i {key} -o IdentitiesOnly=yes"))
    );

    // Who owns the URL being pushed to. `Some` only when exactly one account
    // claims it: a URL two accounts both claim is not an answer, and an
    // ambiguous config is not a reason to block a push.
    let owner = crate::resolve::resolve_url(config, url)
        .ok()
        .map(|resolved| resolved.account.name.clone());

    if owner.as_deref() == Some(account.name.as_str()) {
        return Verdict::Refuse(compose(
            crate::cli_i18n::t(
                "kova guard: refusing to push to this account's remote with another account's \
                 ssh key",
                "kova guard: 拒绝用别的账号的 ssh 密钥推送到本账号的 remote",
            )
            .to_string(),
            &[
                crate::cli_i18n::tf(
                    "{} ({}) belongs to the {} account",
                    "{}（{}）属于 {} 账号",
                    &[&remote, &url, &account.name],
                ),
                problem,
            ],
            &[fix],
        ));
    }

    let target = match owner {
        Some(owner) => crate::cli_i18n::tf(
            "{} ({}) belongs to the {} account, not to {}",
            "{}（{}）属于 {} 账号，不属于 {}",
            &[&remote, &url, &owner, &account.name],
        ),
        None => crate::cli_i18n::tf(
            "{} ({}) belongs to no declared account, so kova cannot tell whose push this is",
            "{}（{}）不属于任何已声明的账号，因此 kova 判断不了这次推送该是谁的",
            &[&remote, &url],
        ),
    };

    Verdict::Warn(compose(
        crate::cli_i18n::t(
            "kova guard: pushing with an ssh key that is not this account's; the push is allowed",
            "kova guard: 用不属于这个账号的 ssh 密钥推送；这次推送不会被拦下",
        )
        .to_string(),
        &[target, problem],
        &[fix],
    ))
}

/// The account's ssh key, when it declares one. The one place "declares a key"
/// is spelled, so the two ssh questions cannot disagree about it.
fn account_key(account: &Account) -> Option<&str> {
    account
        .ssh_key
        .as_deref()
        .map(str::trim)
        .filter(|key| !key.is_empty())
}

/// Whether `command` names someone else's key: the problem, in words that name
/// what was found.
///
/// `None` when the command names the account's key, which is the answer that
/// must never be refused (R8): a correct configuration spelled another way is
/// still correct.
fn key_problem(account: &Account, key: &str, command: &str) -> Option<String> {
    // The authoritative parse first: a command that spells the key out is
    // compared as a path, so `-i<key>` and `-i '<key>'` -- spellings a plain
    // text match refuses -- read the same as `-i <key>`.
    if identity_file(command).is_some_and(|found| found == key) {
        return None;
    }
    // The text match stays as the fallback for the spellings `identity_file`
    // cannot parse (a key behind a wrapper, `IdentityFile` in an `-o` word it
    // does not split).
    if mentions(command, key) {
        return None;
    }

    Some(match identity_file(command) {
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
    })
}

/// Whether a remote URL would be fetched over ssh, which is the only case where
/// `core.sshCommand` has anything to do with a push.
///
/// Two shapes: `ssh://[user@]host/path`, and git's scp-like `[user@]host:path`.
/// An `https://` URL with a username in it is not ssh, which is why the scheme
/// is checked before the `@`.
fn is_ssh_url(url: &str) -> bool {
    url.starts_with("ssh://") || (url.contains('@') && !url.contains("://"))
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
    // A message with nothing to do about it says what it found and stops: a
    // "fix" header with no command under it is a heading for an empty list.
    if !fixes.is_empty() {
        message.push_str("\n  ");
        message.push_str(crate::cli_i18n::t(
            "fix (this repository only):",
            "修复（只改本仓库）：",
        ));
        for fix in fixes {
            message.push_str("\n    ");
            message.push_str(fix);
        }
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

/// The line that identifies a hook kova wrote.
///
/// Read from the file, not from the journal: the journal moves with
/// `KOVA_CONFIG` and can be damaged or lost, while the hook stays in the
/// repository. Whoever asks "is this kova's hook?" is asking about the file in
/// front of them.
pub const MARKER: &str = "# kova guard";

/// The hooks kova installs, in the order it writes them.
///
/// Both, from one command: a guard that covered only `git commit` would let a
/// push leave under the wrong ssh key, and `kova guard remove` takes the two out
/// together.
const HOOKS: [&str; 2] = ["pre-commit", "pre-push"];

/// What the hook that was already there is moved to, beside itself.
///
/// Beside and not into a backup directory: it is the user's hook, not kova's,
/// and it goes back byte for byte when the guard is removed.
pub(crate) const ORIGINAL: &str = ".kova-original";

/// What [`install`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installed {
    /// A hook kova did not write was found: it is now at `<hook>.kova-original`
    /// and the hook kova wrote runs it first.
    pub chained: bool,
}

/// What [`remove`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Removed {
    /// A hook that was in the repository before kova was put back where it was.
    pub restored: bool,
}

/// Whether kova's guard is installed in a repository, read from the hook file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Guarded {
    /// No hook of kova's: the file is missing, or it is someone else's.
    Absent,
    /// kova's hook is there, with nothing of the user's to chain.
    Ours,
    /// kova's hook is there and runs the hook it found beside it.
    OursChaining,
    /// kova's hook is in the repository's own hooks directory, but git runs
    /// hooks from somewhere else (`core.hooksPath`, carried here as git
    /// reports it). The hook is installed and will never run; `install`
    /// refuses to create this state, and `status` must not call it `Ours`.
    Bypassed(String),
}

/// The hook kova writes for `hook` (`"pre-commit"` or `"pre-push"`).
///
/// `kova` is quoted for the shell, so a binary under a path with a space in it
/// works. The chained hook is found as `$0.kova-original` rather than as a path
/// baked in at install time: git runs a hook by whatever path it was found at,
/// and the repository may have been moved since.
pub fn script(kova: &str, hook: &str) -> String {
    let bypass = if hook == "pre-push" {
        "git push --no-verify"
    } else {
        "git commit --no-verify"
    };
    // git hands a `pre-push` hook the remote it is pushing to as its first
    // argument, and which remote it is decides everything about that push: a
    // work repository pushed to a personal fork is legitimate, and a hook that
    // cannot see the difference has to guess (R8).
    let checked = if hook == "pre-push" {
        "pre-push \"$1\""
    } else {
        "pre-commit"
    };
    format!(
        "#!/bin/sh\n\
         {marker}\n\
         # {written}\n\
         # {bypass}\n\
         # {chained}\n\
         if [ -x \"$0{original}\" ]; then\n\
         \x20   \"$0{original}\" \"$@\" || exit $?\n\
         fi\n\
         exec {kova} guard check {checked}\n",
        marker = MARKER,
        written = crate::cli_i18n::t(
            "Written by `kova guard install`; `kova guard remove` takes it out.",
            "由 `kova guard install` 写入；`kova guard remove` 可以撤掉。",
        ),
        bypass = crate::cli_i18n::tf(
            "Bypass it once with `{}`.",
            "临时绕过一次：`{}`",
            &[&bypass],
        ),
        chained = crate::cli_i18n::tf(
            "If a hook was here before kova, it is at {}.kova-original and runs first.",
            "若 kova 之前已有钩子，它位于 {}.kova-original，会先运行。",
            &[&hook],
        ),
        original = ORIGINAL,
        kova = crate::shim::shell_quote(kova),
    )
}

/// Install kova's hooks into `repo`, chaining whatever hook was already there.
///
/// `kova` is the binary the hook will run -- the absolute path, because a hook
/// inherits whatever `PATH` the commit had and kova is not always on it. `dir`
/// is the directory the journal lives in; the caller owns it, the way every
/// other write outside kova's own directory does (`KOVA_CONFIG` moves it).
///
/// Nothing is installed where it could not run: a repository with its own
/// `core.hooksPath` gets an error rather than a hook git will never call, and a
/// `<hook>.kova-original` kova did not move there is reported rather than
/// overwritten. Both are states kova cannot undo, and a guard that is not
/// actually guarding is the wrong-but-quiet failure R8 rules out.
pub fn install(repo: &Path, kova: &str, dir: &Path) -> Result<Installed, String> {
    let hooks = hooks_dir(repo)?;
    if let Some(configured) = custom_hooks_path(repo) {
        return Err(crate::cli_i18n::tf(
            "cannot install the guard: this repository runs its hooks from {} \
             (core.hooksPath), so a hook kova wrote into the repository would never run",
            "无法安装 guard：本仓库的钩子来自 {}（core.hooksPath），kova 写进仓库的钩子永远不会运行",
            &[&configured],
        ));
    }

    let mut journal = Journal::load(dir);
    // Saving over a journal that could not be read would throw away every
    // earlier row, and leave these hooks looking like the only ones kova made.
    if journal.damaged() {
        return Err(crate::cli_i18n::tf(
            "cannot install the guard: {} is not a readable journal; move it aside and re-run",
            "无法安装 guard：{} 不是可读的 journal；请把它移开再重跑",
            &[&installed::journal_path(dir).display()],
        ));
    }

    // Every hook is checked before any of them is written: a refusal halfway
    // through would leave one hook installed and the other not, with no row for
    // either.
    for hook in HOOKS {
        let path = hooks.join(hook);
        let original = hooks.join(format!("{hook}{ORIGINAL}"));
        if present(&original) && !is_ours(&path)? {
            return Err(crate::cli_i18n::tf(
                "cannot install {}: {} is already there, and kova did not put it there; \
                 move it aside and re-run",
                "无法安装 {}：{} 已经存在，且不是 kova 放的；请把它移开再重跑",
                &[&path.display(), &original.display()],
            ));
        }
    }

    std::fs::create_dir_all(&hooks).map_err(|error| {
        crate::cli_i18n::tf(
            "cannot create {}: {}",
            "无法创建 {}：{}",
            &[&hooks.display(), &error],
        )
    })?;

    let at = installed::now_rfc3339();
    let mut chained = false;
    for hook in HOOKS {
        let path = hooks.join(hook);
        let original = hooks.join(format!("{hook}{ORIGINAL}"));

        // A hook kova did not write is moved aside, not replaced: husky,
        // lefthook and git-lfs all write this file, and a guard that ate one of
        // them would silently stop running someone's tests.
        let mut moved = false;
        if present(&path) && !is_ours(&path)? {
            std::fs::rename(&path, &original).map_err(|error| {
                crate::cli_i18n::tf(
                    "cannot move {} aside: {}",
                    "无法把 {} 移到一边：{}",
                    &[&path.display(), &error],
                )
            })?;
            moved = true;
        }
        chained |= moved || present(&original);

        if let Err(error) = installed::write_atomic(&path, &script(kova, hook)) {
            // The user's hook goes back: taking a hook away and leaving nothing
            // in its place is the failure the chain exists to prevent. If the
            // way back fails too, that belongs in the error: a swallowed rename
            // leaves the user with no hook and no idea where it went.
            if moved {
                if let Err(back) = std::fs::rename(&original, &path) {
                    return Err(crate::cli_i18n::tf(
                        "cannot write {}: {}; and the hook kova moved aside could not be put \
                         back: {} -- it is at {}",
                        "无法写入 {}：{}；而且被移开的原钩子也放不回去：{} —— 它位于 {}",
                        &[&path.display(), &error, &back, &original.display()],
                    ));
                }
            }
            return Err(error);
        }
        make_executable(&path)?;

        journal.record(Entry {
            kind: Kind::Hook,
            path: path.clone(),
            marker: Some(MARKER.to_string()),
            at: at.clone(),
            // A hook is kova's own artefact, and the chained original lives
            // beside it: there is nothing to copy.
            backup: None,
        });
    }

    journal.save(dir).map_err(|error| {
        crate::cli_i18n::tf(
            "installed the guard in {} but could not record it: {}",
            "已把 guard 装进 {}，但记账失败：{}",
            &[&repo.display(), &error],
        )
    })?;

    Ok(Installed { chained })
}

/// Take kova's hooks out of `repo`, putting back whatever was there before.
///
/// `dir` is the journal directory, and the rows are forgotten here because
/// nothing else forgets them: `uninstall` never removes a `Kind::Hook` row, it
/// points at this command.
///
/// A hook kova did not write is left exactly as it is -- deleting someone
/// else's hook is the one thing this command must not do -- but a
/// `<hook>.kova-original` kova never moved there is an error rather than
/// something to overwrite.
pub fn remove(repo: &Path, dir: &Path) -> Result<Removed, String> {
    // Both directories, because both can hold a hook kova wrote: the one git
    // runs from (which `core.hooksPath` moves), and the repository's own. A
    // hook of kova's stranded in the latter is exactly the state `status`
    // reports as `Bypassed`, and removing it is the undo.
    let mut places = vec![hooks_dir(repo)?];
    if let Ok(own) = own_hooks_dir(repo) {
        if !places.contains(&own) {
            places.push(own);
        }
    }

    let mut journal = Journal::load(dir);
    if journal.damaged() {
        return Err(crate::cli_i18n::tf(
            "cannot remove the guard: {} is not a readable journal; move it aside and re-run",
            "无法撤掉 guard：{} 不是可读的 journal；请把它移开再重跑",
            &[&installed::journal_path(dir).display()],
        ));
    }

    let mut restored = false;
    for hooks in places {
        for hook in HOOKS {
            let path = hooks.join(hook);
            let original = hooks.join(format!("{hook}{ORIGINAL}"));
            match (is_ours(&path)?, present(&original), present(&path)) {
                // kova's hook with the original beside it: the original goes
                // back where it was, byte for byte.
                (true, true, _) => {
                    rename(&original, &path)?;
                    restored = true;
                }
                // kova's hook and nothing to chain: the file is simply gone.
                (true, false, _) => {
                    std::fs::remove_file(&path).map_err(|error| {
                        crate::cli_i18n::tf(
                            "cannot remove {}: {}",
                            "无法删除 {}：{}",
                            &[&path.display(), &error],
                        )
                    })?;
                }
                // kova's file is gone and only the moved-aside original is
                // left -- someone deleted the hook by hand. Putting the
                // original back is still the undo, and leaving it stranded
                // would be the silent half of a removal that reported success.
                (false, true, false) => {
                    rename(&original, &path)?;
                    restored = true;
                }
                // A hook someone else wrote with an original kova never moved
                // there: a state kova did not create, and it will not overwrite
                // it.
                (false, true, true) => {
                    return Err(crate::cli_i18n::tf(
                        "cannot remove {}: it is not kova's hook, and {} is beside it as well; \
                         kova did not create that state, so it is left alone",
                        "无法撤掉 {}：它不是 kova 的钩子，旁边还有 {}；这个状态不是 kova 造成的，\
                         因此不做改动",
                        &[&path.display(), &original.display()],
                    ));
                }
                // Nothing of kova's here: a hook someone else wrote is not
                // kova's to delete, and a row claiming kova wrote it is no
                // longer true.
                (false, false, _) => {}
            }
            journal.forget(Kind::Hook, &path);
        }
    }

    journal.save(dir).map_err(|error| {
        crate::cli_i18n::tf(
            "removed the guard from {} but could not record it: {}",
            "已从 {} 撤掉 guard，但记账失败：{}",
            &[&repo.display(), &error],
        )
    })?;

    Ok(Removed { restored })
}

/// Whether kova's guard is installed in `repo`.
///
/// Read from the `pre-commit` hook -- the one `git commit` always runs -- and
/// from the file's own content, so the answer survives a moved journal. Read
/// from the directory git actually runs hooks from, so a commit in a linked
/// worktree reports the hook it really executes.
///
/// `Absent` means "no hook of kova's here", which also covers a repository that
/// could not be read at all: this function has no error channel, and the places
/// that need to know (install, remove) ask [`hooks_dir`] themselves and say so.
pub fn status(repo: &Path) -> Guarded {
    let Ok(hooks) = hooks_dir(repo) else {
        return Guarded::Absent;
    };
    let ours = |dir: &Path| is_ours(&dir.join(HOOKS[0])).unwrap_or(false);
    if ours(&hooks) {
        return if present(&hooks.join(format!("{}{ORIGINAL}", HOOKS[0]))) {
            Guarded::OursChaining
        } else {
            Guarded::Ours
        };
    }
    // With `core.hooksPath` set, a hook kova left in the repository's own hooks
    // directory is installed and never run. `install` refuses to create that
    // state; `Ours` here would be the claim the refusal exists to prevent (R8).
    if let Some(configured) = custom_hooks_path(repo) {
        if let Ok(own) = own_hooks_dir(repo) {
            if own != hooks && ours(&own) {
                return Guarded::Bypassed(configured);
            }
        }
    }
    Guarded::Absent
}

/// The directory git runs this repository's hooks from.
///
/// Asked of git rather than assumed to be `<repo>/.git/hooks`, because the
/// answer has to be right in three places a derivation gets wrong: a
/// subdirectory of the repository, a linked worktree (whose `.git` is a file,
/// and whose commits run the *main* repository's hooks), and a repository with
/// `core.hooksPath` set, which moves the whole directory. `--git-path hooks`
/// is git's own answer to "where do you look for hooks". Not a repository is an
/// error carrying git's own words, because "installed nothing" and "installed a
/// hook that never runs" look the same afterwards.
fn hooks_dir(repo: &Path) -> Result<PathBuf, String> {
    rev_parse_path(repo, &["--git-path", "hooks"])
}

/// The repository's own hooks directory, where `core.hooksPath` does not move
/// it.
///
/// `--git-common-dir` rather than `--absolute-git-dir`: in a linked worktree the
/// latter is `<main>/.git/worktrees/<name>`, while the hooks live in the main
/// repository's `.git/hooks`.
fn own_hooks_dir(repo: &Path) -> Result<PathBuf, String> {
    rev_parse_path(repo, &["--git-common-dir"]).map(|dir| dir.join("hooks"))
}

/// One absolute path asked of git.
fn rev_parse_path(repo: &Path, what: &[&str]) -> Result<PathBuf, String> {
    let output = std::process::Command::new("git")
        .args(["rev-parse", "--path-format=absolute"])
        .args(what)
        .current_dir(repo)
        .output()
        .map_err(|error| {
            crate::cli_i18n::tf("cannot run git: {}", "无法运行 git：{}", &[&error])
        })?;
    if !output.status.success() {
        let said = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(crate::cli_i18n::tf(
            "cannot find this repository's hooks: {}",
            "找不到本仓库的 hooks：{}",
            &[&said],
        ));
    }
    let dir = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if dir.is_empty() {
        return Err(crate::cli_i18n::tf(
            "cannot find this repository's hooks: git named no directory",
            "找不到本仓库的 hooks：git 没有给出目录",
            &[],
        ));
    }
    Ok(PathBuf::from(dir))
}

/// The repository's `core.hooksPath`, when it sets one.
///
/// Read from git, so a global setting counts too: it is the value git would
/// actually use, and with one set a hook in `.git/hooks` is never run.
fn custom_hooks_path(repo: &Path) -> Option<String> {
    let output = std::process::Command::new("git")
        .args(["config", "--get", "core.hooksPath"])
        .current_dir(repo)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let value = String::from_utf8_lossy(&output.stdout).trim().to_string();
    (!value.is_empty()).then_some(value)
}

/// Whether a hook at `path` is one kova wrote.
///
/// A file that cannot be read is an error, not "not ours": both answers would
/// lead to moving it aside, and one of them is a guess.
fn is_ours(path: &Path) -> Result<bool, String> {
    match std::fs::read_to_string(path) {
        // The marker *line*, not the marker text: a hook of someone else's that
        // merely mentions `# kova guard` in a comment is still theirs, and
        // taking it over would stop their tests from running.
        Ok(text) => Ok(text.lines().any(|line| line.trim() == MARKER)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(crate::cli_i18n::tf(
            "cannot read {}: {}",
            "无法读取 {}：{}",
            &[&path.display(), &error],
        )),
    }
}

/// Whether anything at all is at `path`.
///
/// `symlink_metadata` rather than `exists`, which follows the link: a dangling
/// symlink is still something at the path, and it is something kova must not
/// silently write over.
fn present(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok()
}

fn rename(from: &Path, to: &Path) -> Result<(), String> {
    std::fs::rename(from, to).map_err(|error| {
        crate::cli_i18n::tf(
            "cannot move {} to {}: {}",
            "无法把 {} 移到 {}：{}",
            &[&from.display(), &to.display(), &error],
        )
    })
}

/// Make the hook executable, which is what makes git run it at all.
#[cfg(unix)]
fn make_executable(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;

    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).map_err(|error| {
        // git ignores a hook it cannot execute, so a file that is there and not
        // executable is a guard that is not guarding anything: say both halves.
        crate::cli_i18n::tf(
            "wrote {} but could not make it executable: {}",
            "已写入 {}，但无法把它设为可执行：{}",
            &[&path.display(), &error],
        )
    })
}

/// Not Unix: git's own documentation puts hooks on a platform where the mode is
/// not how it decides, so there is nothing to set.
#[cfg(not(unix))]
fn make_executable(_path: &Path) -> Result<(), String> {
    Ok(())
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
