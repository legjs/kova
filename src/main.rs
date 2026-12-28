// CLI entry point (shared by `kova` and the short `kv` alias).

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{self, ExitCode};
use std::sync::OnceLock;

use clap::{FromArgMatches, Parser, Subcommand};

use kova::config::Config;
use kova::credential::{respond, Request};
use kova::exec::{plan_cleared, plan_env};
use kova::publish::Transport;
use kova::repos::{self, Listed};
use kova::resolve::{resolve_repo, Reason};
use kova::sources::ProcessRunner;

const EXEC_EXAMPLES: &str = "\
Examples:
  Run a command as whichever account this repository resolves to:
    kova exec -- gh pr list

  Run it as a named account, where the directory says nothing -- a repository
  with no remote yet, or no repository at all:
    kova exec --account Work -- gh repo list example-corp

  See what would be injected, without running anything:
    kova exec --show -- gh pr list

  To create a new repository on the server, set origin and push, use
  `kova publish` instead; see `kova publish --help`.";

const EXEC_EXAMPLES_ZH: &str = "\
示例：
  以这个仓库解析到的账号运行命令：
    kova exec -- gh pr list

  指定账号运行（目录还没有 remote，或根本不在仓库里时）：
    kova exec --account Work -- gh repo list example-corp

  查看将会注入什么，而不运行任何命令：
    kova exec --show -- gh pr list

  要在服务器上创建仓库、设置 origin 并推送，请用
  `kova publish`；见 `kova publish --help`。";

const PUBLISH_EXAMPLES: &str = "\
Examples:
  See which account names --account accepts:
    kova accounts

  Publish the repository in this directory as a GitHub account, privately:
    kova publish --account Work

  As a Gitea/Forgejo account, into an organisation, publicly:
    kova publish --account SelfHosted --owner acme --public

  Inside a directory an account claims with `paths`, no flag is needed:
    cd ~/src/selfhosted/widget && kova publish

  If it stops because a commit has the wrong author, it prints the
  git-filter-repo command that fixes it; nothing has been created at that
  point. To publish those commits as they are instead:
    kova publish --account Work --keep-authors

  Publish a copy of a repository that already has origin to another account,
  as a second remote (the branch keeps tracking origin):
    kova publish --account SelfHosted --remote mirror";

const PUBLISH_EXAMPLES_ZH: &str = "\
示例：
  查看 --account 接受哪些账号名：
    kova accounts

  把当前目录的仓库发布到某个 GitHub 账号（默认私有）：
    kova publish --account Work

  作为 Gitea/Forgejo 账号发布到某个组织并公开：
    kova publish --account SelfHosted --owner acme --public

  在账号用 `paths` 认领的目录里，无需任何参数：
    cd ~/src/selfhosted/widget && kova publish

  如果因提交作者是别人而中止，会打印修复用的
  git-filter-repo 命令；此时还没有创建任何东西。要保持作者原样发布：
    kova publish --account Work --keep-authors

  把已有 origin 的仓库复制发布到另一个账号，作为第二个 remote
  （分支仍跟踪 origin）：
    kova publish --account SelfHosted --remote mirror";

#[derive(Parser)]
#[command(
    name = "kova",
    version = env!("KOVA_VERSION"),
    about = "Per-repository git identity and credentials"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

/// One subcommand `about` and its Chinese pair, for the bilingual help.
const SUBCOMMAND_ABOUT: &[(&str, &str)] = &[
    (
        "Speak the git credential helper protocol on stdin/stdout",
        "在 stdin/stdout 上应答 git 凭据助手协议",
    ),
    (
        "Run a command with exactly one account's credentials",
        "以某一个账号的凭据运行命令",
    ),
    (
        "Create this repository on the account's server, set `origin`, and push",
        "在账号的服务器上创建仓库、设置 `origin` 并推送",
    ),
    (
        "Set up everything on a machine that has never run kova",
        "在一台从未运行过 kova 的机器上完成全部设置",
    ),
    (
        "Report whether the wiring is coherent. Read-only; changes nothing",
        "检查接线是否一致。只读，不做任何修改",
    ),
    (
        "Say which account this repository resolves to, and why",
        "说明这个仓库解析到哪个账号，以及为什么",
    ),
    (
        "Check this repository's identity from a git hook",
        "在 git 钩子里检查本仓库的身份",
    ),
    (
        "Install the guard's git hooks in this repository",
        "在本仓库安装 guard 的 git 钩子",
    ),
    (
        "Take the guard's git hooks out of this repository",
        "从本仓库撤掉 guard 的 git 钩子",
    ),
    (
        "Say whether this repository is guarded",
        "说明本仓库是否装有 guard",
    ),
    ("Run the check a hook would run", "运行钩子会跑的那项检查"),
    (
        "List the accounts in accounts.toml -- the names `--account` takes",
        "列出 accounts.toml 中的账号 —— 即 `--account` 接受的名字",
    ),
    (
        "List the repositories each account can reach",
        "列出每个账号可访问的仓库",
    ),
    ("Work with accounts.toml", "管理 accounts.toml"),
    (
        "Undo what kova wrote into files it does not own",
        "撤销 kova 写进非自有文件的内容",
    ),
    (
        "Generate the git config that selects an identity per repository",
        "生成按仓库选择身份的 git 配置",
    ),
    (
        "Route provider MCP servers through `exec`",
        "让 provider 的 MCP 服务器经过 `exec` 启动",
    ),
    (
        "Manage wrapper scripts that route a CLI through `exec`",
        "管理让 CLI 经过 `exec` 的包装脚本",
    ),
    (
        "Open accounts.toml in the editor git uses, then check what was saved",
        "用 git 的编辑器打开 accounts.toml，保存后检查内容",
    ),
    (
        "Set the CLI's output language (en, zh-CN, zh-TW, or system)",
        "设置 CLI 的输出语言（en、zh-CN、zh-TW 或 system）",
    ),
];
/// One argument's help and its Chinese pair, for the bilingual help. The
/// arg is matched by its id within the subcommands that carry it.
const ARG_HELP: &[(&str, &str, &str)] = &[
    (
        "operation",
        "`get`, `store`, or `erase` -- supplied by git",
        "`get`、`store` 或 `erase` —— 由 git 传入",
    ),
    (
        "command",
        "The command to run, after `--`",
        "要运行的命令，写在 `--` 之后",
    ),
    (
        "show",
        "Print what would be injected, and run nothing",
        "打印将会注入什么，不运行任何命令",
    ),
    (
        "account",
        "Use this account instead of resolving one from the current repo. `kova accounts` lists the names",
        "直接使用这个账号，而不是从当前仓库解析。`kova accounts` 可列出账号名",
    ),
    (
        "quiet",
        "Print only the account name, and fail rather than answer when nothing identified it",
        "只打印账号名；无法确定账号时报错而不是给出答案",
    ),
    (
        "write",
        "Apply the changes instead of only reporting them",
        "直接应用修改，而不是只报告",
    ),
    (
        "check",
        "Report servers still launching unwrapped; exits 1 if any. Never writes",
        "报告仍在未经包装启动的服务器；有任何一项时退出 1。只读，不写入",
    ),
    (
        "shim_dir",
        "Where to write the `gh`/`tea` wrappers",
        "`gh`/`tea` 包装脚本的写入位置",
    ),
    (
        "shims",
        "Which CLIs to wrap. Names not found on PATH are skipped",
        "要包装的 CLI。PATH 上找不到的名字会被跳过",
    ),
    (
        "discover",
        "Read the repositories under these roots and print a proposed accounts.toml to stdout. Writes nothing, and does no setup",
        "读取这些根目录下的仓库，把建议的 accounts.toml 打印到 stdout。不写任何文件，也不做设置",
    ),
    (
        "discover_depth",
        "How many directories below each root to descend when discovering",
        "发现时每个根目录向下最多递归几层",
    ),
    (
        "json",
        "Print the repositories as JSON, for a script to read",
        "以 JSON 打印仓库列表，供脚本读取",
    ),
    (
        "local",
        "Say which of them are already on this machine",
        "标出其中哪些已经在本机",
    ),
    (
        "name",
        "The repository's name on the server. Defaults to this directory's",
        "仓库在服务器上的名字。默认取当前目录名",
    ),
    (
        "owner",
        "Create it in this organisation instead of under your login",
        "创建到这个组织下，而不是你的账号下",
    ),
    (
        "public",
        "Make it public. Private unless given",
        "设为公开。不给此参数则默认私有",
    ),
    (
        "ssh",
        "Set `origin` to the ssh URL. The default when the account has an sshKey",
        "把 `origin` 设为 ssh URL。账号有 sshKey 时这是默认值",
    ),
    (
        "https",
        "Set `origin` to the https URL. The default otherwise",
        "把 `origin` 设为 https URL。其他情况下这是默认值",
    ),
    (
        "remote",
        "Add the new repository as this remote instead of `origin`. With a remote already present this publishes a copy of that history: --account is required, the author check is skipped, the branch keeps its upstream, and https is the default",
        "作为这个 remote 名而不是 `origin`。若已有 remote，则发布该历史的一份副本：必须给 --account，跳过作者检查，分支保持其 upstream，默认 https",
    ),
    (
        "keep_authors",
        "Publish even if commits were authored by someone other than the account, leaving their authorship as it is",
        "即使提交的作者是别人也发布，保持作者信息原样",
    ),
    (
        "dir",
        "Directory to generate into",
        "生成到的目录",
    ),
    (
        "paths",
        "MCP config files to process. Defaults to `~/.claude.json` and `./.mcp.json`, whichever exist",
        "要处理的 MCP 配置文件。默认处理 `~/.claude.json` 与 `./.mcp.json` 中存在的文件",
    ),
    (
        "names",
        "CLI names to wrap, e.g. `gh tea`",
        "要包装的 CLI 名，例如 `gh tea`",
    ),
    (
        "value",
        "The language to print in from now on",
        "之后命令输出使用的语言",
    ),
    (
        "purge",
        "Also delete kova's own directory, accounts.toml included. Asks first; `--write` is required",
        "同时删除 kova 自己的目录（含 accounts.toml）。会先确认；必须配合 `--write`",
    ),
    (
        "hook",
        "Which hook is asking: `pre-commit` or `pre-push`",
        "哪个钩子在问：`pre-commit` 或 `pre-push`",
    ),
    (
        "pushed_to",
        "The remote being pushed to; git passes it to a `pre-push` hook as `$1`",
        "要推送到的 remote；git 会把 `pre-push` 钩子的 `$1` 传进来",
    ),
    (
        "all",
        "Install into every repository under the accounts' `paths` instead of this one, after showing the list and asking once",
        "装进账号 `paths` 下的每个仓库（不只本仓库）；先列出清单并确认一次",
    ),
];

/// The CLI with the current language's top-level and subcommand `about`.
/// Help output is rendered from this, so `--help` follows the language the
/// same way every other line of output does.
/// Patches one subcommand's argument help texts to the current language,
/// matching by argument id. `mut_arg` panics on a missing id, so each patch
/// applies only where the argument exists.
fn localize_arg_help(mut sub: clap::Command) -> clap::Command {
    /// The boolean flags in the CLI: their action is restated when the
    /// argument is touched, because clap's derive sets it and `mut_arg`
    /// hands the argument over as it was built -- restating keeps the
    /// flag a flag whatever the builder did internally.
    const BOOL_FLAGS: &[&str] = &[
        "quiet",
        "write",
        "public",
        "ssh",
        "https",
        "keep_authors",
        "json",
        "local",
        "purge",
        "all",
        "show",
        "check",
    ];
    for (id, en, zh) in ARG_HELP {
        if sub.get_arguments().any(|arg| arg.get_id() == id) {
            let id = *id;
            sub = sub.mut_arg(id, |arg| {
                let arg = arg.help(kova::cli_i18n::t(en, zh));
                if BOOL_FLAGS.contains(&id) {
                    arg.action(clap::ArgAction::SetTrue)
                } else {
                    arg
                }
            });
        }
    }
    sub
}

#[cfg(test)]
#[allow(dead_code)]
fn __noop() {}

