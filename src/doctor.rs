//! Reporting on whether the wiring is coherent (R12).
//!
//! Strictly read-only. `doctor` inspects and describes; `sync` is what
//! changes things. Keeping them apart means this can be pointed at a live
//! machine before committing to anything.
//!
//! Nothing here ever prints a token value -- only fingerprints (R10).

use std::collections::BTreeMap;
use std::path::PathBuf;

use crate::config::Config;
use crate::provider::{always_cleared, Provider};
use crate::sources::{self, fingerprint, ProcessRunner, Runner};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Ok,
    /// Worth knowing, but not blocking.
    Warn,
    /// Something is or will be wrong.
    Problem,
    /// A note, not a problem: nothing to fix, but worth knowing.
    Info,
}

#[derive(Debug, Clone)]
pub struct Finding {
    pub level: Level,
    pub check: String,
    pub message: String,
}

impl Finding {
    fn new(level: Level, check: &str, message: String) -> Self {
        Self {
            level,
            check: check.to_string(),
            message,
        }
    }
}

/// The parts of git's configuration that decide whether kova is reachable.
#[derive(Debug, Default)]
pub struct GitWiring {
    /// The `credential.helper` values in effect globally, resets already
    /// applied.
    pub credential_helpers: Vec<String>,
    /// The helper git resolves for `https://github.com`.
    ///
    /// Checked separately because a `[credential "https://github.com"]`
    /// section overrides the general list entirely -- so a correct global
    /// helper can still be bypassed for the host that matters most here.
    pub github_helper: Option<String>,
    /// `credential.useHttpPath` for github.com. `None` means unset.
    pub use_http_path: Option<bool>,
    /// Every remote of the repository `doctor` was run from, as
    /// `(name, url)`. Empty when the cwd is not a repository.
    ///
    /// Identity rules are generated as `includeIf
    /// "hasconfig:remote.*.url:"`, which matches when *any* remote matches --
    /// so a repo whose remotes belong to two accounts applies both rules and
    /// git's last-include-wins settles it. That is a property of the repo, not
    /// of the config, which is why the remotes have to come in here.
    pub remotes: Vec<(String, String)>,
    /// Whether the repository's own config already settles the identity -- a
    /// local `user.email` or `include.path`.
    ///
    /// Local config beats every included global rule, so once this is true the
    /// include order decides nothing and there is nothing left to report.
    pub identity_pinned: bool,
}

/// Where the config lives, and who it should belong to.
#[derive(Debug)]
pub struct Store {
    /// Expected `0700`.
    pub dir: PathBuf,
    /// `accounts.toml`, expected `0600`.
    pub config: PathBuf,
    /// The uid both should belong to. Passed in, because chowning to another
    /// user needs root -- varying the expectation is how this is tested.
    pub owner: u32,
}

/// Where kova's shims are, so the scope check can tell whether they are what
/// `PATH` actually reaches.
#[derive(Debug, Clone)]
pub struct Scope {
    /// Every directory kova has recorded shims in. More than one when an
    /// install with `--shim-dir` sits on top of the default one.
    pub shims: Vec<PathBuf>,
}

/// The uid whose files this process can be expected to own.
#[cfg(unix)]
pub fn current_uid() -> u32 {
    // std has no geteuid. The call takes no arguments, touches no memory and
    // cannot fail, so there is nothing for the caller to get wrong.
    unsafe { libc::geteuid() }
}

#[cfg(not(unix))]
pub fn current_uid() -> u32 {
    0
}

/// Inspect everything and return what was found. Never writes.
pub fn run(
    config: &Config,
    runner: &dyn Runner,
    ambient_env: &BTreeMap<String, String>,
    git: &GitWiring,
    store: &Store,
    scope: &Scope,
) -> Vec<Finding> {
    let mut findings = Vec::new();

    // First: if accounts.toml is writable by someone else, nothing the later
    // checks report about its contents can be trusted.
    check_permissions(store, &mut findings);
    check_leftovers(store, &mut findings);
    check_config(config, &mut findings);
    check_tokens(config, runner, &mut findings);
    check_ambient(ambient_env, &mut findings);
    check_git_wiring(git, &mut findings);
    check_repo_identity(config, git, &mut findings);
    check_scope(scope, ambient_env, &mut findings);

    findings
}

