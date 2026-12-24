# 作用域与保险：把 kova 从"功能最全"做成"敢装、拦得住"

日期：2026-12-25
状态：待批准
上一份产品设计：`2026-12-15-kova-product-design.md`

## 意图与为什么

Kova 现在的功能面已经比同赛道的所有工具都宽，但产品问题不在功能面。对同一个用户
（多 git 账号的开发者：个人 GitHub 两三个号 + 公司自建 GitLab/Gitea），竞争面是这样：

| | kova | gitpro v0.4.6 | gitswitch v0.6.1 | GCM |
|---|---|---|---|---|
| 选身份 | remote URL + 目录 + `--account` | remote URL | 仓库 pin profile | — |
| 管凭据 | 每次调用从 gh/tea 取，不落盘 | 否 | 半（gh 账号按终端） | 存系统凭据库 |
| 生效范围 | git + `exec` 的任意程序 + MCP server | 仅 git/ssh | git + gh | 所有 helper |
| 错身份的保险 | 事后 `whoami`/`doctor` 能查清 | **提交前 guard 拦截 + 修复命令** | `reauthor` 改写历史 | — |
| 撤销 | **没有** | `uninstall` 一键撤 | — | — |
| 影响面 | 最大（gitconfig + zshrc + PATH 前置 + 重写 MCP 配置） | 最小（带标记的块） | 中 | 中 |

三条结论，就是这份设计的三块：

1. **少一道保险**。对"用错身份"这个核心痛点，gitpro 在 commit 前就拦住并给出修复命令，
   kova 只能事后解释。这是入场券级别的差距。
2. **影响面最大却没有撤销**。kova 会写 `~/.gitconfig`、`~/.zshrc`、`~/.local/share/kova/shims`、
   以及**别人的 `.mcp.json`**——后者目前是 `std::fs::write` 直写，无备份、无 journal、无回滚
   （`src/main.rs:1281`）。一个会碰 token 的工具，这在大众市场是硬伤。
3. **差异化在作用域，不在接线**。"按调用注入凭据"（`exec`）、"把 MCP server 也纳入作用域"
   是别人没有的，也是 agent 时代真正的痛点（agent 自己跑 `gh pr create`、自己调 MCP 拉公司代码，
   而 `gh auth switch` 是全局的，两个 agent 一开就串号）。但这条能力今天**不可观察**：
   `doctor` 对 shim/PATH 零检查（`grep -c shim src/doctor.rs` = 0），PATH 链一断就静默退回
   真实的 `gh`，用错账号而没有任何提示（R8）。

产品定位因此改为：**gitpro 的终点线当起跑线（guard + 可撤销），作用域注入当护城河。**

## 目标

1. **`kova guard`**：提交/推送前用当前仓库解析出的账号核对身份，不一致则拒绝并打印可复制的
   修复命令。
2. **`kova uninstall`**：一个命令撤掉 kova 写进用户文件的一切（gitconfig include、zshrc 的 PATH
   行、MCP 配置的改写、shims），可逐项确认。
3. **可撤销的前提是记账**：引入 `~/.config/kova/installed.toml`（journal），记录每一次对外部文件的
   写入：路径、marker、时间、备份位置。`mcp sync --write` 必须改为"先备份再写、并记账"。
4. **`exec` 可观察**：`kova exec --show`（不执行，只打印解析到的账号、将要注入的变量名与指纹、
   以及为什么是这个账号）。
5. **`doctor` 覆盖作用域链**：shim 目录是否在 PATH 最前、`which gh`/`which tea` 是否指向 shim、
   以及**如实报告"GUI 启动的进程不继承 shell PATH"** 这一既成事实。
6. **GUI 收敛为"配置 + 诊断"界面**：新增"接线预览/撤销"入口，浏览类功能冻结（不删、不再投入）。

## 非目标

- 不做后台 daemon、不做常驻进程（`exec`/hook 都是一次性调用）。
- 不做全局 `core.hooksPath` 劫持（理由见"已排除的方案"）。
- 不删 GUI 的浏览/历史/diff 代码，也不修它的 bug 到完美；只停止新投入并降级入口。
- 不做跨平台 GUI、不做 Windows 验证（已确认后期再做）。
- 不在 v1 支持 MCP 客户端的 TOML 配置（Codex `config.toml`），只做 JSON 的 `.mcp.json` 与
  `~/.claude.json`。