fn localized_cli() -> clap::Command {
    use clap::CommandFactory;
    // The subcommand patches run on the unbuilt tree: `mut_arg` on a
    // built command replaces the argument wholesale, dropping the derive's
    // flag wiring -- `accounts --quiet` parsed as a help request when the
    // tree was built first. The root's implicit -h/-V only exist once the
    // command is built, and the root has no derive flags of its own, so
    // those two are patched after a `build()`.
    let command = Cli::command()
        .about(kova::cli_i18n::t(
            "Per-repository git identity and credentials",
            "按仓库选择 git 身份与凭据",
        ))
        .mut_subcommands(|mut sub| {
            if let Some(about) = sub.get_about().map(|text| text.to_string()) {
                if let Some((english, zh)) = SUBCOMMAND_ABOUT
                    .iter()
                    .find(|(english, _)| *english == about)
                {
                    sub = sub.about(kova::cli_i18n::t(english, zh));
                }
            }
            // The framework's own boilerplate: the help subcommand's about
            // and each subcommand's own -h help text, in the current
            // language.
            if sub.get_name() == "help" {
                sub = sub.about(kova::cli_i18n::t(
                    "Print this message or the help of the given subcommand(s)",
                    "打印本帮助或指定子命令的帮助",
                ));
            }
            // exec/publish carry long helps and example blocks in English
            // (derive constants); the Chinese pair is swapped in here.
            if sub.get_name() == "exec" {
                sub = sub
                    .long_about(kova::cli_i18n::t(
                        "Run a command with exactly one account's credentials.\n\
                         Variables managed by any account are cleared first, then the resolved account's are set, so nothing inherited from the shell survives.",
                        "以某一个账号的凭据运行命令。\n\
                         先清掉任何账号管理的变量，再设置解析到的账号的变量，shell 里继承来的任何东西都不会留下。",
                    ))
                    .after_long_help(kova::cli_i18n::t(EXEC_EXAMPLES, EXEC_EXAMPLES_ZH));
            }
            if sub.get_name() == "init" {
                sub = sub.long_about(kova::cli_i18n::t(
                    "Set up everything on a machine that has never run kova.\n\
                     Reports what it would do and stops, unless `--write` is given. Safe to re-run: every step is idempotent, so this is also how you apply a newly added account.",
                    "在一台从未运行过 kova 的机器上完成全部设置。\n\
                     默认只报告将要做什么然后停止，给了 `--write` 才会执行。可以安全地重复运行：每一步都是幂等的，所以新增账号后也可以再跑一次来应用。",
                ));
            }
            if sub.get_name() == "repos" {
                sub = sub.long_about(kova::cli_i18n::t(
                    "List the repositories each account can reach.\n\
                     Each account is asked with its own token, one process at a time, so nothing global is changed and no token outlives its own listing.",
                    "列出每个账号可访问的仓库。\n\
                     每个账号用自己的 token、每次一个进程去问，不改变任何全局状态，token 也不会活得比它那一次列举更长。",
                ));
            }
            if sub.get_name() == "sync" {
                sub = sub.long_about(kova::cli_i18n::t(
                    "Generate the git config that selects an identity per repository.\n\
                     Writes only into kova's own directory. Include it once from your main gitconfig; nothing hand-written is ever rewritten.",
                    "生成按仓库选择身份的 git 配置。\n\
                     只写进 kova 自己的目录。在你的主 gitconfig 里 include 一次即可；手写的任何内容都不会被改写。",
                ));
            }
            if sub.get_name() == "uninstall" {
                sub = sub.long_about(kova::cli_i18n::t(
                    "Undo what kova wrote into files it does not own.\n\
                     Reads the journal, prints what it would undo, and stops. `--write` applies it:\n\
                     the `[include]` block and the PATH line come out by marker, a rewrapped MCP\n\
                     server gets its own command back, and the shims are deleted. With no journal\n\
                     at all -- an install from before kova kept one -- the blocks are looked for in\n\
                     your gitconfig and shell rc file instead, and the output says so. Anything it\n\
                     cannot undo is named rather than skipped. kova's own directory is kept unless\n\
                     `--purge` is given.",
                    "撤销 kova 写进非自有文件的内容。\n\
                     读取记账，打印将要撤销什么然后停止。给了 `--write` 才执行：\n\
                     `[include]` 段与 PATH 行按 marker 删除，被改写的 MCP 服务器取回原来的\n\
                     command，包装脚本被删除。没有记账时（早于记账功能的安装），改为在你的\n\
                     gitconfig 与 shell rc 文件里查找这些段，并在输出里说明这一点。\n\
                     撤不掉的项目会被逐条点名，而不是静默跳过。\n\
                     默认保留 kova 自己的目录，给了 `--purge` 才删。",
                ));
            }
            if sub.get_name() == "guard" {
                // Two paragraphs, so `--help` renders the long about: patching
                // only `about` leaves that half in English.
                sub = sub.long_about(kova::cli_i18n::t(
                    "Check this repository's identity from a git hook.\n\
                     `install` writes the hooks, `remove` takes them out, `status` says which of\n\
                     them is in place, and `check` is what the hooks call: the answer is the exit\n\
                     code, and the message goes to stderr so it can never end up in a commit message.",
                    "在 git 钩子里检查本仓库的身份。\n\
                     `install` 写入钩子，`remove` 撤掉钩子，`status` 说明装着哪几个；\n\
                     `check` 是钩子自己调用的：答案就是退出码，\n\
                     消息写到 stderr，因此永远不会进入提交信息。",
                ));
                // This level is where `guard`'s own subcommands live. They are
                // patched here rather than in the loop below because `install`
                // is a name `guard` and `shim` share, and a loop that matches on
                // the name alone gives one of them the other's description.
                sub = sub.mut_subcommands(|mut subsub| {
                    if subsub.get_name() == "install" {
                        subsub = subsub.long_about(kova::cli_i18n::t(
                            "Install the guard's git hooks in this repository.\n\
                             Writes `pre-commit` and `pre-push` where git runs hooks, and chains a hook\n\
                             that was already there instead of replacing it. Refuses when this\n\
                             repository's identity is already another account's: that guard would block\n\
                             every commit, so nothing is installed and the fix is printed instead.\n\
                             With `--all`, the repositories under the accounts' `paths` are listed and\n\
                             one confirmation is asked before anything is written.",
                            "在本仓库安装 guard 的 git 钩子。\n\
                             把 `pre-commit` 与 `pre-push` 写到 git 实际读取钩子的位置；\n\
                             已经存在的钩子会被串联执行，而不是被替换掉。\n\
                             本仓库的身份已经属于另一个账号时拒绝安装：那样的 guard 会拦下每一次提交，\n\
                             所以什么都不装，只打印修复命令。\n\
                             给了 `--all` 时，先列出账号 `paths` 下的仓库，确认一次之后再写入。",
                        ));
                    }
                    if subsub.get_name() == "remove" {
                        subsub = subsub.long_about(kova::cli_i18n::t(
                            "Take the guard's git hooks out of this repository.\n\
                             A hook that was here before kova is put back byte for byte, and the journal\n\
                             rows that recorded the hooks are forgotten. Removing a guard that is not\n\
                             there says so and is not an error.",
                            "从本仓库撤掉 guard 的 git 钩子。\n\
                             kova 之前就存在的钩子会原样放回，记账中记录这两个钩子的行会被删掉。\n\
                             本仓库本来就没有 guard 时也会明说，而且不算失败。",
                        ));
                    }
                    if subsub.get_name() == "status" {
                        subsub = subsub.long_about(kova::cli_i18n::t(
                            "Say whether this repository is guarded.\n\
                             Names the state it found: installed, installed with a hook chained in front\n\
                             of it, not installed, or installed in the repository's own hooks directory\n\
                             while git runs hooks from elsewhere (`core.hooksPath`), which is a guard\n\
                             that never runs. Read-only.",
                            "说明本仓库是否装有 guard。\n\
                             会点名实际状态：已安装、已安装且串联了原有钩子、未安装，\n\
                             以及钩子写在仓库自己的 hooks 目录里、而 git 从别处读取钩子\n\
                             （`core.hooksPath`）—— 那种情况下 guard 永远不会运行。只读。",
                        ));
                    }
                    subsub
                });
            }
            if sub.get_name() == "shim" {
                // Patched here, where the parent is known: `install` is a name
                // `guard` carries too, and a loop that matches on the name
                // alone gives one of them the other's description.
                sub = sub.mut_subcommands(|mut subsub| {
                    if subsub.get_name() == "install" {
                        subsub = subsub
                            .about(kova::cli_i18n::t(
                                "Write a shim for each named CLI",
                                "为每个指定的 CLI 写一个包装脚本",
                            ))
                            .long_about(kova::cli_i18n::t(
                                "Write a shim for each named CLI.\n\
                                 The shim runs the CLI through `kova exec`, so the account is resolved per repository.",
                                "为每个指定的 CLI 写一个包装脚本。\n\
                                 包装脚本让 CLI 经过 `kova exec` 运行，因此按仓库解析账号。",
                            ));
                    }
                    subsub
                });
            }
            if sub.get_name() == "credential" {
                sub = sub.long_about(kova::cli_i18n::t(
                    "Speak the git credential helper protocol on stdin/stdout.\n\
                     Configure with:\n    git config --global credential.helper \"kova credential\"\n    git config --global credential.useHttpPath true",
                    "在 stdin/stdout 上应答 git 凭据助手协议。\n\
                     配置方法：\n    git config --global credential.helper \"kova credential\"\n    git config --global credential.useHttpPath true",
                ));
            }
            if sub.get_name() == "publish" {
                sub = sub
                    .long_about(kova::cli_i18n::t(
                        "Create this repository on the account's server, set `origin`, and push.",
                        "在账号的服务器上创建这个仓库、设置 `origin` 并推送。",
                    ))
                    .after_long_help(kova::cli_i18n::t(
                        PUBLISH_EXAMPLES,
                        PUBLISH_EXAMPLES_ZH,
                    ));
            }
            if sub.get_arguments().any(|arg| arg.get_id() == "help") {
                sub = sub.mut_arg("help", |arg| {
                    arg.help(kova::cli_i18n::t("Print help", "打印帮助"))
                        .long_help(kova::cli_i18n::t(
                            "Print help (see a summary with '-h')",
                            "打印帮助（摘要请用 '-h'）",
                        ))
                });
            }
            sub = localize_arg_help(sub);
            // And one level deeper: config's and shim's own subcommands.
            sub = sub.mut_subcommands(|mut subsub| {
                if let Some(about) = subsub.get_about().map(|text| text.to_string()) {
                    if let Some((english, zh)) = SUBCOMMAND_ABOUT
                        .iter()
                        .find(|(english, _)| *english == about)
                    {
                        subsub = subsub.about(kova::cli_i18n::t(english, zh));
                    }
                }
                if subsub.get_name() == "check" {
                    subsub = subsub.long_about(kova::cli_i18n::t(
                        "Run the check a hook would run.\n\
                         Exits 0 when the identity belongs to this repository's account, and 1 when it belongs to another one. A warning is printed and does not block.",
                        "运行钩子会跑的那项检查。\n\
                         身份属于本仓库的账号时退出 0，属于另一个账号时退出 1。\n\
                         警告会打印出来，但不阻止提交。",
                    ));
                }
                if subsub.get_name() == "edit" {
                    subsub = subsub.long_about(kova::cli_i18n::t(
                        "Open accounts.toml in the editor git uses, then check what was saved.\n\
                         The editor is git's: GIT_EDITOR, core.editor, VISUAL, EDITOR, then vi.\n\
                         Once it closes, the file is validated, and if the git rules generated\n\
                         from it are now out of date you are told to run `kova sync --write`.",
                        "用 git 的编辑器打开 accounts.toml，保存后检查内容。\n\
                         编辑器沿用 git 的选择顺序：GIT_EDITOR、core.editor、VISUAL、EDITOR，最后 vi。\n\
                         编辑器关闭后会校验该文件；如果由它生成的 git 规则已过期，\n\
                         会提示运行 `kova sync --write`。",
                    ));
                }
                if subsub.get_name() == "sync" {
                    subsub = subsub
                        .about(kova::cli_i18n::t(
                            "Rewrite MCP configs so provider servers launch through `exec`",
                            "改写 MCP 配置，让 provider 的服务器经过 `exec` 启动",
                        ))
                        .long_about(kova::cli_i18n::t(
                            "Rewrite MCP configs so provider servers launch through `exec`.\n\
                             With no path argument, `~/.claude.json` and `./.mcp.json` are processed\n\
                             when they exist. Prints what it would change and stops, unless\n\
                             `--write` is given: these files are usually committed, so an accidental\n\
                             rewrite is a diff someone has to review. With `--check`, reports which\n\
                             servers still launch unwrapped and exits 1 if there are any; it never\n\
                             writes.",
                            "改写 MCP 配置，让 provider 的服务器经过 `exec` 启动。\n\
                             不给路径参数时，处理存在的 `~/.claude.json` 与 `./.mcp.json`。\n\
                             默认只打印将要改什么然后停止，给了 `--write` 才执行：这些\n\
                             文件通常会被提交，误改就是需要人审的 diff。\n\
                             给了 `--check` 时，报告哪些服务器仍在未经包装启动，有任何一项\n\
                             就退出 1；它从不写入。",
                        ));
                }
                if subsub.get_name() == "help" {
                    subsub = subsub.about(kova::cli_i18n::t(
                        "Print this message or the help of the given subcommand(s)",
                        "打印本帮助或指定子命令的帮助",
                    ));
                }
                if subsub.get_arguments().any(|arg| arg.get_id() == "help") {
                    subsub = subsub.mut_arg("help", |arg| {
                        arg.help(kova::cli_i18n::t("Print help", "打印帮助"))
                            .long_help(kova::cli_i18n::t(
                                "Print help (see a summary with '-h')",
                                "打印帮助（摘要请用 '-h'）",
                            ))
                    });
                }
                subsub = localize_arg_help(subsub);
                subsub
            });
            sub
        });
    // The root's implicit -h/-V only exist once built; patch them, then
    // re-apply the subcommands' -h texts, which `build()` resets to the
    // framework defaults. Only the `help` argument is touched here --
    // patching value-carrying or flag arguments on a built tree breaks
    // their derive wiring, so those keep their pre-build (already
    // localized) state... which build() preserves for them.
    let mut command = command;
    command.build();
    command = command
        .mut_arg("help", |arg| {
            arg.help(kova::cli_i18n::t(
                "Print help (see more with '--help')",
                "打印帮助（更多请用 '--help'）",
            ))
        })
        .mut_arg("version", |arg| {
            arg.help(kova::cli_i18n::t("Print version", "打印版本号"))
        })
        .mut_subcommands(|mut sub| {
            if sub.get_name() == "help" {
                sub = sub.about(kova::cli_i18n::t(
                    "Print this message or the help of the given subcommand(s)",
                    "打印本帮助或指定子命令的帮助",
                ));
            }
            if sub.get_arguments().any(|arg| arg.get_id() == "help") {
                sub = sub.mut_arg("help", |arg| {
                    arg.help(kova::cli_i18n::t("Print help", "打印帮助"))
                        .long_help(kova::cli_i18n::t(
                            "Print help (see a summary with '-h')",
                            "打印帮助（摘要请用 '-h'）",
                        ))
                });
            }
            sub = sub.mut_subcommands(|mut subsub| {
                if subsub.get_name() == "help" {
                    subsub = subsub.about(kova::cli_i18n::t(
                        "Print this message or the help of the given subcommand(s)",
                        "打印本帮助或指定子命令的帮助",
                    ));
                }
                if subsub.get_arguments().any(|arg| arg.get_id() == "help") {
                    subsub = subsub.mut_arg("help", |arg| {
                        arg.help(kova::cli_i18n::t("Print help", "打印帮助"))
                            .long_help(kova::cli_i18n::t(
                                "Print help (see a summary with '-h')",
                                "打印帮助（摘要请用 '-h'）",
                            ))
                    });
                }
                subsub
            });
            sub
        });
    command
}

#[derive(Subcommand)]
enum Command {
    /// Speak the git credential helper protocol on stdin/stdout.
    ///
    /// Configure with:
    ///     git config --global credential.helper "kova credential"
    ///     git config --global credential.useHttpPath true
    Credential {
        /// `get`, `store`, or `erase` -- supplied by git.
        operation: String,
    },

    /// Run a command with exactly one account's credentials.
    ///
    /// Variables managed by any account are cleared first, then the resolved
    /// account's are set, so nothing inherited from the shell survives.
    #[command(after_long_help = EXEC_EXAMPLES)]
    Exec {
        /// Use this account instead of resolving one from the current repo.
        /// `kova accounts` lists the names.
        #[arg(long)]
        account: Option<String>,
        /// Print what would be injected, and run nothing
        #[arg(long)]
        show: bool,
        /// The command to run, after `--`.
        #[arg(trailing_var_arg = true, required = true)]
        command: Vec<String>,
    },

    /// Create this repository on the account's server, set `origin`, and push.
    ///
    /// For a repository with commits and no remote yet. The account is the one
    /// named with --account, or the one whose `paths` claims this directory;
    /// never the default. Refuses before creating anything if a commit was
    /// authored by anyone but that account, unless --keep-authors is given.
    #[command(after_long_help = PUBLISH_EXAMPLES)]
    Publish {
        /// The account to publish as. `kova accounts` lists the names.
        #[arg(long)]
        account: Option<String>,
        /// The repository's name on the server. Defaults to this directory's.
        #[arg(long)]
        name: Option<String>,
        /// Create it in this organisation instead of under your login.
        #[arg(long)]
        owner: Option<String>,
        /// Make it public. Private unless given.
        #[arg(long)]
        public: bool,
        /// Set `origin` to the ssh URL. The default when the account has an sshKey.
        #[arg(long, conflicts_with = "https")]
        ssh: bool,
        /// Set `origin` to the https URL. The default otherwise.
        #[arg(long)]
        https: bool,
        /// Add the new repository as this remote instead of `origin`. With a
        /// remote already present this publishes a copy of that history:
        /// --account is required, the author check is skipped, the branch
        /// keeps its upstream, and https is the default.
        #[arg(long, value_name = "NAME")]
        remote: Option<String>,
        /// Publish even if commits were authored by someone other than the
        /// account, leaving their authorship as it is.
        #[arg(long)]
        keep_authors: bool,
    },

    /// Set up everything on a machine that has never run kova.
    ///
    /// Reports what it would do and stops, unless `--write` is given. Safe to
    /// re-run: every step is idempotent, so this is also how you apply a newly
    /// added account.
    Init {
        /// Apply the changes instead of only reporting them.
        #[arg(long)]
        write: bool,
        /// Where to write the `gh`/`tea` wrappers.
        #[arg(long)]
        shim_dir: Option<PathBuf>,
        /// Which CLIs to wrap. Names not found on PATH are skipped.
        #[arg(long, value_delimiter = ',', default_value = "gh,tea")]
        shims: Vec<String>,
        /// Read the repositories under these roots and print a proposed
        /// accounts.toml to stdout. Writes nothing, and does no setup.
        #[arg(long, num_args = 1.., value_name = "ROOT")]
        discover: Vec<PathBuf>,
        /// How many directories below each root to descend when discovering.
        #[arg(long, default_value = "6", value_name = "N")]
        discover_depth: usize,
    },

    /// Report whether the wiring is coherent. Read-only; changes nothing.
    Doctor,

    /// Say which account this repository resolves to, and why.
    Whoami {
        /// Print only the account name, and fail rather than answer when
        /// nothing identified it.
        #[arg(long)]
        quiet: bool,
    },