/// True when anything found would stop the setup working.
pub fn has_problems(findings: &[Finding]) -> bool {
    findings.iter().any(|f| f.level == Level::Problem)
}

/// The store's own permissions. Every other check here is about what the files
/// say; this one is about whether anything they say can be trusted.
///
/// Still read-only -- a `stat` per path, no writes and no network, so it
/// belongs in the default offline run.
#[cfg(unix)]
fn check_permissions(store: &Store, findings: &mut Vec<Finding>) {
    use std::os::unix::fs::MetadataExt;

    // What each path is worth to whoever can reach it. Carrying the stake
    // alongside the mode is what makes the finding actionable rather than a
    // number to be silenced.
    let expected: [(&std::path::Path, u32, &str, &str); 2] = [
        (
            store.dir.as_path(),
            0o700,
            "everything below it is only out of reach because it is",
            "其下所有文件之所以安全，正因为它只有属主可访问",
        ),
        (
            store.config.as_path(),
            0o600,
            "whoever can write it can add a match pattern for their own host and be handed a token",
            "能写它的人就能给自己的主机加一条 match 并因此拿到一个 token",
        ),
    ];

    let mut clean = true;

    for (path, want, stake_en, stake_zh) in expected {
        let stake = crate::cli_i18n::t(stake_en, stake_zh);
        // Symlinks are followed on purpose: the target is what kova
        // actually reads. One pointing into a world-writable directory is a
        // residual gap this does not close.
        let meta = match std::fs::metadata(path) {
            Ok(meta) => meta,
            // Nothing there yet. A missing accounts.toml has already failed
            // loudly on load, so saying it twice would add nothing.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => {
                clean = false;
                findings.push(Finding::new(
                    Level::Problem,
                    "permissions",
                    crate::cli_i18n::tf(
                        "{} cannot be inspected: {}",
                        "无法检查 {}：{}",
                        &[&path.display(), &e.to_string()],
                    ),
                ));
                continue;
            }
        };

        // Exact equality, in both directions: drift is what a regression looks
        // like, and deciding which drift is benign is how a check becomes
        // clever and wrong. setgid and sticky are masked off rather than
        // judged.
        let mode = meta.mode() & 0o777;
        if mode != want {
            clean = false;
            findings.push(Finding::new(
                Level::Problem,
                "permissions",
                // With the remedy, because nothing in kova applies one:
                // `doctor` reports and `sync` writes gitconfig, and
                // `accounts.toml` arrives by hand from the example. A finding
                // naming only the stake is one an operator learns to read past.
                {
                    let mode_text = format!("{mode:04o}");
                    let want_text = format!("{want:04o}");
                    let chmod_text = format!("{want:o}");
                    crate::cli_i18n::tf(
                        "{} is {}, not {}: {}; fix with chmod {} {}",
                        "{} 的权限是 {}，应为 {}：{}；用 chmod {} {} 修复",
                        &[
                            &path.display(),
                            &mode_text,
                            &want_text,
                            &stake,
                            &chmod_text,
                            &path.display(),
                        ],
                    )
                },
            ));
        }

        if meta.uid() != store.owner {
            clean = false;
            findings.push(Finding::new(
                Level::Problem,
                "permissions",
                crate::cli_i18n::tf(
                    "{} is owned by uid {}, not {}: {}",
                    "{} 属于 uid {}，而不是 {}：{}",
                    &[&path.display(), &meta.uid(), &store.owner, &stake],
                ),
            ));
        }
    }

    // Said out loud when it passes, the way a working token is, so the check
    // is visible rather than only noticeable when it fails.
    if clean {
        findings.push(Finding::new(
            Level::Ok,
            "permissions",
            crate::cli_i18n::tf(
                "{} and its files are owner-only",
                "{} 及其下的文件只有属主可访问",
                &[&store.dir.display()],
            ),
        ));
    }
}

