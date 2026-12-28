# 更新日志 / Changelog

Kova 每个版本的中文与 English 更新记录。 / Release notes for every Kova version in Chinese and English.

## 未发布 / Unreleased

### 中文
- 新增 `kova uninstall`：撤销 kova 写进非自有文件的一切 —— gitconfig 里的 `[include]` 段、shell rc 里的 `PATH` 行、被改写的 MCP server、包装脚本。默认只打印清单；`--write` 才执行，`--purge` 连 kova 自己的目录一起删（会先确认）。撤销是按 marker 删掉 kova 那一段，**不是把文件恢复成备份**，所以安装之后你自己加的行原样保留；撤不掉的项目会被逐条点名，而不是静默跳过。
- 新增记账文件 `~/.config/kova/installed.toml`：每一次对外部文件的写入记一行（路径、marker、时间、备份位置），写入前的副本放在 `~/.config/kova/backups/`，两者都是 0600。记账里不含任何 token。本版本之前安装的机器没有记账，`uninstall` 改为按文件内容查找 kova 自己的段落，并在输出里说明这一点。
- 新增 `kova guard`：`install` / `remove` / `status` / `check`，把身份检查装进仓库的 git 钩子。已存在的钩子会被改名为 `<hook>.kova-original` 并链式先运行，不会被吞掉；`--no-verify` 仍可临时绕过一次。`pre-push` 只看要推送到的那个 remote：推到自己 fork 只警告不拦，只有推本账号的 remote 却用了别人的 ssh 密钥时才拒绝。guard 不默认安装，`init` 只在结尾提示（`init --write` 结束时也提示）。
- GitLab 账号现在可以列出仓库。GitLab 没有对应 CLI，凭据取自 `git credential fill`（就是 clone 时存进钥匙串的那份），请求走 `curl`；钥匙串里存的是账号密码时，会像 GUI 连接对话框那样换一个 OAuth token 再用。token 只经 stdin 传递，不进命令行。
- 项目内所有 `gitwho` 命名统一为 `kova`：Rust 包名与 lib 名、GUI crate（`gitwho-gui` → `kova-gui`）、`GITWHO_*` 环境变量 → `KOVA_*`。
- 配置目录改为 `~/.config/kova`，shim 目录改为 `~/.local/share/kova`。
- 不再提供 `gitwho` 兼容命令；`kv` 短命令保留。
- 新增 `kova exec --show`：先看这条命令会以哪个账号运行、注入哪些环境变量，再决定要不要跑——只打印账号、选择原因与每个变量的指纹，不打印值，也不运行任何命令（命令本身不存在也行）。账号不注入变量时直说，不打印空列表。
- `kova doctor` 新增「作用域」检查组：shim 目录缺失、不在 `PATH`、不在 `PATH` 首位，或 `gh`/`tea` 被 `PATH` 里更靠前的同名命令抢答，都会被逐条点名；同时新增 `Info`（提示）等级——不算失败、不进问题计数，用于「GUI/IDE 启动的进程不继承 shell 的 `PATH`，请用 `kova exec` 或绝对路径」这类说明。
- `kova mcp sync` 不再要求路径参数：默认处理 `~/.claude.json` 与 `./.mcp.json`（存在哪个处理哪个，都不存在则报错点名两处）；新增 `--check`：只读列出尚未包装的 server，有则退出 1，与 `--write` 互斥。
- GUI 的诊断弹层新增「接线预览」卡片：逐条列出 `kova uninstall` 将撤销的项（没有记账时说明清单是按文件内容判断的），两次确认后一键撤销，只删 kova 自己写的段落，不恢复备份；`Info` 级发现以中性灰显示，不进问题计数。
- 官网第一屏改为先说产品做什么：「它替你把『哪个仓库用哪个身份』写进 git，并在你提交前拦住用错的账号」，下配 `kova init --write`、`kova guard install`、`kova exec --show` 三条命令示例；功能介绍退到第二屏。
- **升级步骤**：把旧配置目录改名后重跑接线。

  ```sh
  mv ~/.config/gitwho ~/.config/kova
  mv ~/.local/share/gitwho ~/.local/share/kova
  # 把 ~/.gitconfig 的 include 路径与 ~/.zshrc 的 shims PATH 行改成 kova 路径
  kova sync --write && kova shim install --dir ~/.local/share/kova/shims gh
  kova doctor
  ```