- 不做团队/多机同步。

## 反目标

- **静默降级**。guard 装失败、PATH 断链、shim 被绕过，都必须是一条可见的失败或一条 doctor 的
  结论，不能表现为"能跑但用错账号"（R8）。
- **未经确认改用户文件**。任何对外部文件的写入，之前必须能预览、之后必须能撤销。
- **全局切换活动账号**（R9）。guard 也不许用"把全局 user.email 改成对的"来"修复"。
- **把 token 落盘或写进 argv**（R10）。journal 里只记路径和 marker，不记任何 secret。
- **靠 marker 猜撤销**。没有 journal 的写入不允许发生。

## 约束

- 解析在热路径上，`exec`/guard 自身开销保持毫秒级（R15）。guard 只读 `git config` 与 remote，
  不联网。
- `init::Snippet` 已有 marker 机制（`src/init.rs:34,101`），撤销优先复用它；没有 marker 的位置
  （MCP 配置）靠 journal 的备份还原。
- `~/.config/kova/` 为 0700，journal 与备份同样 0600。
- 只 macOS 验证；Linux 的 CLI 路径要能编译通过（`security` 相关的 doctor 检查要按平台分派）。
- 现有 743 个测试必须保持通过；新行为按 `tests/` 分文件加。

## 已排除的方案

1. **全局 `core.hooksPath` 指向 kova 的 hook 目录**：一个全局开关劫持用户所有仓库的钩子，与
   husky、git-lfs、lefthook 冲突时只能靠猜；冲突的表现是别人的钩子不跑，属于"能跑但结果错"。
   且用户在某台机器上装另一个工具时两边互踩。排除。
2. **把 guard 做成 `git commit` 的 wrapper / shell alias**：绕不过 IDE 与 agent 直接调 `git`。
   排除。
3. **uninstall 靠 marker 反推**：MCP 配置的改写没有 marker（`command` 被替换成 kova 路径，
   原值虽然可反推，但用户手动改过之后就反推错）。排除，改为 journal + 备份。
4. **把浏览类 GUI 继续当主角**：作者本人"基本不再打开"，且 gitpro/gitswitch 都没有 GUI，
   这不是竞争点。冻结而非删除，保留未来重启的可能。

## 设计

### A. guard（保险）

**机制**：per-repo 安装，不碰全局。

`kova guard install`（默认当前仓库；`--all` 遍历 `accounts.toml` 里 `paths` 下的仓库）：

- 写 `.git/hooks/pre-commit`：
  - 若已存在且不是 kova 的 → 改名为 `pre-commit.kova-original`，新脚本先调用它，再跑 kova 的检查
    （链式，不吞掉别人的钩子）。
  - 若已存在且是 kova 的 → 原地更新。
- 写 `.git/hooks/pre-push`：核对要推送的 remote 与本地身份是否同一账号。

**检查内容**（全部本地、不联网）：

1. 解析当前仓库的账号（`resolve_repo`）。
2. 当前的 `user.email` 是否**属于另一个账号**（拿全部账号的 email 比对）。
3. 当前的 `user.name` 是否与该账号的 `gitName` 不符。
4. 若该账号是 ssh 且配置了 `sshKey`，检查 `core.sshCommand` 是否指向它。
5. 身份是"钉住的"（`identity_pinned`）还是从全局继承来的——继承来的算**警告**，跨账号才算**拒绝**。

**口径（my call，可推翻）**：只拦"**跨账号混淆**"——用 A 的邮箱提交 B 的仓库。**不**比对
"邮箱是否等于本账号声明的那一个"：GitHub 的 noreply 地址（`123+user@users.noreply.github.com`）、
公司要求的别名邮箱都是合法用法，把它们判成错误会让人立刻养成 `--no-verify` 的习惯，guard 就废了。
换言之：guard 的目标是"别用错人"，不是"邮箱必须逐字相同"。