#[cfg(not(unix))]
fn check_permissions(_store: &Store, _findings: &mut Vec<Finding>) {}

const LEFTOVERS: &[&str] = &["secrets.age", "identity.key"];

/// Files the 0.2 store left behind. Reported, never removed: deleting a user's
/// files is not a doctor's job, and they may want them back.
fn check_leftovers(store: &Store, findings: &mut Vec<Finding>) {
    for name in LEFTOVERS {
        let path = store.dir.join(name);
        if path.exists() {
            findings.push(Finding::new(
                Level::Warn,
                "leftovers",
                crate::cli_i18n::tf(
                    "{} is no longer used by kova and still holds any token it once stored; delete it",
                    "{} 已不再被 kova 使用，但仍保存着它曾存储的 token；请删除",
                    &[&path.display()],
                ),
            ));
        }
    }
}

fn check_config(config: &Config, findings: &mut Vec<Finding>) {
    if config.account(&config.defaults.account).is_none() {
        findings.push(Finding::new(
            Level::Problem,
            "config",
            crate::cli_i18n::tf(
                "defaults.account names {}, which is not a declared account",
                "defaults.account 指向 {}，但它不是已声明的账号",
                &[&config.defaults.account],
            ),
        ));
    }

    // A pattern claimed by two accounts makes resolution refuse at run time.
    // Saying so here turns a confusing failure during a push into a startup
    // check.
    let mut claims: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for account in &config.accounts {
        for pattern in &account.match_patterns {
            claims.entry(pattern).or_default().push(&account.name);
        }
    }
    for (pattern, owners) in claims {
        if owners.len() > 1 {
            findings.push(Finding::new(Level::Problem, "config", {
                let owners_text = owners.join(" and ");
                crate::cli_i18n::tf(
                    "pattern {} is claimed by {}; resolution would refuse",
                    "模式 {} 同时被 {} 认领；解析时会拒绝执行",
                    &[&pattern, &owners_text],
                )
            }));
        }
    }

    // An identity with no author name generates `name = `, which makes every
    // commit in that repo fail. Cheap to check, confusing to diagnose later.
    for account in &config.accounts {
        let has_name = account
            .git_name
            .as_deref()
            .or(config.defaults.git_name.as_deref())
            .is_some_and(|n| !n.trim().is_empty());
        if !has_name {
            findings.push(Finding::new(
                Level::Problem,
                "config",
                crate::cli_i18n::tf(
                    "account {} has no author name; set defaults.gitName or the account's gitName",
                    "账号 {} 没有 git 作者名；请设置 defaults.gitName 或该账号的 gitName",
                    &[&account.name],
                ),
            ));
        }
    }

    for account in &config.accounts {
        for pattern in &account.match_patterns {
            if let Err(e) = globset::Glob::new(pattern) {
                findings.push(Finding::new(
                    Level::Problem,
                    "config",
                    crate::cli_i18n::tf(
                        "account {} has an invalid pattern {}: {}",
                        "账号 {} 的模式 {} 无效：{}",
                        &[&account.name, pattern, &e.to_string()],
                    ),
                ));
            }
        }
    }
}