### English
- New: `kova uninstall` undoes everything kova wrote into files it does not own — the `[include]` block in your gitconfig, the `PATH` line in your shell rc file, a rewrapped MCP server, a shim. A dry run by default; `--write` applies it, and `--purge` also deletes kova's own directory (after asking). The undo removes kova's block by marker and **never restores a backup over the file**, so every line you added after installing stays; anything it cannot undo is named rather than skipped.
- New: the journal at `~/.config/kova/installed.toml` — one row per write outside kova's own directory (path, marker, time, backup location), with the file as it was before the write under `~/.config/kova/backups/`. Both are `0600`, and neither holds a token. A machine set up before this release has no journal, so `uninstall` looks for kova's own blocks in the files instead and says that is what it did.
- New: `kova guard` (`install` / `remove` / `status` / `check`) puts the identity check into a repository's git hooks. A hook that was already there is moved to `<hook>.kova-original` and run first rather than replaced, and `--no-verify` still bypasses a single commit. `pre-push` looks only at the remote being pushed to: a push to your own fork is a warning, and only a push to this account's remote with someone else's ssh key is refused. The guard is never installed by default — `init` points at it, at the end of `init --write` too.
- New: a GitLab account can list its repositories. GitLab has no CLI to ask, so the credential comes from `git credential fill` (the same keychain entry the clone stored) and the request is `curl`; a stored password is traded for an OAuth token the way the GUI's connect dialog already trades it. The token only ever travels on stdin, never on a command line.
- Every `gitwho` name in the project is now `kova`: the Rust package and lib name, the GUI crate (`gitwho-gui` → `kova-gui`), and the `GITWHO_*` environment variables (`KOVA_*`).
- The config directory is `~/.config/kova` and the shim directory is `~/.local/share/kova`.
- The `gitwho` compatibility command is gone; the short `kv` alias stays.
- New: `kova exec --show` shows which account a command would run as and which environment variables would be injected, before you decide to run it — the account, the reason it was chosen, and each variable's fingerprint, never the value, and nothing is executed (the command does not even have to exist). An account that injects nothing says so in words instead of an empty list.
- `kova doctor` gains a “scope” check group: a shim directory that is missing, not on `PATH`, or not first on it, and a `gh`/`tea` answered by an earlier same-named program on `PATH`, are each named. A new `Info` level joins the findings — not a failure and not counted among problems — for notes like “GUI/IDE-launched processes do not inherit the shell's `PATH`; use `kova exec` or an absolute path”.
- `kova mcp sync` no longer requires paths: it covers `~/.claude.json` and `./.mcp.json` by default (whichever exists; an error names both when neither does). New: `--check`, a read-only list of servers still unwrapped that exits 1 when there is one and is refused together with `--write`.
- The GUI's doctor popover gains a wiring-preview card: every item `kova uninstall` would undo, listed one by one (saying when the list was judged from the files rather than the journal), with a two-click undo that removes only the blocks kova itself wrote and never restores a backup. `Info` findings render in neutral grey and stay out of the problem count.
- The homepage's first screen now leads with what the product does — “It writes which identity for which repository into git for you, and stops the wrong account before you commit” — over three command examples, `kova init --write`, `kova guard install`, `kova exec --show`; the feature list stays on the second screen.
- **Upgrading**: rename the old directories, then regenerate the wiring.

  ```sh
  mv ~/.config/gitwho ~/.config/kova
  mv ~/.local/share/gitwho ~/.local/share/kova
  # point the include in ~/.gitconfig and the shims PATH line in ~/.zshrc at kova
  kova sync --write && kova shim install --dir ~/.local/share/kova/shims gh
  kova doctor
  ```

## v0.5.0-beta.12

### 中文
- 在账号对话框保存或删除账号后，自动在后台应用生成的 git 接线（与 `kova sync --write` 同一引擎），身份 gitconfig 与凭据路由立即生效，无需再去终端执行命令；结果显示在状态栏（已应用接线：…）。
- 新增项目主页（中英文，`site/`）：<https://legjs.github.io/kova/>，随发布一起发布到 gh-pages。
- 新增面向 AI 助手的安装 skill，中英文各一份：`https://legjs.github.io/kova/SKILL.md`（English）与 `https://legjs.github.io/kova/SKILL.zh-CN.md`（中文），描述如何用 AI 安装与配置本软件。
- 在账号对话框保存账号时，若 `~/.gitconfig` 还没有 kova 的 include 行，会自动补上并重新生成接线——不必再单独跑 `kova init`。