    /// Check this repository's identity from a git hook.
    ///
    /// `install` writes the hooks, `remove` takes them out and `status` says
    /// which of them is in place. `check` is what those hooks call: the answer
    /// is the exit code, and the message goes to stderr so it can never end up
    /// in a commit message.
    Guard {
        #[command(subcommand)]
        action: GuardAction,
    },

    /// List the accounts in accounts.toml -- the names `--account` takes.
    Accounts {
        /// Print only the names, one per line.
        #[arg(long)]
        quiet: bool,
    },

    /// List the repositories each account can reach.
    ///
    /// Each account is asked with its own token, one process at a time, so
    /// nothing global is changed and no token outlives its own listing.
    Repos {
        /// List only this account's repositories. `kova accounts` lists the
        /// names.
        #[arg(long)]
        account: Option<String>,
        /// Print the repositories as JSON, for a script to read.
        #[arg(long)]
        json: bool,
        /// Say which of them are already on this machine.
        ///
        /// The accounts' `paths` are walked for repositories, and each one is
        /// matched to the listing by its remote URL.
        #[arg(long)]
        local: bool,
    },

    /// Work with accounts.toml.
    Config {
        #[command(subcommand)]
        action: ConfigAction,
    },

    /// Generate the git config that selects an identity per repository.
    ///
    /// Writes only into kova's own directory. Include it once from your
    /// main gitconfig; nothing hand-written is ever rewritten.
    Sync {
        /// Directory to generate into.
        #[arg(long)]
        dir: Option<PathBuf>,
        /// Apply the changes instead of only reporting them.
        #[arg(long)]
        write: bool,
    },

    /// Route provider MCP servers through `exec`.
    Mcp {
        #[command(subcommand)]
        action: McpAction,
    },

    /// Undo what kova wrote into files it does not own.
    ///
    /// Reads the journal, prints what it would undo, and stops. `--write`
    /// applies it: the `[include]` block and the PATH line come out by marker,
    /// a rewrapped MCP server is restored from the copy filed before the write,
    /// and shims are deleted. Anything it cannot undo is named rather than
    /// skipped. kova's own directory is kept unless `--purge` is given.
    Uninstall {
        /// Apply the changes instead of only reporting them.
        #[arg(long)]
        write: bool,
        /// Also delete kova's own directory, accounts.toml included. Asks
        /// first; `--write` is required.
        #[arg(long)]
        purge: bool,
    },

    /// Manage wrapper scripts that route a CLI through `exec`.
    Shim {
        #[command(subcommand)]
        action: ShimAction,
    },
}

#[derive(Subcommand)]
enum ConfigAction {
    /// Open accounts.toml in the editor git uses, then check what was saved.
    ///
    /// The editor is git's: GIT_EDITOR, core.editor, VISUAL, EDITOR, then vi.
    /// Once it closes, the file is validated, and if the git rules generated
    /// from it are now out of date you are told to run `kova sync --write`.
    Edit,

    /// Set the CLI's output language (en, zh-CN, zh-TW, or system).
    Lang {
        /// The language to print in from now on.
        value: String,
    },
}

#[derive(Subcommand)]
enum GuardAction {
    /// Install the guard's git hooks in this repository
    ///
    /// Refuses where the identity is already wrong: a hook that would refuse
    /// every commit is worse than none, and it would never be noticed as a
    /// mistake. Nothing is installed unless the identity check passes.
    Install {
        /// Install into every repository under the accounts' `paths` instead
        /// of this one, after showing the list and asking once.
        #[arg(long)]
        all: bool,
    },
    /// Take the guard's git hooks out of this repository
    ///
    /// A hook that was here before kova is put back byte for byte, and the
    /// rows recording the hooks are forgotten.
    Remove,
    /// Say whether this repository is guarded
    ///
    /// Read-only, and it names the state it found: installed, installed with a
    /// hook chained in front of it, absent, or installed where git does not
    /// look for hooks.
    Status,
    /// Run the check a hook would run
    ///
    /// Exits 0 when the identity belongs to this repository's account, and 1
    /// when it belongs to another one. A warning is printed and does not block.
    /// `pre-push` also takes the remote being pushed to, which is what git
    /// passes a `pre-push` hook as its first argument.
    Check {
        /// Which hook is asking: `pre-commit` or `pre-push`.
        #[arg(value_parser = ["pre-commit", "pre-push"])]
        hook: String,
        /// The remote being pushed to. git passes it to a `pre-push` hook as
        /// `$1`; `origin` is assumed when it is not given.
        #[arg(value_name = "REMOTE")]
        pushed_to: Option<String>,
    },
}

#[derive(Subcommand)]
enum McpAction {
    /// Rewrite `.mcp.json` so provider servers launch through `exec`.
    ///
    /// Prints what it would change and stops, unless `--write` is given: these
    /// files are usually committed, so an accidental rewrite is a diff someone
    /// has to review.
    Sync {
        /// MCP config files to process. Defaults to `~/.claude.json` and
        /// `./.mcp.json`, whichever exist.
        paths: Vec<PathBuf>,
        /// Apply the changes instead of only reporting them.
        #[arg(long)]
        write: bool,
        /// Report servers still launching unwrapped; exits 1 if any. Never
        /// writes.
        #[arg(long)]
        check: bool,
    },
}

#[derive(Subcommand)]
enum ShimAction {
    /// Write a shim for each named CLI.
    Install {
        /// Directory to write shims into. Put it early on PATH.
        #[arg(long)]
        dir: PathBuf,
        /// CLI names to wrap, e.g. `gh tea`.
        #[arg(required = true)]
        names: Vec<String>,
    },
}

fn main() -> ExitCode {
    kova::cli_i18n::init();
    let cli =
        Cli::from_arg_matches(&localized_cli().get_matches()).unwrap_or_else(|error| error.exit());

    match cli.command {
        Command::Credential { operation } => credential(&operation),
        Command::Doctor => match doctor_report() {
            Ok(code) => code,
            Err(message) => {
                eprintln!("kova: {message}");
                ExitCode::FAILURE
            }
        },
        Command::Init {
            write,
            shim_dir,
            shims,
            discover,
            discover_depth,
        } => {
            // Discovery is a different job from setup: it reads, prints and
            // stops. Running the setup steps as well would mean a command whose
            // output you are meant to pipe had also changed the machine.
            let result = if discover.is_empty() {
                init(write, shim_dir, &shims)
            } else {
                discover_config(&discover, discover_depth)
            };
            match result {
                Ok(code) => code,
                Err(message) => {
                    eprintln!("kova: {message}");
                    ExitCode::FAILURE
                }
            }
        }
        Command::Whoami { quiet } => match whoami(quiet) {
            Ok(code) => code,
            Err(message) => {
                eprintln!("kova: {message}");
                ExitCode::FAILURE
            }
        },
        Command::Guard { action } => match guard(action) {
            Ok(code) => code,
            Err(message) => {
                eprintln!("kova: {message}");
                ExitCode::FAILURE
            }
        },
        Command::Accounts { quiet } => match accounts(quiet) {
            Ok(()) => ExitCode::SUCCESS,
            Err(message) => {
                eprintln!("kova: {message}");
                ExitCode::FAILURE
            }
        },
        Command::Repos {
            account,
            json,
            local,
        } => match repos(account.as_deref(), json, local) {
            Ok(code) => code,
            Err(message) => {
                eprintln!("kova: {message}");
                ExitCode::FAILURE
            }
        },
        Command::Config {
            action: ConfigAction::Edit,
        } => match config_edit() {
            Ok(code) => code,
            Err(message) => {
                eprintln!("kova: {message}");
                ExitCode::FAILURE
            }
        },
        Command::Config {
            action: ConfigAction::Lang { value },
        } => match config_lang(&value) {
            Ok(code) => code,
            Err(message) => {
                eprintln!("kova: {message}");
                ExitCode::FAILURE
            }
        },
        Command::Sync { dir, write } => match sync_config(dir, write) {
            Ok(code) => code,
            Err(message) => {
                eprintln!("kova: {message}");
                ExitCode::FAILURE
            }
        },
        Command::Mcp { action } => match mcp(action) {
            Ok(code) => code,
            Err(message) => {
                eprintln!("kova: {message}");
                ExitCode::FAILURE
            }
        },
        Command::Shim { action } => match shim(action) {
            Ok(()) => ExitCode::SUCCESS,
            Err(message) => {
                eprintln!("kova: {message}");
                ExitCode::FAILURE
            }
        },
        Command::Uninstall { write, purge } => match uninstall(write, purge) {
            Ok(code) => code,
            Err(message) => {
                eprintln!("kova: {message}");
                ExitCode::FAILURE
            }
        },
        Command::Exec {
            account,
            show,
            command,
        } => match exec(account.as_deref(), &command, show) {
            Ok(code) => code,
            Err(message) => {
                eprintln!("kova: {message}");
                ExitCode::FAILURE
            }
        },
        Command::Publish {
            account,
            name,
            owner,
            public,
            ssh,
            https,
            remote,
            keep_authors,
        } => {
            let requested = match (ssh, https) {
                (true, _) => Some(Transport::Ssh),
                (_, true) => Some(Transport::Https),
                _ => None,
            };
            match publish(
                account.as_deref(),
                name.as_deref(),
                owner.as_deref(),
                public,
                requested,
                remote.as_deref(),
                keep_authors,
            ) {
                Ok(code) => code,
                Err(message) => {
                    eprintln!("kova: {message}");
                    ExitCode::FAILURE
                }
            }
        }
    }
}

/// `kova guard <action>`: the hook that keeps a commit from going out under the
/// wrong account, and the commands that put it there.
///
/// Every rule is the library's ([`kova::guard::verdict`],
/// [`kova::guard::ssh_verdict`], [`kova::guard::install`],
/// [`kova::guard::remove`] and [`kova::guard::status`]). What lives here is the
/// CLI's half of it: which repository, what to print, and the one decision the
/// library deliberately leaves open -- refusing to install a guard that would
/// block every commit.
fn guard(action: GuardAction) -> Result<ExitCode, String> {
    match action {
        GuardAction::Check { hook, pushed_to } => guard_check(&hook, pushed_to.as_deref()),
        GuardAction::Install { all } => guard_install(all),
        GuardAction::Remove => guard_remove(),
        GuardAction::Status => guard_status(),
    }
}

/// `kova guard check <hook> [remote]`: the question a hook asks, answered by
/// exit code.
///
/// A repository no account claims is not judged: the account would be the
/// declared default, chosen by luck, and refusing commits on that basis is the
/// friction that teaches people `--no-verify`. Being unmatched is a fact about
/// the config, and `kova doctor` is where it is reported.
///
/// `pre-push` asks a different question from `pre-commit`, and it needs the
/// remote being pushed to answer it: a work repository pushed to a personal fork
/// is legitimate, and `core.sshCommand` alone cannot tell the two apart (R8).
/// git passes that remote as the hook's first argument; without one -- a person
/// running this by hand -- `origin` is what `git push` would use.
fn guard_check(hook: &str, pushed_to: Option<&str>) -> Result<ExitCode, String> {
    let config = Config::load(&config_path()?).map_err(|error| error.to_string())?;
    let cwd = std::env::current_dir().map_err(|error| error.to_string())?;
    let resolved = resolve_repo(&config, &cwd).map_err(|error| error.to_string())?;
    if !resolved.reason.identifies_an_account() {
        return Ok(ExitCode::SUCCESS);
    }

    let account = resolved.account;
    let repo = cwd.display().to_string();
    let verdict = if hook == "pre-push" {
        let remote = pushed_to.unwrap_or("origin");
        let Some(url) = kova::git::remote_push_url(&cwd, remote) else {
            // Nothing to judge, and nothing to block: a push kova cannot see the
            // target of is not a push kova may refuse (R8 -- say it, do not
            // guess).
            eprintln!(
                "{}",
                kova::cli_i18n::tf(
                    "kova guard: this repository has no remote named {}, so there was nothing to \
                     check about the push",
                    "kova guard: 本仓库没有名为 {} 的 remote，因此没有可检查的推送目标",
                    &[&remote],
                )
            );
            return Ok(ExitCode::SUCCESS);
        };
        kova::guard::push_verdict(
            &config,
            account,
            remote,
            &url,
            kova::git::effective(&cwd, "core.sshCommand").as_deref(),
            &repo,
        )
    } else {
        kova::guard::verdict(
            account,
            &kova::guard::Identity {
                name: kova::git::effective(&cwd, "user.name"),
                email: kova::git::effective(&cwd, "user.email"),
                pinned: kova::git::identity_pinned(&cwd),
            },
            &config.accounts,
            &config.defaults,
            &repo,
        )
    };

    match verdict {
        kova::guard::Verdict::Ok => Ok(ExitCode::SUCCESS),
        // A warning is worth saying and not worth blocking: the identity
        // was inherited, not chosen by this repository.
        kova::guard::Verdict::Warn(message) => {
            eprintln!("{message}");
            Ok(ExitCode::SUCCESS)
        }
        kova::guard::Verdict::Refuse(message) => {
            eprintln!("{message}");
            Ok(ExitCode::FAILURE)
        }
    }
}

/// `kova guard install [--all]`.
///
/// The library installs unconditionally, which is why the refusal lives here:
/// where this repository's identity is already another account's, the hook
/// would refuse every commit. That is a guard nobody can use -- the first thing
/// it does is teach `--no-verify` -- so nothing is installed and the fix is
/// printed instead (R8).
fn guard_install(all: bool) -> Result<ExitCode, String> {
    // The repository is asked for first, because a hook is a property of a
    // repository and the config only decides whether the identity agrees:
    // outside one, the answer is about the directory the command was run in
    // rather than about an accounts.toml that may not exist yet. Inside one, a
    // config that cannot be read is the error -- the one a first run meets --
    // and it names the file it could not read.
    let root = if all { None } else { Some(repository_root()?) };

    let config = Config::load(&config_path()?).map_err(|error| error.to_string())?;
    // The hook runs whatever binary is put in it, and a hook inherits the
    // commit's `PATH` rather than a shell's: the absolute path of the running
    // binary is the only spelling that is still there when the hook runs.
    let kova = current_exe_path()?;
    let journal = config_dir()?;

    // `--all` installs into every repository the config's `paths` name, so no
    // single repository is its entry point.
    let Some(root) = root else {
        return install_all(&config, &kova, &journal);
    };

    match preflight(&config, &root)? {
        Preflight::Refused(message) => Err(kova::cli_i18n::tf(
            "not installing the guard: it would refuse every commit in {} right now, so nothing was \
             installed.\n{}",
            "不安装 guard：它现在会拦下 {} 的每一次提交，所以什么都没装。\n{}",
            &[&root.display(), &message],
        )),
        Preflight::Unclaimed(reason) => Err(kova::cli_i18n::tf(
            "not installing the guard: no account identifies {} ({}), so the hook would judge \
             nothing. Give the repository a `match` or `paths` entry in accounts.toml and re-run",
            "不安装 guard：没有账号能确定 {}（{}），钩子没有可判断的对象。\
             在 accounts.toml 里为它写一条 `match` 或 `paths`，然后重跑",
            &[&root.display(), &reason],
        )),
        Preflight::Ready { account, warnings } => {
            // Before the "installed" line: a guard that will print a warning
            // on every commit is news, even though the warning changes nothing
            // about whether the hook lands (R8).
            report_warnings(&root, &warnings);
            let installed = kova::guard::install(&root, &kova, &journal)?;
            report_installed(&root, account, &installed);
            Ok(ExitCode::SUCCESS)
        }
    }
}