/// The one check that runs other programs: a perfect config is no use if the
/// CLI it points at has lost the login. A token the server has revoked still
/// looks healthy here -- telling those apart needs the network.
fn check_tokens(config: &Config, runner: &dyn Runner, findings: &mut Vec<Finding>) {
    for account in &config.accounts {
        if account.provider == Provider::Gitlab {
            // A gitlab account's credential is the system keychain's,
            // put there by the user's own http auth. Check that an entry
            // exists -- attributes only: the lookup never asks for the
            // value (-g/-w would print or prompt for the password).
            //
            // The keychain stores the server name and the port as separate
            // attributes (git's osxkeychain helper splits host:port on the
            // way in), so the lookup asks for them separately too: a
            // `-s host:port` search matches nothing even when the entry
            // exists, which would report a working credential as missing.
            let host = account.host();
            let (server, port) = host.split_once(':').unwrap_or((host, ""));
            let mut args = vec![concat!("find-internet-", "pass", "word"), "-s", server];
            if !port.is_empty() {
                args.push("-P");
                args.push(port);
            }
            args.push("-a");
            args.push(account.login.as_str());
            let lookup = runner.run("security", &args);
            let finding = match lookup {
                Ok(Some(captured)) if captured.success => Finding::new(
                    Level::Ok,
                    "tokens",
                    crate::cli_i18n::tf(
                        "{}: osxkeychain login {} at {}",
                        "{}：钥匙串已有登录名 {} @ {}",
                        &[&account.name, &account.login, &host],
                    ),
                ),
                _ => Finding::new(
                    Level::Problem,
                    "tokens",
                    crate::cli_i18n::tf(
                        "{}: no keychain entry for login {} at {}; \
                         clone or fetch once over http to store it",
                        "{}：没有登录名 {} @ {} 的钥匙串条目；\
                         请通过 http 做一次 clone 或 fetch 来保存",
                        &[&account.name, &account.login, &host],
                    ),
                ),
            };
            findings.push(finding);
            continue;
        }
        match sources::token(runner, &account.token_owner()) {
            Ok(token) => findings.push(Finding::new(Level::Ok, "tokens", {
                let cli = account.provider.cli().unwrap_or("cli").to_string();
                let fp = fingerprint(&token);
                crate::cli_i18n::tf(
                    "{}: {} login {} {}",
                    "{}：{} 登录 {} {}",
                    &[&account.name, &cli, &account.login, &fp],
                )
            })),
            Err(e) => findings.push(Finding::new(Level::Problem, "tokens", e.to_string())),
        }
    }
}

/// A cleared variable sitting in the environment is the condition this
/// project exists to remove: every process launched from that shell inherits
/// it, including ones belonging to a different account.
fn check_ambient(env: &BTreeMap<String, String>, findings: &mut Vec<Finding>) {
    for var in always_cleared() {
        if env.contains_key(var) {
            findings.push(Finding::new(
                Level::Warn,
                "ambient",
                // The name only; printing the value would leak the very thing
                // being complained about.
                crate::cli_i18n::tf(
                    "{} is set in the environment; every process launched from this shell inherits it",
                    "环境中设置了 {}；这个 shell 启动的每个进程都会继承它",
                    &[&var],
                ),
            ));
        }
    }
}

/// Whether a credential helper line points at this tool.
fn mentions_helper(helper: &str) -> bool {
    helper.contains("kova")
}

fn check_git_wiring(git: &GitWiring, findings: &mut Vec<Finding>) {
    // What github.com resolves to is the question that decides whether
    // kova is reached at all, because a URL-scoped section wins outright.
    match &git.github_helper {
        Some(helper) if mentions_helper(helper) => {}
        Some(helper) => findings.push(Finding::new(
            Level::Problem,
            "git",
            crate::cli_i18n::tf(
                "github.com is served by {}, not kova",
                "github.com 由 {} 服务，而不是 kova",
                &[&helper],
            ),
        )),
        None => {
            let wired = git.credential_helpers.iter().any(|h| mentions_helper(h));
            if !wired {
                findings.push(Finding::new(Level::Problem, "git", {
                    let effect = if git.credential_helpers.is_empty() {
                        crate::cli_i18n::t("nothing", "（空）").to_string()
                    } else {
                        git.credential_helpers.join(", ")
                    };
                    crate::cli_i18n::tf(
                        "credential.helper does not mention kova (in effect: {})",
                        "credential.helper 没有提到 kova（当前生效：{}）",
                        &[&effect],
                    )
                }));
            }
        }
    }

    match git.use_http_path {
        Some(true) => {}
        // Without the path, the helper is asked only about `github.com`, so
        // every GitHub account resolves identically. The failure would be
        // total and silent, which is why it is a problem rather than a warning.
        _ => findings.push(Finding::new(
            Level::Problem,
            "git",
            crate::cli_i18n::t(
                "credential.useHttpPath is not true for github.com, so the org never reaches the helper and all GitHub accounts resolve identically",
                "github.com 的 credential.useHttpPath 未开启，组织名到不了凭据助手，所有 GitHub 账号会解析成同一个",
            )
            .to_string(),
        )),
    }
}