**失败输出**（可复制，绝不改动全局）：

```
✗ kova guard: 这次提交会以 jane@personal.dev 提交，但 origin 属于 work 账号
    origin   git@github.com:example-corp/app.git
    账号     Work  (name: Jane Doe, email: jane@example-corp.com)
  修复：   git -C <repo> config user.email jane@example-corp.com
           git -C <repo> config user.name  "Jane Doe"
  或临时绕过： git commit --no-verify
```

**pre-push 的口径（my call）**：只看"要推送到的 URL 属于哪个账号"，并且只在**它既不属于当前
提交身份所属账号、也不属于任何已知账号**时警告（不拦）。push 到个人 fork、push 到 upstream
都是合法操作，拦它们只会制造摩擦。

**接口**：`kova guard install [--all]`、`kova guard status`、`kova guard remove`。
`init` 会**提示**可以装，但不默认装（见"留给实现者的自由"）。

**`--all` 的范围（my call）**：默认只做当前仓库。`--all` 的仓库来源是 `local::scan`（用默认
limits 扫 `accounts.toml` 的 `paths`），装之前先列出将改动的仓库并要一次确认——`paths` 是
"没有 remote 时的目录前缀"，不是"已克隆仓库清单"，两者的差别必须让人看见。

### B. uninstall 与 journal（可撤销）

**journal**：`~/.config/kova/installed.toml`，一条写入一行：

```toml
[[entry]]
kind = "gitconfig-include"   # gitconfig-include | shell-path | mcp-rewrite | shim
path = "/Users/x/.gitconfig"
marker = "path = /Users/x/.config/kova/git/includes.gitconfig"
at = "2026-12-25T10:00:00Z"
backup = "backups/2026-12-25T10-00-00Z/gitconfig"   # 相对 ~/.config/kova/
```

**写入纪律**（所有现有写入路径都要改）：

- `init --write` 写 `~/.gitconfig` / `~/.zshrc` 前：备份到 `~/.config/kova/backups/<ts>/`，记账。
- `sync --write` 只写 kova 自己的目录，不记账（不碰用户文件）。
- `mcp sync --write` 改成：备份原文件 → 记账 → 原子写（临时文件 + rename，与 accounts 的保存一致）。

**`kova uninstall`**：

- 读 journal，逐条列出"将撤销什么"（默认 dry-run），`--write` 才动。
- 撤销顺序：MCP 还原 → shims 删除 → shell PATH 行按 marker 删除 → gitconfig include 按 marker 删除
  → journal 清空。`~/.config/kova/` 本身默认保留（账号数据），`--purge` 才删。
- **撤销是按 marker 删那一段，不是把文件恢复成备份**。安装之后用户一定还会往里加别的东西
  （新仓库、别的工具、shell 别名），整体还原会把那些一起吞掉。备份只在"marker 找不到但 journal
  说写过"时作为人工核对的参考，脚本不自动用它覆盖文件。
- 任何一条撤不掉（用户手改过、备份丢失）都**报告并继续**，最后汇总"哪几项没撤干净、要手动做什么"。

### C. 作用域可见化（差异化）

- **`kova exec --show`**：打印解析原因（复用 `Resolved.reason`）、账号名、将注入的变量名与 token
  指纹（`sources::fingerprint`，与 doctor 同一套），不执行命令。
- **`doctor` 新增"作用域"检查组**：
  - shim 目录是否在 `PATH` 最前；
  - `which gh` / `which tea` 是否解析到 shim（`resolve_in` 已有）；
  - GUI/IDE 启动的进程是否继承了这条 PATH——**如实报告"不继承"**，并给出补救（在 app 内执行
    外部命令时显式走 `exec`，或改用绝对路径包装）。
  - **分级（my call）**：从没用过 `exec`、也没装过 shim 的机器，这一组报 `info` 而不是 `FAIL`。
    否则 doctor 会从"体检"变成"常红"，红多了就没人看——那比不报更糟。
- **`mcp sync` 覆盖 `~/.claude.json`**（与 `.mcp.json` 同一套 wrap），并加 `mcp sync --check`
  （只报告哪些 server 还没被包装）。