/// `kova guard install --all`: every repository under the accounts' `paths`.
///
/// One confirmation, before anything is written, and the list shown before it
/// is the list of what will actually happen -- every repository is checked
/// first, so a repository whose identity is wrong is named as left alone rather
/// than discovered halfway through.
fn install_all(config: &Config, kova: &str, journal: &Path) -> Result<ExitCode, String> {
    let found = kova::local::scan(
        &kova::local::roots_for(config),
        &kova::local::Limits::default(),
        &kova::local::GitRemotes,
    );
    if found.is_empty() {
        return Err(kova::cli_i18n::t(
            "no repositories under the accounts' `paths`, so there is nothing to guard",
            "账号 `paths` 下没有仓库，没有可安装 guard 的对象",
        )
        .to_string());
    }

    let mut ready: Vec<(&std::path::Path, &str, Vec<String>)> = Vec::new();
    let mut refused = 0;
    let mut unclaimed = 0;
    for repo in &found {
        match preflight(config, &repo.path)? {
            Preflight::Ready { account, warnings } => ready.push((&repo.path, account, warnings)),
            Preflight::Unclaimed(reason) => {
                unclaimed += 1;
                eprintln!(
                    "kova: {}",
                    kova::cli_i18n::tf(
                        "skipping {}: no account identifies it ({}), so the guard would judge \
                         nothing",
                        "跳过 {}：没有账号能确定它（{}），钩子没有可判断的对象",
                        &[&repo.path.display(), &reason],
                    )
                );
            }
            Preflight::Refused(message) => {
                refused += 1;
                eprintln!(
                    "kova: {}",
                    kova::cli_i18n::tf(
                        "skipping {}: the guard would refuse every commit there right now, so \
                         nothing is installed.\n{}",
                        "跳过 {}：guard 现在会拦下那里的每一次提交，所以什么都没装。\n{}",
                        &[&repo.path.display(), &message],
                    )
                );
            }
        }
    }

    if ready.is_empty() {
        return Err(kova::cli_i18n::tf(
            "nothing was installed: none of the {} {} found would accept the guard",
            "什么都没装：找到的 {} {}里没有一个接受 guard",
            &[&found.len(), &repositories(found.len())],
        ));
    }

    println!(
        "{}",
        kova::cli_i18n::tf(
            "the guard will be installed in {} {}:",
            "将在 {} {}安装 guard：",
            &[&ready.len(), &repositories(ready.len())],
        )
    );
    for (path, account, _) in &ready {
        println!("  {:<48} {account}", path.display());
    }
    let question = kova::cli_i18n::tf(
        "install the guard in {} {}? [y/N] ",
        "在 {} {}安装 guard？[y/N] ",
        &[&ready.len(), &repositories(ready.len())],
    );
    if !confirm(&question)? {
        println!(
            "{}",
            kova::cli_i18n::t("nothing was written", "什么都没有写",)
        );
        return Ok(ExitCode::SUCCESS);
    }

    let mut installed = 0;
    let mut failed = 0;
    for (path, account, warnings) in ready {
        match kova::guard::install(path, kova, journal) {
            Ok(done) => {
                installed += 1;
                report_warnings(path, &warnings);
                report_installed(path, account, &done);
            }
            // One repository that cannot take the hook does not undo the ones
            // that did, and the exit code says something was left unguarded.
            Err(error) => {
                failed += 1;
                eprintln!("kova: {error}");
            }
        }
    }

    // The denominator is what the scan found, not what survived the preflight:
    // "2 of 2" while three repositories were skipped leaves a person counting
    // repositories and finding no three.
    println!(
        "{}",
        kova::cli_i18n::tf(
            "installed the guard in {} of the {} {} found",
            "已在 {} 个安装 guard，共找到 {} {}",
            &[&installed, &found.len(), &repositories(found.len())],
        )
    );

    let left = failed + refused + unclaimed;
    if left > 0 {
        // The three reasons are counted apart: "3 of the 5 found are not
        // guarded" says nothing about which of them needs an accounts.toml, a
        // fixed identity, or a second run.
        let mut reasons: Vec<String> = Vec::new();
        if refused > 0 {
            reasons.push(kova::cli_i18n::tf(
                "{} refused the guard, because the identity there is another account's",
                "{} 个拒绝安装：那里的身份属于另一个账号",
                &[&refused],
            ));
        }
        if unclaimed > 0 {
            reasons.push(kova::cli_i18n::tf(
                "{} not claimed by any account",
                "{} 个没有账号认领",
                &[&unclaimed],
            ));
        }
        if failed > 0 {
            reasons.push(kova::cli_i18n::tf(
                "{} could not be written",
                "{} 个写入失败",
                &[&failed],
            ));
        }
        eprintln!(
            "kova: {}",
            kova::cli_i18n::tf(
                "the guard is not in {} of the {} {} found: {}",
                "{} 个没有装上 guard（共 {} {}）：{}",
                &[
                    &left,
                    &found.len(),
                    &repositories(found.len()),
                    &reasons.join(kova::cli_i18n::t(", ", "，")),
                ],
            )
        );
    }

    // A repository no account claims is named but is not a failure: there is
    // nothing there for the guard to judge, and `kova doctor` is where a missing
    // account is reported. A refusal and a failed write are failures, because
    // someone asked for a guard and did not get one.
    Ok(if failed + refused == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

/// `kova guard remove`.
///
/// Removing a guard that is not there is an answer rather than an error -- the
/// undo of something that is not installed is "it is not installed" -- but it is
/// said out loud, because a removal that prints nothing is indistinguishable
/// from one that found nothing to do for the wrong reason.
fn guard_remove() -> Result<ExitCode, String> {
    let journal = config_dir()?;
    let root = repository_root()?;
    let before = kova::guard::status(&root);
    let removed = kova::guard::remove(&root, &journal)?;

    match (&before, removed.restored) {
        (kova::guard::Guarded::Absent, false) => println!(
            "{}",
            kova::cli_i18n::tf(
                "nothing was removed: there is no guard of kova's in {}",
                "什么都没撤：{} 里没有 kova 的 guard",
                &[&root.display()],
            )
        ),
        // Nothing of kova's was installed, but a hook it had moved aside was
        // still there: putting it back is the undo of a removal that stopped
        // halfway, and "removed the guard" would claim a removal of a hook that
        // was never in place.
        (kova::guard::Guarded::Absent, true) => println!(
            "{}",
            kova::cli_i18n::tf(
                "nothing was removed: there was no guard of kova's in {}, only a hook it had moved \
                 aside, which is back where it was",
                "什么都没撤：{} 里本来就没有 kova 的 guard，只有一个被它移到旁边的钩子，已放回原处",
                &[&root.display()],
            )
        ),
        (_, restored) => {
            println!(
                "{}",
                kova::cli_i18n::tf(
                    "removed the guard from {}",
                    "已从 {} 撤掉 guard",
                    &[&root.display()],
                )
            );
            if restored {
                println!(
                    "{}",
                    kova::cli_i18n::t(
                        "the hook that was here before kova is back where it was, byte for byte",
                        "kova 之前就有的钩子已原样放回",
                    )
                );
            }
        }
    }

    if let kova::guard::Guarded::Bypassed(configured) = &before {
        println!(
            "{}",
            kova::cli_i18n::tf(
                "it had been installed where git does not look: this repository runs hooks from {} \
                 (core.hooksPath)",
                "它原先装在 git 不看的位置：本仓库的钩子来自 {}（core.hooksPath）",
                &[configured],
            )
        );
    }

    Ok(ExitCode::SUCCESS)
}

/// `kova guard status`: which of the four states this repository is in.
///
/// All four are reported, `Bypassed` included: a hook that is installed where
/// git does not look is the one state a person cannot see by looking at
/// `.git/hooks`, and calling it "installed" would be a guard reported as
/// working while it never runs (R8).
///
/// The exit code is 0 for every state, `Bypassed` included: this command
/// answers a question, and each answer is an answer. The state that needs
/// acting on is said in words rather than in an exit code a caller would have
/// to map back to them.
fn guard_status() -> Result<ExitCode, String> {
    let root = repository_root()?;
    match kova::guard::status(&root) {
        kova::guard::Guarded::Ours => guard_installed(&root),
        kova::guard::Guarded::OursChaining => {
            guard_installed(&root);
            println!(
                "{}",
                kova::cli_i18n::t(
                    "it runs the hook that was here before kova first, which is still beside it as \
                     <hook>.kova-original",
                    "它会先运行 kova 之前就有的那个钩子，后者仍以 <hook>.kova-original 放在旁边",
                )
            );
        }
        kova::guard::Guarded::Absent => println!(
            "{}",
            kova::cli_i18n::tf(
                "the guard is not installed in {}",
                "{} 没有安装 guard",
                &[&root.display()],
            )
        ),
        kova::guard::Guarded::Bypassed(configured) => {
            println!(
                "{}",
                kova::cli_i18n::tf(
                    "the guard is in {}, but git runs this repository's hooks from {} \
                     (core.hooksPath), so it never runs",
                    "guard 在 {} 里，但本仓库的钩子来自 {}（core.hooksPath），因此它永远不会运行",
                    &[&root.display(), &configured],
                )
            );
            println!(
                "{}",
                kova::cli_i18n::t(
                    "unset core.hooksPath and re-run `kova guard install` to put it where git looks, \
                     or move the check into that directory yourself; `kova guard remove` takes this \
                     one out",
                    "取消 core.hooksPath 再跑一次 `kova guard install`，把它放到 git 读取的位置；\
                     或者自己把这项检查搬进那个目录；`kova guard remove` 可以撤掉现在这个",
                )
            );
        }
    }
    Ok(ExitCode::SUCCESS)
}

/// The noun a count of repositories needs, so a batch of one does not read
/// "1 repositories" -- the closing line of `install --all` is the one a person
/// remembers.
fn repositories(n: usize) -> &'static str {
    kova::cli_i18n::t(if n == 1 { "repository" } else { "repositories" }, "个仓库")
}

/// What the hook will print on every commit without blocking the commit, said
/// while installing rather than left for the first commit: `guard check` prints
/// this same message, so an install that stayed quiet would be the one place a
/// person is not told what they just installed.
fn report_warnings(root: &Path, warnings: &[String]) {
    for message in warnings {
        println!(
            "{}",
            kova::cli_i18n::tf(
                "the guard in {} will print this on every commit until it is fixed:\n{}",
                "在修好之前，{} 上的 guard 会在每次提交时打印这句：\n{}",
                &[&root.display(), message],
            )
        );
    }
}

/// The half of `status` that two of the four states share.
fn guard_installed(root: &Path) {
    println!(
        "{}",
        kova::cli_i18n::tf(
            "the guard is installed in {}: pre-commit and pre-push",
            "{} 已安装 guard：pre-commit 与 pre-push",
            &[&root.display()],
        )
    );
}

/// What a read-only check of one repository says about installing the guard
/// there.
enum Preflight<'a> {
    /// The identity (and ssh key) are this account's: install.
    Ready {
        /// The account the repository resolves to, for the report.
        account: &'a str,
        /// What the hook will print on every commit without blocking it. A
        /// warning nobody was told about is a guard installed as if it were
        /// silent, while `guard check` says it out loud (R8).
        warnings: Vec<String>,
    },
    /// No account claims the repository, so the hook would judge nothing.
    Unclaimed(String),
    /// The identity is another account's: a hook would refuse every commit.
    Refused(String),
}

/// The account owning `repo`, and whether the guard could safely go in.
///
/// The same facts `check` reads, asked before anything is written: the
/// verdict's own message is the one printed, so the refusal a person sees when
/// installing is the one the hook would have printed on every commit.
fn preflight<'a>(config: &'a Config, repo: &Path) -> Result<Preflight<'a>, String> {
    let resolved = resolve_repo(config, repo).map_err(|error| error.to_string())?;
    if !resolved.reason.identifies_an_account() {
        return Ok(Preflight::Unclaimed(reason_text(resolved.reason)));
    }

    let account = resolved.account;
    let path = repo.display().to_string();
    let verdicts = [
        kova::guard::verdict(
            account,
            &kova::guard::Identity {
                name: kova::git::effective(repo, "user.name"),
                email: kova::git::effective(repo, "user.email"),
                pinned: kova::git::identity_pinned(repo),
            },
            &config.accounts,
            &config.defaults,
            &path,
        ),
        kova::guard::ssh_verdict(
            account,
            kova::git::effective(repo, "core.sshCommand").as_deref(),
            &path,
        ),
    ];
    let mut warnings = Vec::new();
    for verdict in verdicts {
        match verdict {
            kova::guard::Verdict::Refuse(message) => return Ok(Preflight::Refused(message)),
            kova::guard::Verdict::Warn(message) => warnings.push(message),
            kova::guard::Verdict::Ok => {}
        }
    }
    Ok(Preflight::Ready {
        account: &account.name,
        warnings,
    })
}

/// [`Reason::describe`] in the current language. The reasons that reach the
/// guard are the two that identify no account, but every variant is spelled
/// out: a new one must not fall through to a blank line (R8).
fn reason_text(reason: Reason) -> String {
    let (english, chinese) = match reason {
        Reason::UrlMatch => ("matched a remote URL", "匹配到 remote URL"),
        Reason::OriginUrl => ("matched the origin remote", "匹配到 origin"),
        Reason::PathFallback => ("matched a directory prefix", "匹配到目录前缀"),
        Reason::Unmatched => ("no account claims this remote", "没有账号认领这个 remote"),
        Reason::Default => ("the declared default account", "声明的默认账号"),
    };
    kova::cli_i18n::t(english, chinese).to_string()
}

/// What was installed, said in full: which repository, which account, whether
/// an earlier hook is now chained, and how to undo it.
fn report_installed(root: &Path, account: &str, installed: &kova::guard::Installed) {
    println!(
        "{}",
        kova::cli_i18n::tf(
            "installed the guard in {} (pre-commit and pre-push) for the {} account",
            "已在 {} 安装 guard（pre-commit 与 pre-push），对应 {} 账号",
            &[&root.display(), &account],
        )
    );
    if installed.chained {
        println!(
            "{}",
            kova::cli_i18n::t(
                "the hook that was already here runs first, and is still beside it as \
                 <hook>.kova-original",
                "之前就有的钩子会先运行，它仍以 <hook>.kova-original 放在旁边",
            )
        );
    }
    println!(
        "{}",
        kova::cli_i18n::t(
            "`kova guard remove` takes it out; a single commit can bypass it with --no-verify",
            "`kova guard remove` 可以撤掉它；单次提交可以用 --no-verify 绕过",
        )
    );
}

/// The repository the working directory is in, as git reports it.
///
/// git's own answer, asked rather than derived: a subdirectory then names the
/// repository it belongs to, a linked worktree names the main repository, and
/// "not a git repository" is git's sentence rather than kova's paraphrase of it.
fn repository_root() -> Result<PathBuf, String> {
    let cwd = std::env::current_dir().map_err(|error| error.to_string())?;
    let output = std::process::Command::new("git")
        .args(["rev-parse", "--show-toplevel"])
        .current_dir(&cwd)
        .output()
        .map_err(|error| kova::cli_i18n::tf("cannot run git: {}", "无法运行 git：{}", &[&error]))?;
    if !output.status.success() {
        let said = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if said.is_empty() {
            kova::cli_i18n::tf(
                "cannot use the guard here: git named no repository",
                "无法在这里使用 guard：git 没有给出仓库",
                &[],
            )
        } else {
            kova::cli_i18n::tf(
                "cannot use the guard here: {}",
                "无法在这里使用 guard：{}",
                &[&said],
            )
        });
    }
    let root = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if root.is_empty() {
        return Err(kova::cli_i18n::t(
            "cannot use the guard here: git named no repository",
            "无法在这里使用 guard：git 没有给出仓库",
        )
        .to_string());
    }
    Ok(PathBuf::from(root))
}