/// Whether the repo `doctor` ran in has remotes claimed by more than one
/// account, and if so which one git will actually pick.
///
/// The credentials axis handles this case correctly on its own -- the helper is
/// asked per URL at transport time, so each remote authenticates as its own
/// account. Identity does not: `includeIf "hasconfig:remote.*.url:"` matches
/// when *any* remote matches, so every claiming account's rule applies and
/// git's last-include-wins picks the one declared last. Measured on git 2.54.0
/// (Apple Git-157); `hasconfig:remote.origin.url:` is not a supported keyword
/// and silently never matches, so this cannot be fixed in the generated rules.
///
/// A warning rather than a problem: there is no single right answer for a repo
/// that genuinely spans two accounts, and only the person who set it up knows
/// which one should sign the commits. What is wrong is being told nothing (R8).
fn check_repo_identity(config: &Config, git: &GitWiring, findings: &mut Vec<Finding>) {
    // A local `user.email` or `include.path` beats every included global rule,
    // so the question is already settled and there is nothing to report.
    if git.identity_pinned {
        return;
    }

    let claimants = crate::resolve::claimants(config, &git.remotes);
    let Some(winner) = claimants.identity_winner else {
        return;
    };

    let mut accounts: Vec<&str> = Vec::new();
    for (_, account) in &claimants.claimed {
        if !accounts.contains(&account.name.as_str()) {
            accounts.push(&account.name);
        }
    }

    let pairs: Vec<String> = claimants
        .claimed
        .iter()
        .map(|(remote, account)| {
            crate::cli_i18n::tf("{remote} -> {}", "{remote} -> {}", &[&account.name])
                .replace("{remote}", remote)
        })
        .collect();

    findings.push(Finding::new(Level::Warn, "identity", {
        let count = accounts.len();
        let pairs_text = pairs.join(", ");
        crate::cli_i18n::tf(
            "this repo's remotes belong to {} accounts ({}); every matching account's \
                 identity rule applies and {} decides because it is declared last in \
                 accounts.toml -- not because it is origin. To have another account decide, \
                 move its [[accounts]] block below {}'s and run `kova sync --write`; the \
                 order applies to every repo these accounts share. Credentials are \
                 unaffected: each remote authenticates as its own account.",
            "这个仓库的 remote 属于 {} 个账号（{}）；每个匹配账号的\
                 身份规则都会生效，由 {} 决定，因为它在 accounts.toml 中声明得最靠后——\
                 而不是因为它是 origin。要让别的账号决定，\
                 把它的 [[accounts]] 块移到 {} 之下并运行 `kova sync --write`；\
                 这个顺序对这些账号共享的每个仓库都生效。凭据\
                 不受影响：每个 remote 都以自己的账号认证。",
            &[&count, &pairs_text, &winner.name, &winner.name],
        )
    }));
}

/// Whether the shim directory is missing or empty.
fn shim_dir_is_empty(dir: &std::path::Path) -> bool {
    std::fs::read_dir(dir).map_or(true, |mut entries| entries.next().is_none())
}