### English
- Saving or deleting an account in the dialog now applies the generated git wiring in the background (the same engine `kova sync --write` runs): identity gitconfig files and credential routing take effect immediately, with the outcome shown in the status line, no terminal visit needed.
- Added the project homepage (bilingual, `site/`): <https://legjs.github.io/kova/>, published to gh-pages with every release.
- Added an install skill for AI assistants, one per language: `https://legjs.github.io/kova/SKILL.md` (English) and `https://legjs.github.io/kova/SKILL.zh-CN.md` (Chinese), describing how to install and configure the app with an AI.
- Saving an account now adds the `[include]` line to `~/.gitconfig` when it is missing and regenerates the wiring, so `kova init` is no longer a separate step.

## v0.5.0-beta.11

### 中文
- `kova doctor` 的检查结果全面双语：等级（正常/警告/失败）、检查项（权限/凭据/配置/环境/git 接线/身份/遗留文件）与每条结论正文均随 CLI 语言输出。
- 帮助文本补全：所有子命令的长说明、参数帮助、exec/publish 示例块、-h/-V 文案与 `config lang` 报错均双语；修复了因构建顺序导致 `accounts --quiet` 被误解析为帮助请求的回归。

### English
- `kova doctor` findings are fully bilingual: the level (正常/警告/失败), the check name (权限/凭据/…), and every message body follow the CLI language.
- Help coverage completed: every subcommand's long help, argument help, the exec/publish example blocks, the -h/-V wording and the `config lang` error are bilingual; fixed a regression where `accounts --quiet` parsed as a help request due to command build ordering.

## v0.5.0-beta.10

### 中文
- CLI 输出支持中英文：`kova config lang en|zh-CN|zh-TW|system` 设置，GUI 设置页「通用 › CLI 输出语言」也可设置，`KOVA_LANG` 环境变量可临时覆盖；未设置时跟随系统语言。
- `kova --help`、子命令说明、accounts 表格等主要输出已双语；未翻译的内容（部分深层错误信息）保持英文。
- 语言保存在 `gui.toml` 的 `[cli] language`，GUI 与 CLI 共享同一份设置。

### English
- CLI output now supports English and Simplified Chinese: set it with `kova config lang en|zh-CN|zh-TW|system`, from the GUI settings page (General › CLI output language), or override per-run with the `KOVA_LANG` environment variable; unset follows the system language.
- `kova --help`, subcommand descriptions and the accounts table are bilingual; untranslated content (some deep error messages) stays English.
- The choice is stored in `gui.toml` under `[cli] language`, shared by the GUI and the CLI.

## v0.5.0-beta.9

### 中文
- 验证 Sparkle 自动更新链路：本版本起与 0.5.0-beta.8 之间会生成二进制差量（delta），客户端优先下载差量并自动安装重启。

### English
- Validates the Sparkle auto-update chain: from this version on, a binary delta is generated against 0.5.0-beta.8, and clients prefer the delta with automatic install and relaunch.

## v0.5.0-beta.8

### 中文
- 检查更新接入 Sparkle 2：发现新版本后可自动下载、校验、安装并重启，不再跳到 GitHub 手动下载。
- 更新包和 appcast 使用 EdDSA 签名；CI 生成签名 appcast 和二进制 delta，客户端优先下载差量，失败自动回退完整包。
- app 包内嵌 Sparkle.framework；appcast 发布在 `gh-pages`。当前没有 Apple Developer ID/公证，这是自用级分发，其他机器首次安装仍可能受 Gatekeeper 影响。

### English
- Update checking now uses Sparkle 2: a newer release can be downloaded, verified, installed, and relaunched automatically instead of opening GitHub for a manual download.
- Update archives and the appcast are EdDSA-signed; CI generates a signed appcast and binary deltas, and the client prefers a delta with automatic fallback to the full archive.
- The app bundle embeds Sparkle.framework and the appcast is published on `gh-pages`. There is no Apple Developer ID/notarization yet, so this remains self-use distribution; first install on another Mac may still be affected by Gatekeeper.

## v0.5.0-beta.7

### 中文
- 新增短命令 `kv`：与 `kova` 是同一套 CLI，日常可以输入 `kv whoami`、`kv exec -- gh ...` 等；`kova` 仍是主命令和生成的接线里使用的名字。
- 发布包同时包含 `kova` 与 `kv` 两个 CLI 二进制。

### English
- Added the short command `kv`: it runs the same CLI as `kova`, so daily commands can be `kv whoami`, `kv exec -- gh ...`, and so on; `kova` remains the primary command and the name baked into generated wiring.
- Release artifacts include both the `kova` and `kv` CLI binaries.

## v0.5.0-beta.6