fn doctor_report() -> Result<ExitCode, String> {
    let config = Config::load(&config_path()?).map_err(|e| e.to_string())?;

    let ambient: std::collections::BTreeMap<String, String> = unicode_env().collect();
    let cwd = std::env::current_dir().ok();
    let wiring = kova::doctor::GitWiring {
        credential_helpers: kova::git::credential_helpers(),
        github_helper: kova::git::credential_helper_for("https://github.com"),
        use_http_path: kova::git::use_http_path_for_github(),
        // Where doctor was run decides which repository it can say anything
        // about. Outside one, both of these read empty and the repo check has
        // nothing to report -- which is the honest answer, not a silent skip.
        remotes: cwd.as_deref().map(kova::git::remotes).unwrap_or_default(),
        identity_pinned: cwd.as_deref().is_some_and(kova::git::identity_pinned),
    };

    // The directory is taken from the config's own parent rather than assumed
    // to be `~/.config/kova`, so the environment overrides below keep
    // pointing everything at one place.
    let config_file = config_path()?;
    let store = kova::doctor::Store {
        dir: config_file
            .parent()
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(".")),
        config: config_file,
        owner: kova::doctor::current_uid(),
    };

    // The journal names every directory kova has recorded shims in, which is
    // what a `--shim-dir` install actually used. Fall back to the default only
    // when there is no such row at all.
    let journal = kova::installed::Journal::load(&store.dir);
    let mut shims = journal.shim_dirs();
    if shims.is_empty() {
        // A home that cannot be resolved is not a shim directory: an empty
        // path would be reported as one (R8).
        if let Ok(dir) = default_shim_dir() {
            shims.push(dir);
        }
    }
    let scope = kova::doctor::Scope { shims };
    let findings = kova::doctor::run(&config, &runner(), &ambient, &wiring, &store, &scope);

    for finding in &findings {
        let tag = match finding.level {
            kova::doctor::Level::Ok => kova::cli_i18n::t("ok  ", "正常 "),
            kova::doctor::Level::Warn => kova::cli_i18n::t("warn", "警告"),
            kova::doctor::Level::Problem => kova::cli_i18n::t("FAIL", "失败"),
            kova::doctor::Level::Info => kova::cli_i18n::t("info", "提示"),
        };
        let check = kova::cli_i18n::t(
            match finding.check.as_str() {
                "permissions" => "permissions",
                "tokens" => "tokens",
                "config" => "config",
                "ambient" => "ambient",
                "git" => "git",
                "identity" => "identity",
                "leftovers" => "leftovers",
                "scope" => "scope",
                _ => "doctor",
            },
            match finding.check.as_str() {
                "permissions" => "权限",
                "tokens" => "凭据",
                "config" => "配置",
                "ambient" => "环境",
                "git" => "git 接线",
                "identity" => "身份",
                "leftovers" => "遗留文件",
                "scope" => "作用域",
                _ => "检查",
            },
        );
        println!("{tag} [{check}] {}", finding.message);
    }

    if kova::doctor::has_problems(&findings) {
        println!();
        println!(
            "{}",
            kova::cli_i18n::t(
                "doctor found problems; nothing was changed",
                "doctor 发现问题；未做任何修改",
            )
        );
        return Ok(ExitCode::FAILURE);
    }
    Ok(ExitCode::SUCCESS)
}

/// Everything the manual install did, in one idempotent command.
///
/// The order matters and is the order of the guide: kova's directory must
/// exist before the config can go in it, the config must be right before
/// rules are generated from it, and the rules must exist before anything is
/// told to include them.
///
/// It stops at the one step it cannot do for you. `accounts.toml` needs *your*
/// accounts, and generating rules from a template of placeholders would produce
/// a machine that looks configured and resolves everything to a fictional
/// account -- working-but-wrong, which is the failure mode this project exists
/// to prevent (R8).
fn init(write: bool, shim_dir: Option<PathBuf>, shims: &[String]) -> Result<ExitCode, String> {
    let store = store_dir()?.clone();
    let config_path = config_path()?;
    let config_dir = config_dir()?;
    let git_dir = path_from_env("KOVA_GIT_DIR", "git")?;
    let shim_dir = match shim_dir {
        Some(dir) => dir,
        None => default_shim_dir()?,
    };

    // --- 1. kova's own directory -------------------------------------------
    if store.exists() {
        match kova::init::ensure_owner_only(&store, write)
            .map_err(|e| format!("cannot check {}: {e}", store.display()))?
        {
            kova::init::Mode::AlreadyOwnerOnly | kova::init::Mode::NotApplicable => {
                step("ok", format!("{}", store.display()))
            }
            kova::init::Mode::Tightened => step(
                "tightened",
                format!("{} to 0700 (was group- or world-readable)", store.display()),
            ),
            kova::init::Mode::WouldTighten => {
                step("would fix", format!("{} is not 0700", store.display()))
            }
        }
    } else if write {
        kova::installed::ensure_owner_only_dir(&store)?;
        step("created", format!("{} (owner-only)", store.display()));
    } else {
        step("would create", format!("{}", store.display()));
    }

    // --- 2. the config, which is where this stops ---------------------------
    if !config_path.exists() {
        if !write {
            step(
                "would create",
                format!("{} from the template", config_path.display()),
            );
            println!();
            println!("nothing was written; re-run with --write to apply");
            guard_hint();
            return Ok(ExitCode::SUCCESS);
        }

        kova::installed::write_owner_only(&config_path, kova::init::TEMPLATE)?;
        step("created", format!("{}", config_path.display()));
        println!();
        println!("Now the part only you can do:");
        println!();
        println!("  1. edit {}", config_path.display());
        println!("     replace the example accounts with yours");
        println!("  2. log gh (or tea) in as each account's `login`");
        println!("  3. kova init --write                  re-run to finish");
        println!();
        println!("Stopping here on purpose: generating rules from the template");
        println!("would give you a machine that looks configured and resolves");
        println!("every repository to an account that does not exist.");
        return Ok(ExitCode::FAILURE);
    }
    step("ok", format!("{}", config_path.display()));

    let config = Config::load(&config_path).map_err(|e| e.to_string())?;

    // --- 3. the generated rules ---------------------------------------------
    let kova_path = current_exe_path()?;
    let plan = kova::sync::plan(&config, &git_dir, &kova_path);
    if write {
        let changed = kova::sync::apply(&plan).map_err(|e| e.to_string())?;
        if changed.is_empty() {
            step("ok", format!("rules in {}", git_dir.display()));
        } else {
            for path in &changed {
                step("wrote", format!("{}", path.display()));
            }
        }
    } else {
        step(
            "would write",
            format!("{} files in {}", plan.files.len(), git_dir.display()),
        );
    }

    // --- 4. the one line in your gitconfig ----------------------------------
    let includes = git_dir.join("includes.gitconfig");
    let snippet = kova::init::Snippet::gitconfig_include(&includes, &home_dir()?);
    let gitconfig = gitconfig_path()?;
    if kova::git::global_includes()
        .iter()
        .any(|included| same_file(included, &includes))
    {
        step(
            "ok",
            format!("{} ({})", gitconfig.display(), snippet.purpose),
        );
    } else {
        report_snippet(
            &config_dir,
            &gitconfig,
            &snippet,
            kova::installed::Kind::GitconfigInclude,
            write,
        )?;
    }

    // --- 5. the shims -------------------------------------------------------
    let path_var = std::env::var("PATH").unwrap_or_default();
    let mut installed_any = false;
    let at = kova::installed::now_rfc3339();
    let mut journal = kova::installed::Journal::load(&config_dir);
    for name in shims {
        if !write {
            // A dry run asks the same question without writing one: `install`
            // writes, and a dry run that changed the machine would also be a
            // dry run whose shim has no row -- a file kova put there and cannot
            // undo.
            let found = kova::shim::find_real_binary(
                name,
                &shim_dir,
                &path_var,
                kova::shim::ShimTarget::HOST,
            );
            if found.is_some() {
                installed_any = true;
                step("would wrap", format!("{name} -> {}", shim_dir.display()));
            } else {
                step("skipped", format!("{name} is not on PATH"));
            }
            continue;
        }

        match kova::shim::install(name, &shim_dir, &path_var) {
            Ok(installed) => {
                installed_any = true;
                // Recorded, because a file in a shared directory is kova's only
                // if something says so: `uninstall` deletes what the journal
                // names, and a shim it cannot name is a shim left behind.
                kova::installed::note_shim(
                    &config_dir,
                    &mut journal,
                    &installed.path,
                    Some(kova::shim::MARKER.to_string()),
                    &at,
                )?;
                let state = if installed.changed { "wrote" } else { "ok" };
                step(state, format!("{}", installed.path.display()));
            }
            // Not an error: wrapping a CLI you have not installed would create
            // a shim pointing at nothing, which fails later and further away.
            Err(kova::shim::ShimError::NotFound { .. }) => {
                step("skipped", format!("{name} is not on PATH"));
            }
            Err(e) => return Err(e.to_string()),
        }
    }

    // --- 6. the line that puts them ahead of the real ones ------------------
    let mut path_line_added = false;
    if installed_any {
        let snippet = kova::init::Snippet::path_export(&shim_dir, &home_dir()?);
        path_line_added = report_snippet(
            &config_dir,
            &shell_rc_path()?,
            &snippet,
            kova::installed::Kind::ShellPath,
            write,
        )?;
    }

    if !write {
        println!();
        println!("nothing was written; re-run with --write to apply");
        guard_hint();
        return Ok(ExitCode::SUCCESS);
    }

    // On the path people actually run, not only on the dry run: the guard is
    // deliberately not installed here, so this line is the only place it is ever
    // mentioned to someone who just finished setting the machine up.
    guard_hint();
    // Only when the PATH line was added by this run: a re-run in a shell
    // where the line is already in effect has nothing to tell the user, and
    // a hint that prints every time is one people learn to read past.
    if path_line_added {
        restart_hint();
    }
    println!();
    doctor_report()
}

/// Print one aligned step line. Every step says what happened, including
/// "nothing, it was already right" -- a silent step is indistinguishable from a
/// skipped one.
fn step(state: &str, detail: String) {
    println!("{state:<13} {detail}");
}

/// The one line `init`'s dry run ends with, pointing at the guard.
///
/// A suggestion, never an install: a hook is written per repository, and `init`
/// runs on a machine rather than in one. Installing one from here would be
/// writing into a repository the person has not chosen.
fn guard_hint() {
    println!();
    println!(
        "{}",
        kova::cli_i18n::t(
            "and in a repository: `kova guard install` puts this identity check into its git \
             hooks, so a commit made as the wrong account is refused instead of pushed",
            "另外，在仓库里：`kova guard install` 会把这项身份检查装进它的 git 钩子，\
             以错误账号提交时会被拦下，而不是推上去",
        )
    );
}

/// The line `init --write` ends with when it wrote a shim `PATH` export.
///
/// The shell that just ran `init` has not read the rc file, so the shims are
/// installed but not reachable there yet. Doctor's scope check reports the same
/// fact; this line says what to do about it (R8: a failure that names no remedy
/// is one people learn to read past).
fn restart_hint() {
    println!();
    // The file named is the one the line was written into -- a bash machine
    // gets `.bashrc`, not `.zshrc` -- and the pair is named when it cannot be
    // said: a remedy pointing at a file that may not exist is worse than none
    // (R8).
    let source = match shell_rc_path() {
        Ok(rc) => format!("`source {}`", rc.display()),
        Err(_) => kova::cli_i18n::t(
            "`source ~/.zshrc` or `source ~/.bashrc`",
            "`source ~/.zshrc` 或 `source ~/.bashrc`",
        )
        .to_string(),
    };
    println!(
        "{}",
        kova::cli_i18n::tf(
            "the shim PATH line only takes effect in a new shell: open one, or run {}, \
             before using gh or tea through kova",
            "shim 的 PATH 行只会在新 shell 中生效：请打开一个新 shell，或运行 {}，\
             然后再通过 kova 使用 gh 或 tea",
            &[&source],
        )
    );
}

/// Handle one of the two files kova does not own.
///
/// The dry run and the real run ask the same question first: `ensure` decides
/// "already there / would append / missing" without touching the file, so a
/// `--write` run cannot decide one thing and then do another. `ensure` cannot
/// write at all, which is the point: the two things a real run adds -- the copy
/// of the file as it was, and the journal row that makes the edit undoable --
/// live in exactly one place, [`kova::init::write_with_journal`].
///
/// `dir` is the config directory (the one that honours `KOVA_CONFIG`), and it
/// goes to [`kova::init::write_with_journal`] unchanged: a row filed anywhere
/// else is a row `uninstall` never reads.
///
/// A missing rc file is still reported rather than conjured, even on `--write`:
/// writing a `.zshrc` that a login shell may never read is the quiet wrongness
/// `init` exists to avoid, and the lines to paste are printed instead.
fn report_snippet(
    dir: &Path,
    path: &Path,
    snippet: &kova::init::Snippet,
    kind: kova::installed::Kind,
    write: bool,
) -> Result<bool, String> {
    use kova::init::Applied;

    let applied = kova::init::ensure(path, snippet)
        .map_err(|e| format!("cannot read {}: {e}", path.display()))?;

    match applied {
        Applied::AlreadyPresent => {
            step("ok", format!("{} ({})", path.display(), snippet.purpose));
            Ok(false)
        }
        Applied::WouldAppend if !write => {
            step(
                "would append",
                format!("{} ({})", path.display(), snippet.purpose),
            );
            Ok(false)
        }
        Applied::FileMissing => {
            step(
                "missing",
                format!("{} -- add this yourself:", path.display()),
            );
            for line in snippet.contents.lines().filter(|l| !l.trim().is_empty()) {
                println!("               {line}");
            }
            // Not added by this run: the lines above are the remedy, and the
            // new-shell hint would name an rc file the line is not in yet.
            Ok(false)
        }
        // The dry run's "would append" is the arm above; this is a real run
        // with a block that is not in the file yet.
        Applied::WouldAppend => {
            let wrote = kova::init::write_with_journal(
                dir,
                path,
                kind,
                &snippet.contents,
                &snippet.markers,
                &kova::installed::now_rfc3339(),
            )?;
            // The file can gain the block between the read above and the write,
            // so the report follows what was actually written, not what was
            // decided: "appended" over a file kova did not change is a report
            // of something that did not happen (R8).
            let state = if wrote.changed { "appended" } else { "ok" };
            step(state, format!("{} ({})", path.display(), snippet.purpose));
            Ok(wrote.changed)
        }
    }
}

fn current_exe_path() -> Result<String, String> {
    Ok(kova::paths::current_executable()
        .map_err(|e| format!("cannot find my own path: {e}"))?
        .to_string_lossy()
        .into_owned())
}

/// `$HOME/.gitconfig`. Not `git config --global --edit`'s idea of it: that can
/// be `$XDG_CONFIG_HOME/git/config`, and appending to the wrong one of the two
/// is a silent no-op.
fn gitconfig_path() -> Result<PathBuf, String> {
    let home = home_dir()?;
    let xdg = home.join(".config/git/config");
    if xdg.exists() {
        return Ok(xdg);
    }
    Ok(home.join(".gitconfig"))
}

/// Symlinked dotfiles are common, so the same file can be named two ways.
fn same_file(a: &Path, b: &Path) -> bool {
    a == b || matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

/// The rc file a shim `PATH` line belongs in.
///
/// `.zshrc` rather than `.zshenv` on purpose -- see `Snippet::path_export`.
fn shell_rc_path() -> Result<PathBuf, String> {
    let home = home_dir()?;
    let shell = std::env::var("SHELL").unwrap_or_default();
    Ok(if shell.ends_with("bash") {
        home.join(".bashrc")
    } else {
        home.join(".zshrc")
    })
}

fn default_shim_dir() -> Result<PathBuf, String> {
    Ok(home_dir()?.join(".local/share/kova/shims"))
}

fn home_dir() -> Result<PathBuf, String> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .ok_or_else(|| "neither HOME nor USERPROFILE is set".to_string())
}