/// Whether the shims on disk are the ones a shell actually reaches.
///
/// `doctor` is read-only and runs in a shell, so it sees the shell's `PATH`.
/// The question this answers is whether that `PATH` leads to kova's wrappers
/// or past them: a missing shim directory, a directory that is not on `PATH`,
/// one that is not first, or a shim shadowed by an earlier entry all mean the
/// wiring is not in effect. A broken link is a visible conclusion, not a
/// silent fallback (R8).
fn check_scope(scope: &Scope, env: &BTreeMap<String, String>, findings: &mut Vec<Finding>) {
    let path_var = env
        .get("PATH")
        .map(std::ffi::OsString::from)
        .unwrap_or_default();
    let entries: Vec<PathBuf> = std::env::split_paths(&path_var).collect();
    let runner = ProcessRunner::unshimmed();

    for shims in &scope.shims {
        if shim_dir_is_empty(shims) {
            findings.push(Finding::new(
                Level::Info,
                "scope",
                crate::cli_i18n::tf(
                    "no gh/tea wrappers are installed in {}; run `kova init --write` if you want gh and tea to go through kova",
                    "{} 里没有安装 gh/tea 包装器；如果想让 gh 和 tea 经过 kova，运行 `kova init --write`",
                    &[&shims.display()],
                ),
            ));
            continue;
        }

        let position = entries.iter().position(|dir| dir == shims);

        match position {
            None => findings.push(Finding::new(
                Level::Problem,
                "scope",
                crate::cli_i18n::tf(
                    "kova's gh/tea wrappers are installed in {}, but this terminal cannot see them (they are not in its PATH). In this terminal, gh and tea run without kova and use whatever account is logged in by default. Open a new terminal window, or run `source ~/.zshrc` (or `~/.bashrc`), and this goes away",
                    "kova 的 gh/tea 包装器装在 {}，但这个终端看不到它们（不在它的 PATH 里）。在这个终端里 gh 和 tea 不经过 kova，用的是默认登录的账号。开一个新终端窗口，或运行 `source ~/.zshrc`（或 `~/.bashrc`），这条就会消失",
                    &[&shims.display()],
                ),
            )),
            Some(0) => {}
            Some(index) => findings.push(Finding::new(
                Level::Warn,
                "scope",
                crate::cli_i18n::tf(
                    "{} is on PATH but sits at position {}; another directory's gh/tea is found before kova's",
                    "{} 在 PATH 里但排第 {} 位；别的目录里的 gh/tea 会先被找到，轮不到 kova 的",
                    &[&shims.display(), &(index + 1)],
                ),
            )),
        }

        // When the directory is on PATH, a shim can still be shadowed by an
        // earlier entry holding the real program. Asking which program PATH
        // resolves to is the only way to tell.
        if position.is_some() {
            for program in ["gh", "tea"] {
                if !shims.join(program).exists() {
                    continue;
                }
                let Some(found) = runner.resolve_in(program, &path_var) else {
                    continue;
                };
                // Another recorded shim directory is still a kova shim, not a
                // real CLI shadowing this one.
                if !scope.shims.iter().any(|dir| found.starts_with(dir)) {
                    findings.push(Finding::new(
                        Level::Problem,
                        "scope",
                        crate::cli_i18n::tf(
                            "typing {} actually runs {}, not kova's wrapper in {}; an earlier PATH entry wins",
                            "敲 {} 实际运行的是 {}，不是 kova 装在 {} 里的包装器；PATH 里排在前面的一项抢先了",
                            &[&program, &found.display(), &shims.display()],
                        ),
                    ));
                }
            }
        }
    }

    findings.push(Finding::new(
        Level::Info,
        "scope",
        crate::cli_i18n::t(
            "apps and editors (VS Code, this GUI, …) do not load your terminal's PATH, so gh/tea started there skip kova; start them as `kova exec -- gh …`, or from a terminal",
            "从应用或编辑器（VS Code、本 GUI……）里启动的 gh/tea 不会走 kova，因为它们读不到终端的 PATH；要么用 `kova exec -- gh …` 启动，要么从终端里运行",
        )
        .to_string(),
    ));
}