### 中文
- 未克隆的 GitHub / GitLab 仓库现在可以直接远端浏览：文件树、README、代码预览、内容搜索与提交历史 / 差异，无需 clone，也不写入磁盘。
- 远端内容搜索按回车提交（每次一词，不逐键请求）；结果、截断、限流与“服务器不支持搜索”都有明确提示；GitHub 未给行号时，文件加载后自动定位匹配行。
- 远端提交历史按需加载提交详情并复用并排 diff；超过 300 个改动文件或提供方未给 patch 时如实提示。
- 远端模式只读且只显示默认分支；Gitea 暂不支持远端浏览，未克隆的 Gitea 仓库仍走克隆流程。

### English
- Uncloned GitHub / GitLab repositories can now be browsed remotely: file tree, README, code preview, content search, and commit history / diffs — no clone and nothing written to disk.
- Remote content search submits on Enter (one request per query, not per keystroke); results, truncation, rate limits and “this server does not support search” are each said plainly, and GitHub results without a line number jump to the first match once the file loads.
- Remote commit history loads commit details on demand and reuses the side-by-side diff renderer; more than 300 changed files or a missing patch is reported honestly.
- Remote mode is read-only and shows the default branch; Gitea remote browsing is not supported yet, so uncloned Gitea repositories keep the clone flow.

## v0.5.0-beta.5

### 中文
- CLI 命令统一为 `kova`：直接运行 `kova init`、`kova sync`、`kova exec`、`kova whoami` 等。
- 新生成的 gitconfig、credential helper、shim 与 MCP 包装全部指向 `kova`；帮助、示例和错误提示同步更新。
- 配置文件与缓存在 `~/.config/kova/`。

### English
- Unified the CLI command as `kova`: run `kova init`, `kova sync`, `kova exec`, `kova whoami`, and so on.
- Newly generated gitconfig, credential helpers, shims, and MCP wrappers now point at `kova`; help text, examples, and error messages were updated accordingly.
- Config files and caches live under `~/.config/kova/`.

## v0.5.0-beta.4

### 中文
- 新增更新日志（中英文），可在 设置 › 关于 或菜单栏「更新日志…」中查看。
- 检查更新发现新版本时改用独立的系统弹窗提示，不再在软件界面内显示更新弹窗；弹窗附带该版本的更新内容，可直接前往发布页下载。
- 文件标签条超出宽度时支持横向滚动：鼠标滚轮滚动、按住拖动平移，切换或打开标签时自动滚入可视区。

### English
- Added a bilingual (Chinese/English) changelog, available from Settings › About and the menu bar's “Changelog…”.
- When a newer version is found, the update notice is now a standalone system dialog instead of an in-app modal; it includes that release's changelog and can open the release page directly.
- The file tab strip now scrolls horizontally when it overflows: mouse-wheel scrolling, click-drag panning, and automatic reveal of the active tab.

## v0.5.0-beta.3

### 中文
- 仓库侧栏只显示当前选中账号的仓库，并优先显示已克隆、属于当前账号、最近更新的仓库。
- GitLab 账号通过 REST API 列出仓库；支持后台刷新缓存、本地克隆标记与克隆进度，并新增「已克隆」筛选。
- 新增界面语言（English / 简体中文 / 繁體中文）、设置页、内嵌账号授权、HTTP 钥匙串凭据管理、Markdown 预览改进，以及文件 / 搜索 / 历史三面板。

### English
- The repository sidebar now shows only the selected account's repositories, ordered with locally cloned and current-account repositories first, then recently updated.
- GitLab accounts list repositories through the REST API; added background refresh caching, local-clone marking, clone progress, and a “Cloned” filter.
- Added interface languages (English / Simplified / Traditional Chinese), a settings page, embedded account authorization, HTTP keychain credential management, Markdown improvements, and Files / Search / History panels.

## v0.5.0-beta.2

### 中文
- 新增 GitLab provider、菜单栏常驻图标与更新检测。
- 完善提交历史并排 diff、代码小地图、代码折叠、浅色/深色主题与语法配色、文件标签页。

### English
- Added the GitLab provider, menu bar item, and update checking.
- Added the history side-by-side diff, code minimap, code folding, light/dark themes and syntax palettes, and file tabs.

## v0.5.0-beta.1

### 中文
- 首个桌面测试版：多账号管理、仓库浏览与只读代码预览、文件搜索、提交历史、语法高亮、设置与自动发布流水线。

### English
- First desktop beta: multi-account management, repository browsing and read-only code preview, file search, commit history, syntax highlighting, settings, and the automated release pipeline.