fn sync_config(dir: Option<PathBuf>, write: bool) -> Result<ExitCode, String> {
    let config = Config::load(&config_path()?).map_err(|e| e.to_string())?;
    let dir = match dir {
        Some(dir) => dir,
        None => path_from_env("KOVA_GIT_DIR", "git")?,
    };

    let kova_path = current_exe_path()?;

    let plan = kova::sync::plan(&config, &dir, &kova_path);

    if !write {
        for file in &plan.files {
            let current = std::fs::read_to_string(&file.path).ok();
            let state = match current.as_deref() {
                Some(existing) if existing == file.contents => "unchanged",
                Some(_) => "would update",
                None => "would create",
            };
            println!("{state:<13} {}", file.path.display());
        }
        println!();
        println!("nothing was written; re-run with --write to apply");
        println!("then add this to your gitconfig, once:");
        println!("    [include]");
        println!(
            "        path = {}",
            dir.join("includes.gitconfig").display()
        );
        return Ok(ExitCode::SUCCESS);
    }

    let changed = kova::sync::apply(&plan).map_err(|e| e.to_string())?;
    if changed.is_empty() {
        println!("already up to date");
    } else {
        for path in &changed {
            println!("wrote {}", path.display());
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn mcp(action: McpAction) -> Result<ExitCode, String> {
    let McpAction::Sync {
        paths,
        write,
        check,
    } = action;

    if check && write {
        return Err(kova::cli_i18n::t(
            "`--check` and `--write` cannot be used together: --check never writes",
            "`--check` 与 `--write` 不能同时使用：--check 不会写入",
        )
        .to_string());
    }

    let paths = if paths.is_empty() {
        default_mcp_paths()?
    } else {
        paths
    };

    if check {
        return mcp_check(&paths);
    }

    let kova = current_exe_path()?;

    // The library owns the writing: it copies each file and records the row
    // before the first byte changes, so every rewrite here has an undo. This
    // function only prints what it reports.
    //
    // `config_dir` is handed over as a thunk rather than as `config_dir()?`: a
    // dry run files nothing, so a machine where `HOME` is unset must still get
    // its "would wrap" report instead of an error about a directory nothing
    // needed.
    let report = kova::mcp::sync_with_journal(
        config_dir,
        &paths,
        &kova,
        write,
        &kova::installed::now_rfc3339(),
    )?;
    for line in &report {
        println!("{line}");
    }

    Ok(ExitCode::SUCCESS)
}

/// The files `mcp sync` processes when no path is given: the ones Claude Code
/// and a project keep. A file that is not there is skipped; when neither is
/// there, saying so is the point -- a quiet no-op would look like success (R8).
fn default_mcp_paths() -> Result<Vec<PathBuf>, String> {
    let mut paths = Vec::new();
    let home = home_dir();
    let claude = home.as_ref().ok().map(|home| home.join(".claude.json"));
    if let Some(claude) = &claude {
        if claude.exists() {
            paths.push(claude.clone());
        }
    }
    let project = PathBuf::from(".mcp.json");
    if project.exists() {
        paths.push(project);
    }
    if paths.is_empty() {
        let claude = claude
            .map(|path| path.display().to_string())
            .unwrap_or_else(|| "~/.claude.json".to_string());
        return Err(kova::cli_i18n::tf(
            "no MCP config to process: looked for {} and ./.mcp.json",
            "没有可处理的 MCP 配置：查找过 {} 与 ./.mcp.json",
            &[&claude],
        ));
    }
    Ok(paths)
}

/// `mcp sync --check`: read-only, one line per server still launching without
/// `exec`, and exit 1 when there is at least one.
fn mcp_check(paths: &[PathBuf]) -> Result<ExitCode, String> {
    let mut any_unwrapped = false;
    for path in paths {
        let json = std::fs::read_to_string(path).map_err(|error| {
            kova::cli_i18n::tf(
                "cannot read {}: {}",
                "无法读取 {}：{}",
                &[&path.display(), &error],
            )
        })?;
        let servers = kova::mcp::unwrapped_servers(&json)
            .map_err(|error| kova::cli_i18n::tf("{}: {}", "{}：{}", &[&path.display(), &error]))?;
        if servers.is_empty() {
            println!(
                "{}",
                kova::cli_i18n::tf(
                    "{}: nothing unwrapped",
                    "{}：没有尚未包装的服务器",
                    &[&path.display()],
                )
            );
        } else {
            any_unwrapped = true;
            for server in servers {
                println!(
                    "{}",
                    kova::cli_i18n::tf(
                        "not wrapped: {} {}",
                        "尚未包装：{} {}",
                        &[&path.display(), &server],
                    )
                );
            }
        }
    }
    Ok(if any_unwrapped {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    })
}

fn shim(action: ShimAction) -> Result<(), String> {
    match action {
        ShimAction::Install { dir, names } => {
            let path_var = std::env::var("PATH").unwrap_or_default();
            // The shims are files in a directory kova shares with nothing in
            // particular, so each one is recorded: `uninstall` deletes what the
            // journal names, and nothing else.
            let journal_dir = config_dir()?;
            let mut journal = kova::installed::Journal::load(&journal_dir);
            let at = kova::installed::now_rfc3339();
            for name in &names {
                let written =
                    kova::shim::install(name, &dir, &path_var).map_err(|e| e.to_string())?;
                kova::installed::note_shim(
                    &journal_dir,
                    &mut journal,
                    &written.path,
                    Some(kova::shim::MARKER.to_string()),
                    &at,
                )?;
                println!("{}", written.path.display());
            }
            Ok(())
        }
    }
}

/// `kova uninstall`: undo what kova wrote outside its own directory.
///
/// The library decides what can be undone and does it; this function prints the
/// journal's own state, the summary of what is left, and handles `--purge` --
/// the one thing here that deletes kova's own directory, which is why it is
/// opt-in and asks first.
///
/// The journal directory is [`config_dir`]'s, exactly as in `init` and `mcp`: the
/// rows have to be read from the directory they were filed in, and `KOVA_CONFIG`
/// moves that directory.
fn uninstall(write: bool, purge: bool) -> Result<ExitCode, String> {
    use kova::uninstall::Outcome;

    // A dry run deletes nothing, so `--purge` on its own would be a flag that
    // silently did nothing -- and the flag it is paired with is the one that
    // removes a whole directory.
    if purge && !write {
        return Err(kova::cli_i18n::t(
            "`--purge` deletes kova's own directory, so it needs `--write`; a dry run deletes nothing",
            "`--purge` 会删除 kova 自己的目录，因此必须配合 `--write`；dry-run 不删任何东西",
        )
        .to_string());
    }

    let dir = config_dir()?;
    let journal = kova::installed::Journal::load(&dir);
    // The files the fallback scan reads, for the block kinds the journal has no
    // row for: a machine wired up by `init --write` before this ledger existed
    // has kova's `[include]` block in its gitconfig and no record of it
    // anywhere else.
    let places = kova::uninstall::Places::from_env();

    let mut items = kova::uninstall::plan(&journal, &places);
    // Before the list, not after: whether the journal could be read -- or was
    // never written -- changes what the list below means (R8).
    if let Some(note) = kova::uninstall::journal_note(&dir, &journal, &items) {
        println!("{note}");
    }
    // Taken from the rows before they are undone: once the files are gone, the
    // directory they were in is all that is left of them.
    let mut shim_dirs = kova::uninstall::shim_dirs(&items);
    if purge {
        // The default directory as well, because `--purge` is often a second
        // run: the rows that named it were forgotten by the first one, and a
        // promise printed then ("`--purge` removes it") has to still be true
        // when it is kept.
        let default = default_shim_dir()?;
        if !shim_dirs.contains(&default) {
            shim_dirs.push(default);
        }
    }
    kova::uninstall::apply(&mut items, &dir, write)?;

    if !write {
        println!();
        println!(
            "{}",
            kova::cli_i18n::t(
                "nothing was written; re-run with --write to apply",
                "未写入任何内容；加 --write 重跑即可应用",
            )
        );
        return Ok(ExitCode::SUCCESS);
    }

    // Anything not undone is a conclusion, not a detail: the last thing on the
    // screen is what the user still has to do by hand.
    let left: Vec<&kova::uninstall::Item> = items
        .iter()
        .filter(|item| matches!(item.outcome, Outcome::NeedsManual(_)))
        .collect();
    if !left.is_empty() {
        println!();
        println!(
            "{}",
            kova::cli_i18n::tf(
                "{} of {} still need a manual step:",
                "{} / {} 项仍需要手动处理：",
                &[&left.len(), &items.len()],
            )
        );
        for item in left {
            println!("  {}", item.what);
        }
    }

    if purge {
        let prompt = kova::cli_i18n::tf(
            "delete {} and everything in it (accounts.toml, backups, generated rules)? [y/N] ",
            "删除 {} 及其中全部内容（accounts.toml、备份、生成的规则）？[y/N] ",
            &[&dir.display()],
        );
        if !confirm(&prompt)? {
            println!(
                "{}",
                kova::cli_i18n::tf("left {} alone", "未删除 {}，保持原样", &[&dir.display()])
            );
            return Ok(ExitCode::SUCCESS);
        }
        std::fs::remove_dir_all(&dir).map_err(|error| {
            kova::cli_i18n::tf(
                "cannot delete {}: {}",
                "无法删除 {}：{}",
                &[&dir.display(), &error],
            )
        })?;
        println!(
            "{}",
            kova::cli_i18n::tf("deleted {}", "已删除 {}", &[&dir.display()])
        );
    }

    // The directory the shims were in. `uninstall` deletes the files, not the
    // directory: it is a directory kova created, but also one a hand-written
    // `gh` could have been dropped into, so it only goes when it is empty and
    // only with `--purge`.
    for shim_dir in &shim_dirs {
        report_shim_dir(shim_dir, purge);
    }

    Ok(ExitCode::SUCCESS)
}

/// Say what happened to a directory kova wrote shims into.
///
/// An empty directory is harmless and deleting it is not part of undoing the
/// wiring, so a plain `uninstall` names it and stops; `--purge` is the flag that
/// removes what kova created, and it still leaves a directory holding anything
/// kova did not write there.
fn report_shim_dir(shim_dir: &Path, purge: bool) {
    if !shim_dir.is_dir() {
        return;
    }
    let empty = std::fs::read_dir(shim_dir).is_ok_and(|mut entries| entries.next().is_none());

    if !purge {
        println!(
            "{}",
            kova::cli_i18n::tf(
                "left the shim directory {} in place ({}); `--purge` removes it",
                "包装脚本目录 {} 保持原样（{}）；加 `--purge` 可以删掉它",
                &[&shim_dir.display(), &shims_left(shim_dir, empty)],
            )
        );
        return;
    }

    if !empty {
        println!(
            "{}",
            kova::cli_i18n::tf(
                "left the shim directory {} in place: it holds files kova did not write",
                "包装脚本目录 {} 保持原样：里面还有不是 kova 写的文件",
                &[&shim_dir.display()],
            )
        );
        return;
    }

    match std::fs::remove_dir(shim_dir) {
        Ok(()) => println!(
            "{}",
            kova::cli_i18n::tf(
                "deleted the shim directory {}",
                "已删除包装脚本目录 {}",
                &[&shim_dir.display()],
            )
        ),
        // A directory that cannot be removed is reported rather than swallowed:
        // it is the difference between "purged" and "purged, except this".
        Err(error) => eprintln!(
            "kova: {}",
            kova::cli_i18n::tf(
                "could not delete {}: {}",
                "无法删除 {}：{}",
                &[&shim_dir.display(), &error],
            )
        ),
    }
}

/// What is in a shim directory, in a phrase for the line that leaves it alone.
fn shims_left(shim_dir: &Path, empty: bool) -> String {
    if empty {
        return kova::cli_i18n::t("it is empty now", "它现在是空的").to_string();
    }
    let left = std::fs::read_dir(shim_dir)
        .map(|entries| entries.count())
        .unwrap_or(0);
    kova::cli_i18n::tf(
        "{} files kova did not write are still in it",
        "里面还有 {} 个不是 kova 写的文件",
        &[&left],
    )
}

/// Ask a yes/no question on stdout and read the answer from stdin.
///
/// Only `y`/`yes` is a yes: everything else, including a closed stdin, is a no,
/// because the alternative is a confirmation that defaults to deleting.
///
/// With no terminal on stdin the prompt would be left dangling -- nothing echoes
/// the newline the answer ends with -- so the line is closed here in that case
/// and not when a person is typing (where their Enter already does it).
fn confirm(prompt: &str) -> Result<bool, String> {
    use std::io::{IsTerminal, Write};

    print!("{prompt}");
    std::io::stdout()
        .flush()
        .map_err(|error| kova::cli_i18n::tf("cannot ask: {}", "无法提问：{}", &[&error]))?;
    let mut answer = String::new();
    std::io::stdin().read_line(&mut answer).map_err(|error| {
        kova::cli_i18n::tf("cannot read the answer: {}", "无法读取回答：{}", &[&error])
    })?;
    if !std::io::stdin().is_terminal() {
        println!();
    }
    Ok(matches!(
        answer.trim().to_ascii_lowercase().as_str(),
        "y" | "yes"
    ))
}

fn accounts(quiet: bool) -> Result<(), String> {
    let path = config_path()?;
    let config = Config::load(&path).map_err(|e| e.to_string())?;

    if config.accounts.is_empty() {
        eprintln!(
            "kova: {}",
            kova::cli_i18n::tf(
                "no accounts in {path}",
                "{path} 中没有账号",
                &[&path.display()],
            )
        );
        return Ok(());
    }
    if quiet {
        for account in &config.accounts {
            println!("{}", account.name);
        }
        return Ok(());
    }

    let rows: Vec<[&str; 5]> = config
        .accounts
        .iter()
        .map(|a| {
            let server = a.url.as_deref().unwrap_or("github.com");
            [&a.name, a.provider.name(), &a.login, server, &a.email]
        })
        .collect();
    let header = [
        kova::cli_i18n::t("NAME", "账号"),
        kova::cli_i18n::t("PROVIDER", "提供方"),
        kova::cli_i18n::t("LOGIN", "登录名"),
        kova::cli_i18n::t("SERVER", "服务器"),
        kova::cli_i18n::t("EMAIL", "邮箱"),
    ];
    let header: [&str; 5] = [header[0], header[1], header[2], header[3], header[4]];
    let widths: Vec<usize> = (0..header.len())
        .map(|col| {
            std::iter::once(&header)
                .chain(&rows)
                .map(|row| row[col].chars().count())
                .max()
                .unwrap_or(0)
        })
        .collect();
    let line = |row: &[&str; 5], default: bool| {
        let mut out = String::new();
        for (cell, width) in row.iter().zip(&widths) {
            out.push_str(&format!("{cell:<width$}  "));
        }
        if default {
            out.push_str(kova::cli_i18n::t("(default)", "(默认)"));
        }
        out.trim_end().to_string()
    };

    println!("{}", line(&header, false));
    for (account, row) in config.accounts.iter().zip(&rows) {
        println!("{}", line(row, account.name == config.defaults.account));
    }
    Ok(())
}

/// List the repositories each account can reach.
///
/// Each account is asked with its own token, in its own process, so nothing
/// global is changed and no token outlives its own listing (R9). One account
/// failing does not stop the others: the failure is reported and the rest are
/// still listed, because a machine with one broken login is a machine with
/// working ones too.
fn repos(account_name: Option<&str>, json: bool, local: bool) -> Result<ExitCode, String> {
    let path = config_path()?;
    let config = Config::load(&path).map_err(|e| e.to_string())?;

    let wanted: Vec<&kova::config::Account> = match account_name {
        Some(name) => vec![config
            .account(name)
            .ok_or_else(|| format!("no account named {name:?}; `kova accounts` lists them"))?],
        None => config.accounts.iter().collect(),
    };

    if wanted.is_empty() {
        eprintln!("kova: no accounts in {}", path.display());
        return Ok(ExitCode::SUCCESS);
    }

    let runner = runner();
    let mut listed: Vec<Listed> = Vec::new();
    let mut failures: Vec<String> = Vec::new();

    for account in wanted {
        match repos::list(account, &runner) {
            Ok(result) => listed.push(result),
            Err(e) => failures.push(e.to_string()),
        }
    }

    // The local repositories are found once, and every listing is marked
    // against them: the same repository on disk is the same repository for
    // every account.
    if local {
        let roots = kova::local::roots_for(&config);
        let found = kova::local::scan(
            &roots,
            &kova::local::Limits::default(),
            &kova::local::GitRemotes,
        );
        for group in &mut listed {
            repos::mark_local(group, &found);
        }
    }

    if json {
        print_repos_json(&listed);
    } else {
        print_repos_table(&listed, local);
    }

    // A failure is reported after the listing, so the repositories that were
    // listed are still shown. The exit code says one account could not be
    // reached, which a script needs to know.
    for failure in &failures {
        eprintln!("kova: {failure}");
    }

    Ok(if failures.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

/// The repositories, as JSON.
///
/// One array of objects, each carrying the account it belongs to -- a
/// repository belongs to an account here, and a script that reads this has to
/// know which.
fn print_repos_json(listed: &[Listed]) {
    let mut out = String::from("[\n");
    let mut first = true;

    for group in listed {
        for repo in &group.repos {
            if !first {
                out.push_str(",\n");
            }
            first = false;

            out.push_str("  {");
            out.push_str(&format!("\"account\": {}, ", json_string(&group.account)));
            out.push_str(&format!("\"name\": {}, ", json_string(&repo.full_name)));
            out.push_str(&format!("\"private\": {}, ", repo.private));
            out.push_str(&format!(
                "\"clone_url\": {}, ",
                json_string(&repo.clone_url)
            ));
            out.push_str(&format!("\"ssh_url\": {}, ", json_string(&repo.ssh_url)));
            out.push_str(&format!("\"html_url\": {}, ", json_string(&repo.html_url)));
            out.push_str(&format!(
                "\"updated_at\": {}, ",
                json_string(&repo.updated_at)
            ));
            out.push_str(&format!(
                "\"description\": {}, ",
                json_string(&repo.description)
            ));
            out.push_str(&format!("\"fork\": {}, ", repo.fork));
            out.push_str(&format!("\"archived\": {}, ", repo.archived));
            match &repo.local_path {
                Some(path) => out.push_str(&format!(
                    "\"local_path\": {}",
                    json_string(&path.display().to_string())
                )),
                None => out.push_str("\"local_path\": null"),
            }
            out.push('}');
        }
    }

    if !first {
        out.push('\n');
    }
    out.push_str("]\n");
    println!("{}", out.trim_end());
}

/// A JSON string, quoted and escaped.
///
/// Hand-written rather than through `serde_json`, because the value is
/// already a string and a hand-rolled quote is four lines where the
/// dependency is a crate.
fn json_string(value: &str) -> String {
    let mut out = String::from("\"");
    for c in value.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// The repositories, as a table.
///
/// One row per repository, the account it belongs to first -- the account is
/// the thing a multi-account user is looking for, and a repository named
/// "api" under two accounts is two different repositories.
fn print_repos_table(listed: &[Listed], local: bool) {
    if listed.is_empty() {
        return;
    }

    // The local column is only there when the local repositories were
    // looked for. A column that says "not cloned" for every row when
    // nothing was searched for would be a claim about the machine that was
    // never checked (R8).
    let columns = if local { 6 } else { 5 };

    let mut rows: Vec<Vec<String>> = Vec::new();
    for group in listed {
        for repo in &group.repos {
            let mut row = vec![
                group.account.clone(),
                repo.full_name.clone(),
                if repo.private { "private" } else { "public" }.to_string(),
                repo.updated_at.clone(),
                repo.clone_url.clone(),
            ];
            if local {
                row.push(match &repo.local_path {
                    Some(path) => path.display().to_string(),
                    None => "-".to_string(),
                });
            }
            rows.push(row);
        }
    }

    if rows.is_empty() {
        // Nothing was listed, and saying so is better than printing a header
        // over no rows.
        let names: Vec<&str> = listed.iter().map(|g| g.account.as_str()).collect();
        println!("no repositories for {}", names.join(", "));
        return;
    }

    let header: Vec<&str> = if local {
        vec![
            "ACCOUNT",
            "REPOSITORY",
            "VISIBILITY",
            "UPDATED",
            "CLONE",
            "LOCAL",
        ]
    } else {
        vec!["ACCOUNT", "REPOSITORY", "VISIBILITY", "UPDATED", "CLONE"]
    };

    let widths: Vec<usize> = (0..columns)
        .map(|col| {
            rows.iter()
                .map(|row| row[col].chars().count())
                .chain(std::iter::once(header[col].chars().count()))
                .max()
                .unwrap_or(0)
        })
        .collect();

    let line = |cells: &[String]| {
        let mut out = String::new();
        for (cell, width) in cells.iter().zip(&widths) {
            out.push_str(&format!("{cell:<width$}  "));
        }
        out.trim_end().to_string()
    };

    println!(
        "{}",
        header
            .iter()
            .zip(&widths)
            .map(|(cell, width)| format!("{cell:<width$}"))
            .collect::<Vec<_>>()
            .join("  ")
            .trim_end()
    );
    for row in &rows {
        println!("{}", line(row));
    }
}

fn config_edit() -> Result<ExitCode, String> {
    let path = config_path()?;
    if !path.exists() {
        return Err(format!(
            "{} does not exist; `kova init --write` creates it",
            path.display()
        ));
    }

    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    let editor = kova::git::editor(&cwd).ok_or_else(|| {
        format!(
            "git has no editor to offer (set core.editor or EDITOR); edit {} directly",
            path.display()
        )
    })?;

    // The same invocation git uses, so an editor configured with its own
    // arguments (`code --wait`) works here exactly as it does for a commit.
    let status = process::Command::new("sh")
        .arg("-c")
        .arg(format!("{editor} \"$@\""))
        .arg(&editor)
        .arg(&path)
        .status()
        .map_err(|e| format!("cannot run the editor ({editor}): {e}"))?;
    if !status.success() {
        return Err(format!("the editor ({editor}) exited with {status}"));
    }

    warn_unless_owner_only(&path);

    let config = Config::load(&path).map_err(|e| {
        format!("{e}\nthe file was saved as written; fix it with `kova config edit`")
    })?;
    println!("{} is valid", path.display());

    let plan = kova::sync::plan(
        &config,
        &path_from_env("KOVA_GIT_DIR", "git")?,
        &current_exe_path()?,
    );
    let stale = plan
        .files
        .iter()
        .any(|file| std::fs::read_to_string(&file.path).ok().as_deref() != Some(&file.contents));
    if stale {
        println!("the generated git rules no longer match it; apply them with `kova sync --write`");
    }
    Ok(ExitCode::SUCCESS)
}

/// An editor that saves by writing a new file and renaming it over the old one
/// leaves the umask's mode behind, quietly undoing `0600` on a redirect vector.
#[cfg(unix)]
fn warn_unless_owner_only(path: &Path) {
    use std::os::unix::fs::PermissionsExt;

    let Ok(meta) = std::fs::metadata(path) else {
        return;
    };
    let mode = meta.permissions().mode() & 0o777;
    if mode != 0o600 {
        eprintln!(
            "kova: warning: {} is now {mode:04o}, not 0600: whoever can write it can be \
             handed a token; fix with chmod 600 {}",
            path.display(),
            path.display()
        );
    }
}

#[cfg(not(unix))]
fn warn_unless_owner_only(_path: &Path) {}

fn whoami(quiet: bool) -> Result<ExitCode, String> {
    let config = Config::load(&config_path()?).map_err(|e| e.to_string())?;
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    let resolved = resolve_repo(&config, &cwd).map_err(|e| e.to_string())?;

    // The two modes disagree about low confidence on purpose. The report is
    // read by a person, who can see the reason line and judge it. `--quiet` is
    // read by another command, where a plausible wrong name is the R8 failure
    // with nothing left to notice it.
    if quiet {
        if !resolved.reason.identifies_an_account() {
            return Err(format!(
                "{}; not answering, because this would be pasted into another command",
                resolved.reason.describe()
            ));
        }
        println!("{}", resolved.account.name);
        return Ok(ExitCode::SUCCESS);
    }

    let account = resolved.account;
    println!("{:<12}{}", "account", account.name);
    println!("{:<12}{}", "resolved", resolved.reason.describe());

    // Git's own answers, not the config's. They agree in the ordinary case;
    // where they do not, what git will actually sign commits with is the only
    // useful thing to print. Both halves, because both land on the commit.
    match kova::git::effective(&cwd, "user.name") {
        Some(name) => println!("{:<12}{name}", "name"),
        None => println!("{:<12}not set by git", "name"),
    }
    match kova::git::effective(&cwd, "user.email") {
        Some(email) => println!("{:<12}{email}", "email"),
        None => println!("{:<12}{} (from accounts.toml)", "email", account.email),
    }

    let cli = account.provider.cli().unwrap_or("osxkeychain");
    println!("{:<12}{}", "provider", account.provider.name());
    match account.url.as_deref() {
        Some(url) => println!("{:<12}{cli} login {} at {url}", "token", account.login),
        None => println!("{:<12}{cli} login {}", "token", account.login),
    }

    if kova::git::identity_pinned(&cwd) {
        println!(
            "{:<12}pinned by this repository, which beats every global rule",
            "identity"
        );
    } else {
        let claimants = kova::resolve::claimants(&config, &kova::git::remotes(&cwd));
        if let Some(winner) = claimants.identity_winner {
            println!();
            println!("{:<16}AUTHENTICATES AS", "REMOTE");
            for (remote, claimant) in &claimants.claimed {
                println!("{remote:<16}{}", claimant.name);
            }
            println!();
            println!(
                "{} decides the identity: every claiming account's rule applies, and it is\n\
                 declared last in accounts.toml -- not because it owns origin. Credentials\n\
                 are unaffected, as the table above shows. To have another account decide,\n\
                 move its [[accounts]] block below {}'s and run `kova sync --write`;\n\
                 the order applies to every repository these accounts share.",
                winner.name, winner.name
            );
        }
    }

    println!();
    println!("{:<30}VALUE FROM", "VARIABLE");
    for (name, value) in account.provider.variables() {
        let from = match value {
            kova::provider::Value::Token => {
                format!("{cli} login {}", account.login)
            }
            kova::provider::Value::Url => account.url.clone().unwrap_or_default(),
        };
        println!("{name:<30}{from}");
    }

    Ok(ExitCode::SUCCESS)
}

fn exec(account_name: Option<&str>, command: &[String], show: bool) -> Result<ExitCode, String> {
    let (program, args) = command.split_first().expect("clap requires a command");

    // Re-entered from our own token fetch through a shim we did not skip:
    // fetching a token here would re-enter again, without end. Only those
    // commands carry the marker, so on anything else it was exported by hand,
    // and running bare would let the tool fall back to its default login.
    if std::env::var_os(kova::sources::FETCHING_TOKEN).is_some() {
        if !kova::shim::fetches_token(program, args) {
            return Err(format!(
                "{} is set, but `{}` is not a command kova runs to read a token; unset it",
                kova::sources::FETCHING_TOKEN,
                command.join(" ")
            ));
        }
        if show {
            return Ok(show_cleared());
        }
        return run_with(program, args, &plan_cleared());
    }

    // Checked before the config is even read. A login command is how someone
    // with no login yet gets one, and how someone who has not converted a 0.2
    // accounts.toml can still reach gh and tea; failing it on either would
    // close the only door out of that state.
    if kova::shim::establishes_credentials(program, args) {
        // `--show` promises the command is never run. A login command is no
        // exception, and the note below would read as if it had run.
        if show {
            return Ok(show_cleared());
        }
        eprintln!(
            "kova: {} establishes credentials, so no token was injected",
            std::path::Path::new(program)
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or(program)
        );
        if kova::shim::refreshes_active_github_login(program, args) {
            if let Some(note) = refresh_note(account_name, args) {
                eprintln!("{note}");
            }
        }
        return run_with(program, args, &plan_cleared());
    }

    let config = Config::load(&config_path()?).map_err(|e| e.to_string())?;
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;

    let (account, reason) = match account_name {
        Some(name) => {
            let account = config
                .account(name)
                .ok_or_else(|| format!("no account named {name:?}; `kova accounts` lists them"))?;
            let reason = kova::cli_i18n::t("named on the command line", "在命令行上指定");
            (account, reason.to_string())
        }
        // Unlike the credential path, a low-confidence resolution is allowed
        // here: running `gh` outside any repo, or inside a third-party clone,
        // should use the declared default. Refusing would be hostile rather
        // than safe. It is still said out loud, because an unclaimed remote is
        // also what a forgotten pattern looks like.
        None => {
            let resolved = resolve_repo(&config, &cwd).map_err(|e| e.to_string())?;
            if resolved.reason == Reason::Unmatched {
                eprintln!(
                    "kova: no account claims this repository's remote; using {}",
                    resolved.account.name
                );
            }
            // The same words `whoami` prints, so the two never disagree.
            (resolved.account, reason_text(resolved.reason))
        }
    };

    let plan = plan_env(&runner(), account).map_err(|e| e.to_string())?;
    // Printed only once the plan is in hand: a failure above leaves stdout
    // empty rather than showing half a plan (R8). The command is not run and
    // does not have to exist.
    if show {
        for line in kova::exec::describe(account, &reason, &plan) {
            println!("{line}");
        }
        return Ok(ExitCode::SUCCESS);
    }
    run_with(program, args, &plan)
}

/// `--show` for a command kova hands no credentials to: nothing is injected
/// and everything kova manages is cleared, so there is no account to name.
fn show_cleared() -> ExitCode {
    let plan = plan_cleared();
    println!(
        "{}",
        kova::cli_i18n::t(
            "nothing is injected: every variable kova manages is cleared",
            "不注入任何变量：kova 管理的每个变量都会被清除",
        )
    );
    if !plan.remove.is_empty() {
        let names = plan.remove.iter().cloned().collect::<Vec<_>>().join(", ");
        println!("{}", kova::cli_i18n::tf("clear {}", "清除 {}", &[&names]));
    }
    ExitCode::SUCCESS
}

fn publish(
    account_name: Option<&str>,
    name: Option<&str>,
    owner: Option<&str>,
    public: bool,
    requested: Option<Transport>,
    remote: Option<&str>,
    keep_authors: bool,
) -> Result<ExitCode, String> {
    use kova::publish::{
        author_fix, choose_account, create_args, foreign_authors, parse_created, transport,
    };

    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    let top = git_output(&cwd, &["rev-parse", "--show-toplevel"])
        .ok_or("this is not inside a git repository")?;
    if git_output(&cwd, &["rev-parse", "--verify", "-q", "HEAD"]).is_none() {
        return Err("there are no commits to push yet; commit first".to_string());
    }
    let branch = git_output(&cwd, &["symbolic-ref", "--short", "-q", "HEAD"])
        .ok_or("HEAD is detached; check out the branch to publish")?;
    let remote_name = remote.unwrap_or("origin");
    let existing = kova::git::remotes(&cwd);
    if let Some((_, url)) = existing.iter().find(|(name, _)| name == remote_name) {
        return Err(match remote {
            None => format!(
                "this repository already has an origin ({url}); to publish a copy to \
                 another account as a second remote, add --remote <name> --account <account>"
            ),
            Some(_) => format!(
                "this repository already has a remote named {remote_name} ({url}); choose another name"
            ),
        });
    }
    // History that already has a remote is published elsewhere; this makes a copy.
    let copy = !existing.is_empty();

    let config = Config::load(&config_path()?).map_err(|e| e.to_string())?;
    let account = if copy {
        let named = account_name.ok_or(
            "this repository already has a remote, so it resolves to that remote's account; \
             name the account to publish the copy as with --account",
        )?;
        config
            .account(named)
            .ok_or_else(|| format!("no account named {named:?}; `kova accounts` lists them"))?
    } else {
        choose_account(&config, account_name, &cwd).map_err(|e| e.to_string())?
    };

    if copy {
        println!("author check skipped: this history is already published through another remote");
    }
    let authors: Vec<String> = git_output(&cwd, &["log", "--format=%ae"])
        .unwrap_or_default()
        .lines()
        .map(String::from)
        .collect();
    let foreign = foreign_authors(&account.email, &authors);
    if !copy && !foreign.is_empty() {
        if keep_authors {
            println!(
                "author check skipped (--keep-authors): commits by {} are published as they are",
                foreign.join(", ")
            );
        } else {
            let git_name = account
                .git_name
                .as_deref()
                .or(config.defaults.git_name.as_deref());
            return Err(format!(
                "commits here are authored by {} rather than {} ({}); nothing was created.\n\
                 To make them the account's, rewrite them with git-filter-repo \
                 (`brew install git-filter-repo`), then publish again:\n\n{}\n\n\
                 To publish them as they are, add --keep-authors.",
                foreign.join(", "),
                account.name,
                account.email,
                author_fix(git_name, &account.email, &foreign)
            ));
        }
    }

    let repo_name = match name {
        Some(name) => name.to_string(),
        None => Path::new(&top)
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or("cannot tell this repository's name; pass --name")?
            .to_string(),
    };

    let plan = plan_env(&runner(), account).map_err(|e| e.to_string())?;
    let Some(cli) = account.provider.cli() else {
        return Err(format!(
            "{} is a gitlab account, and gitlab has no CLI here to create repositories with",
            account.name
        ));
    };
    let program = runner()
        .resolve_in(cli, std::env::var_os("PATH").unwrap_or_default())
        .ok_or_else(|| {
            format!(
                "{cli} is not installed, and it creates {}'s repositories",
                account.name
            )
        })?;

    let mut create = process::Command::new(&program);
    create.args(create_args(&repo_name, owner, public));
    for var in &plan.remove {
        create.env_remove(var);
    }
    create.envs(&plan.set);
    // The shim directory runner() skips is only the default one. A shim
    // elsewhere would re-resolve the account from this directory, which has no
    // remote, and inject a different token; the marker makes it refuse instead.
    create.env(kova::sources::FETCHING_TOKEN, "1");
    let answer = create
        .output()
        .map_err(|e| format!("cannot run {cli}: {e}"))?;
    let stdout = String::from_utf8_lossy(&answer.stdout);
    if !answer.status.success() {
        let stderr = String::from_utf8_lossy(&answer.stderr);
        let detail = if stderr.trim().is_empty() {
            stdout.trim()
        } else {
            stderr.trim()
        };
        return Err(format!(
            "{cli} could not create {repo_name} as {}: {detail}",
            account.name
        ));
    }
    let created = parse_created(&stdout).map_err(|e| e.to_string())?;
    println!("created   {}", created.html_url);

    // A copy defaults to https: with two accounts' remotes in one repo, the ssh
    // key follows whichever account decides identity, not this remote's.
    let chosen = match (copy, requested) {
        (true, None) => Transport::Https,
        _ => transport(account, requested),
    };
    let url = created.remote(chosen).to_string();
    let push: Vec<&str> = if copy {
        vec!["push", remote_name, &branch]
    } else {
        vec!["push", "-u", remote_name, &branch]
    };
    if !git_succeeds(&cwd, &["remote", "add", remote_name, &url], false) {
        return Err(format!(
            "{} exists, but adding remote {remote_name} failed; finish with:\n  git remote add {remote_name} {url} && git {}",
            created.html_url,
            push.join(" ")
        ));
    }
    println!("{remote_name:<9} {url}");

    if !git_succeeds(&cwd, &push, true) {
        return Err(format!(
            "{} exists and {remote_name} is set, but the push failed; retry with:\n  git {}",
            created.html_url,
            push.join(" ")
        ));
    }
    println!("pushed    {branch}");

    if let Some(winner) = kova::publish::deciding_account(&config, &existing, account) {
        println!(
            "identity  {} decides in this repository: it is declared later in accounts.toml.\n          \
             To change that, move the other account's [[accounts]] block below it and\n          \
             run `kova sync --write`.",
            winner.name
        );
    }
    Ok(ExitCode::SUCCESS)
}

/// A git command's trimmed stdout, or `None` if it failed or printed nothing.
fn git_output(dir: &Path, args: &[&str]) -> Option<String> {
    let output = process::Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .ok()?;
    let text = String::from_utf8(output.stdout).ok()?.trim().to_string();
    (output.status.success() && !text.is_empty()).then_some(text)
}

/// Whether a git command succeeded. `show` lets its output through, for a
/// push whose progress and errors the user should see.
fn git_succeeds(dir: &Path, args: &[&str], show: bool) -> bool {
    let mut command = process::Command::new("git");
    command.args(args).current_dir(dir);
    if !show {
        command
            .stdout(process::Stdio::null())
            .stderr(process::Stdio::null());
    }
    command.status().is_ok_and(|status| status.success())
}

/// Run `program` with the environment `plan` describes.
/// What to say when `gh auth refresh` is about to change a login other than
/// the one every other gh command here would use. Advisory, so any question
/// it cannot answer means saying nothing rather than stopping the refresh.
fn refresh_note(account_name: Option<&str>, args: &[String]) -> Option<String> {
    let config = Config::load(&config_path().ok()?).ok()?;
    let (account, source) = match account_name {
        Some(name) => (config.account(name)?, "--account names"),
        None => {
            let resolved = resolve_repo(&config, &std::env::current_dir().ok()?).ok()?;
            if !resolved.reason.identifies_an_account() {
                return None;
            }
            (resolved.account, "this directory resolves to")
        }
    };
    if account.provider != kova::provider::Provider::Github {
        return None;
    }
    let active = kova::sources::gh_active_login(&runner())?;
    if active == account.login {
        return None;
    }

    let refresh: Vec<String> = args.iter().map(|arg| shell_quote(arg)).collect();
    Some(format!(
        "kova: gh will refresh its active login, {active}, but {source} {} (gh login {}).\n\
         kova: to refresh that one instead:\n    \
         gh auth switch --user {} && gh {} && gh auth switch --user {active}",
        account.name,
        account.login,
        account.login,
        refresh.join(" ")
    ))
}

fn shell_quote(arg: &str) -> String {
    let plain = !arg.is_empty()
        && arg
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_.,:/=@+".contains(c));
    if plain {
        arg.to_string()
    } else {
        format!("'{}'", arg.replace('\'', r"'\''"))
    }
}

fn run_with(
    program: &str,
    args: &[String],
    plan: &kova::exec::EnvPlan,
) -> Result<ExitCode, String> {
    let mut child = process::Command::new(program);
    child.args(args);

    // Clear everything managed before setting anything, so a variable an
    // account does not declare cannot survive from the parent (R11).
    for var in &plan.remove {
        child.env_remove(var);
    }
    for (var, value) in &plan.set {
        child.env(var, value);
    }

    let status = child
        .status()
        .map_err(|e| format!("cannot run {program}: {e}"))?;

    Ok(match status.code() {
        Some(0) => ExitCode::SUCCESS,
        Some(code) => ExitCode::from(u8::try_from(code).unwrap_or(1)),
        None => ExitCode::FAILURE,
    })
}

fn credential(operation: &str) -> ExitCode {
    match operation {
        "get" => match credential_get() {
            Ok(output) => {
                print!("{output}");
                ExitCode::SUCCESS
            }
            Err(message) => {
                // Loud, and stdout stays empty so git cannot mistake a failure
                // for a credential (R8).
                eprintln!("kova: {message}");
                ExitCode::FAILURE
            }
        },
        // Deliberately no-ops. The provider's CLI is the source of truth;
        // letting git cache a copy elsewhere would put the same token in a
        // second place with different access rules (R11).
        "store" | "erase" => ExitCode::SUCCESS,
        other => {
            eprintln!("kova: unknown credential operation {other:?}");
            ExitCode::FAILURE
        }
    }
}

fn credential_get() -> Result<String, String> {
    let mut input = String::new();
    std::io::stdin()
        .read_to_string(&mut input)
        .map_err(|e| format!("cannot read the request from git: {e}"))?;

    let config = Config::load(&config_path()?).map_err(|e| e.to_string())?;

    let request = Request::parse(&input);
    let cwd = std::env::current_dir().ok();

    let credential =
        respond(&config, &runner(), &request, cwd.as_deref()).map_err(|e| e.to_string())?;

    Ok(format!(
        "username={}\npassword={}\n",
        credential.username, credential.password
    ))
}

/// Locations are overridable by environment variable so the test suite can run
/// against a fixture without touching the real machine.
///
/// Fallible, because the alternative is a *relative* path: without a home
/// directory there is no defensible answer, and answering anyway means reading
/// config out of the current working directory.
fn path_from_env(var: &str, default_file: &str) -> Result<PathBuf, String> {
    if let Some(value) = std::env::var_os(var) {
        return Ok(PathBuf::from(value));
    }
    Ok(store_dir()?.join(default_file))
}

/// kova's own directory, resolved once per process.
///
/// Once, because three files are asked for on every invocation and the answer
/// cannot change inside one -- and because this sits on the credential hot path
/// (R15). The failure is cached too, so it reads the same wherever it surfaces.
fn store_dir() -> Result<&'static PathBuf, String> {
    static DIR: OnceLock<Result<PathBuf, String>> = OnceLock::new();

    DIR.get_or_init(|| {
        kova::paths::config_dir(&kova::paths::from_process, kova::paths::Layout::HOST)
            .map_err(|e| e.to_string())
    })
    .as_ref()
    .map_err(String::clone)
}

/// The environment as UTF-8 pairs, skipping anything that is not.
///
/// `std::env::vars` panics on a single non-Unicode entry *anywhere* in the
/// environment, and kova inherits whatever git or a shell happened to have
/// -- so one stray variable would take out the credential helper before it read
/// a byte of the request. Nothing kova looks for here, a managed variable
/// name or a token value, can be non-Unicode and still be usable, so skipping
/// loses nothing that was ever going to be found.
fn unicode_env() -> impl Iterator<Item = (String, String)> {
    std::env::vars_os()
        .filter_map(|(var, value)| Some((var.into_string().ok()?, value.into_string().ok()?)))
}

/// `kova config lang <value>`: sets the CLI's output language in gui.toml.
/// The value is validated first -- a typo that silently changed nothing would
/// be a wrong-and-quiet setting (R8).
fn config_lang(value: &str) -> Result<ExitCode, String> {
    let normalized = if value.trim().eq_ignore_ascii_case("system") {
        None
    } else {
        Some(
            kova::cli_i18n::CliLang::from_code(value)
                .ok_or_else(|| {
                    kova::cli_i18n::tf(
                        "unknown language \"{}\"; the choices are en, zh-CN, zh-TW, system",
                        "未知的语言 \"{}\"；可选项是 en、zh-CN、zh-TW、system",
                        &[&value],
                    )
                })?
                .code()
                .to_string(),
        )
    };

    let config_file = config_path()?;
    let dir = config_file
        .parent()
        .ok_or_else(|| "no directory for the accounts file".to_string())?
        .to_path_buf();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let settings_path = dir.join("gui.toml");

    let mut document = std::fs::read_to_string(&settings_path)
        .ok()
        .and_then(|text| text.parse::<toml_edit::DocumentMut>().ok())
        .unwrap_or_default();
    let cli = document
        .entry("cli")
        .or_insert(toml_edit::Item::Table(toml_edit::Table::new()))
        .as_table_mut()
        .ok_or_else(|| "[cli] is not a table".to_string())?;
    match &normalized {
        Some(code) => {
            cli["language"] = toml_edit::value(code);
        }
        None => {
            cli.remove("language");
        }
    }
    let temporary = settings_path.with_extension("toml.tmp");
    std::fs::write(&temporary, document.to_string()).map_err(|e| e.to_string())?;
    std::fs::rename(&temporary, &settings_path).map_err(|e| e.to_string())?;

    match normalized {
        Some(code) => println!(
            "{}",
            kova::cli_i18n::tf(
                "the CLI will print in {} from the next command on",
                "从下一条命令起，CLI 将以 {} 输出",
                &[&code],
            )
        ),
        None => println!(
            "{}",
            kova::cli_i18n::t(
                "the CLI will follow the system language from the next command on",
                "从下一条命令起，CLI 将跟随系统语言",
            )
        ),
    }
    Ok(ExitCode::SUCCESS)
}

fn config_path() -> Result<PathBuf, String> {
    path_from_env("KOVA_CONFIG", "accounts.toml")
}

/// The directory kova's own files live in: beside `accounts.toml`.
///
/// Derived from [`config_path`] rather than from `home`, because the two must
/// agree: `KOVA_CONFIG` moves the store, and everything recorded *about* the
/// store has to move with it. The journal is the case that matters -- `uninstall`
/// reads `installed.toml` from here, so a write that recorded its row anywhere
/// else would be a write with no undo (R8).
///
/// `KOVA_CONFIG` with no directory part (`KOVA_CONFIG=accounts.toml`) names a
/// file in the working directory, and `.` is the directory that is beside it.
fn config_dir() -> Result<PathBuf, String> {
    let path = config_path()?;
    match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => Ok(parent.to_path_buf()),
        _ => Ok(PathBuf::from(".")),
    }
}

/// A command runner that will not find kova's own shims.
///
/// The shim directory sits at the front of `PATH` and its `gh` runs
/// `kova exec -- /real/gh`, so resolving `gh` normally from inside the
/// credential helper re-enters kova and loops. Skipping the directory is what
/// makes reading a token from `gh` safe on a machine where shims are installed
/// -- which is every machine kova has finished setting up. A shim anywhere
/// else is caught by [`kova::sources::FETCHING_TOKEN`] instead.
fn runner() -> ProcessRunner {
    match default_shim_dir() {
        Ok(dir) => ProcessRunner::skipping(vec![dir]),
        // No HOME to derive one from, so there is no shim directory to avoid.
        Err(_) => ProcessRunner::unshimmed(),
    }
}

/// Print a proposed `accounts.toml` from the repositories under `roots`.
///
/// Writes nothing, and deliberately does none of `init`'s setup: the output is
/// meant to be piped into a file, and a command that both prints to stdout and
/// changes the machine is one you cannot safely pipe.
///
/// Exits non-zero when nothing was found, so `--discover` in a script fails
/// rather than silently producing a config with no accounts in it.
fn discover_config(roots: &[PathBuf], max_depth: usize) -> Result<ExitCode, String> {
    let limits = kova::discover::Limits {
        max_depth,
        ..Default::default()
    };

    let scan = kova::discover::scan(roots, &limits, &kova::discover::GitRemotes);

    // Progress goes to stderr so stdout stays a clean config. Scanning a large
    // tree takes long enough that silence reads as a hang.
    eprintln!(
        "kova: scanned {} root(s), found {} repositories in {} organisation(s)",
        roots.len(),
        scan.repo_count(),
        scan.orgs.len()
    );

    let logins = kova::discover::gh_logins(&runner());
    let tea = kova::discover::tea_logins(&runner());
    print!("{}", kova::discover::render(&scan, roots, &logins, &tea));

    Ok(if scan.is_empty() {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    })
}