### D. GUI 收敛

- 新增面板内容：在"诊断"面板顶部加"接线预览 + 一键撤销"（调 uninstall 的 dry-run 与 `--write`）。
- 入口降级：浏览/历史/远端浏览不再作为主页卖点，主页第一屏改为 `exec` 作用域与 guard。
  这里指的"主页"是 **官网 `site/index.html`**（营销面），app 内的首页文案同步改一句，不改布局。
- 代码不删。

## 需要触碰的文件（给实现者定位用，不是任务清单）

- 新增：`src/guard.rs`、`src/installed.rs`（journal）、`src/uninstall.rs`
- 修改：`src/main.rs`（子命令 + `exec --show` + `mcp` 写入路径）、`src/init.rs`（备份与记账）、
  `src/doctor.rs`（作用域检查组）、`src/mcp.rs`（备份/原子写）、`src/cli_i18n.rs`（新文案双语）
- GUI：`kova-gui/src/doctor_view.rs`（撤销入口）、`app.rs`（主页文案）、`messages.rs`/`i18n.rs`
- 测试：`tests/guard.rs`、`tests/installed.rs`、`tests/uninstall.rs`，扩充 `tests/doctor.rs`、
  `tests/mcp.rs`、`tests/exec.rs`

## 风险

1. **guard 的链式 hook 会碰到别人的钩子**。husky/lefthook 生成的 `pre-commit` 里带路径假设，
   改名后链式调用可能破坏它们。缓解：改名 + 链式 + `guard remove` 原样还原；`--all` 默认不做，
   必须显式。
2. **journal 与真实文件不一致**（用户手改、多机同步、备份丢失）。缓解：撤销时以文件内容为准判断
   （marker 还在不在），journal 只提供"曾经写过什么、备份在哪"。
3. **`exec --show` 的指纹可能被误读成"这就是 token"**。缓解：复用 doctor 的指纹格式与措辞，
   并在输出里说明"只有指纹，不含 token"。
4. **范围偏大**。三块里 A+B 是入场券，C 是差异化，D 是界面。若时间不够，先 A+B+C 的
   `exec --show` 与 doctor 检查组，`mcp` 扩到 `~/.claude.json` 可以后置。

## 留给实现者的自由（我在这份文档里不定）

- guard 的检查用 Rust 直接读 git 配置，还是调 `git config` 子进程（两者都要毫秒级）。
- journal 用 TOML 还是 JSON（倾向 TOML，与现有文件一致）。
- 备份保留策略（保留最近 N 份 / 全部）。
- `exec --show` 的 `--show` 是否改叫 `--dry-run`（倾向 `--show`：它真的不执行）。

## 我的判断（标记为 my call，可推翻）

- **guard 不默认安装**，`init` 只在结尾提示一行。理由：装 hook 是侵入他人仓库的行为，默认做会让
  "第一次用就被改了什么"这件事重演；但提示必须出现，否则没人知道有这道保险。
- **uninstall 默认 dry-run**，与 `sync`/`init` 的现有习惯一致。
- **影响面优先收窄**：`mcp sync` 的 `~/.claude.json` 支持排在 guard 之后，因为 MCP 配置的改写
  是最不可逆的一类写入。

## 验收

- 一个装了 kova 的仓库，把 `user.email` 改错后 `git commit` 被拦下，输出里那条修复命令复制执行后
  能提交成功。
- 仓库原本有 husky 的 `pre-commit`：装了 guard 后 husky 仍然运行；`guard remove` 后原文件字节不变。
- `kova uninstall` 默认只打印；`--write` 之后 `~/.gitconfig` 与 `~/.zshrc` 里 kova 写的那一段
  消失，**其余内容（包括安装后用户新加的行）原样保留**；MCP 配置里被包装的 server 还原为
  原始 command。
- `doctor` 在 PATH 里没有 shim 的机器上给出"作用域失效"的失败项，而不是一切正常。
- `kova exec --show` 在任意仓库打印账号、原因、注入变量名与指纹，且不执行任何命令。
- `cargo test --workspace` 全绿，`clippy -D warnings`、`fmt --check` 干净。
