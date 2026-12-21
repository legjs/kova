---
name: kova-install
description: Install and set up Kova — the multi-account git identity and credential manager for macOS, with both a desktop app (kova.app) and a CLI (kova / kv) — on macOS. Use when the user wants per-repository git accounts (two GitHub/GitLab accounts on one machine without `gh auth switch`), asks to install kova or kv, wants the kova.app desktop app, or wants their git identity and CLI credentials chosen automatically per repository.
---

# Installing and setting up Kova

Kova 是一个多账号 git 身份与凭据管理器：按仓库的 remote URL 自动选择 git 身份
（姓名/邮箱/SSH 密钥）与 CLI 凭据（gh / tea / 系统钥匙串）。装好之后，
**同一个终端、同一时刻**可以同时使用多个账号，不需要 `gh auth switch`。

Kova is a multi-account git identity and credential manager. It picks the git
identity and CLI credential **per repository**, keyed on the remote URL, so two
accounts work side by side on one machine without ever switching a global
account.

Homepage: <https://github.com/legjs/kova>
Repository: <https://github.com/legjs/kova>
Skill (this file): <https://raw.githubusercontent.com/legjs/kova/gh-pages/SKILL.md>

---

## 0. 先读懂它是什么（也读懂它不是什么）

Read this before running anything. These are the rules the tool itself follows.

| 事实 / Fact | 含义 / What it means |
|---|---|
| **它不保存 token** | GitHub token 在 `gh` 里，GitLab 凭据在系统钥匙串里，每次现取现用。绝不写进 `accounts.toml`。 |
| **它不是 gh 的替代** | `gh pr list`、`gh api` 等全部照常；kova 只决定「用哪个账号」。 |
| **账号属于仓库，不属于路径** | 解析依据是 remote URL（`includeIf "hasconfig:remote.*.url:"`），clone 到哪都成立。 |
| **从不全局切换账号** | 没有 `gh auth switch` 这类操作；每个 git/gh 进程各自注入环境。 |
| **错了会明说** | 无法确定账号时报 `Unmatched` / `Default` 并拒绝借出凭据，而不是静默落到默认账号。 |

**因此**：用 GitHub 账号就必须有 `gh`（它是 token 的保管者）。纯 SSH 或纯本地仓库可以没有 `gh`；
GitLab（http）账号用系统钥匙串，也不需要 `gh`。

## 1. 检查环境

```sh
sw_vers -productVersion        # 需要 macOS 13+
git --version                  # 需要 git 2.36+（hasconfig:remote.*.url:）
command -v gh && gh --version  # 仅当用户有 GitHub 账号时才必需
```

判定：

- macOS < 13 → 停止，告诉用户不支持。
- git < 2.36 → 停止，说明 URL 规则无法生效（会静默回落，这正是本工具要消除的失败）。
- 没有 `gh` 但用户有 GitHub 账号 → 先让用户装：`brew install gh`，然后 `gh auth login`。
- 没有 `gh` 但用户只有 GitLab / 纯 SSH → 可以继续。

## 2. 安装

Kova 有两个可安装的界面，**它们读同一份 `~/.config/gitwho/accounts.toml`**，可以只装一个，也可以都装：

| | 是什么 | 适合 |
|---|---|---|
| **CLI**（`kova` / `kv`） | 真正干活的引擎：git 接线、凭据助手、`exec`、`doctor` | 所有用户；CI 与脚本 |
| **桌面应用**（`kova.app`） | 图形外壳：账号增删改（内嵌 gh/tea 授权）、只读浏览仓库与远端仓库、设置、自动更新 | 想用界面管理账号与看代码的人 |

**推荐两个都装**：CLI 负责接线（`init` 那一步只有 CLI 能做），应用负责日常管理。

### 2a. CLI

按可用性择一，**不要**同时装两份（两份二进制会让生成的接线指向不同路径）。

```sh
# A. Homebrew（首选）
brew install legjs/kova/kova

# B. 直接下载（无 Homebrew 时）。资产名带版本号，交给 gh 解析最新 release：
#    asset names carry the version; let gh resolve the latest release.
d=$(mktemp -d)
gh release download --repo legjs/kova --pattern 'kova-*-macos-arm64' --dir "$d"
sudo install -m 0755 "$d"/kova-*-macos-arm64 /usr/local/bin/kova
# 短别名 kv（可选 / optional）
gh release download --repo legjs/kova --pattern 'kv-*-macos-arm64' --dir "$d"
sudo install -m 0755 "$d"/kv-*-macos-arm64 /usr/local/bin/kv

# C. 从源码
cargo install --git https://github.com/legjs/kova
```

验证：

```sh
which -a kova kv     # 应当只有一个 kova、一个 kv（kv 是短别名）
kova --version       # 打印 "kova <version>"
```

如果 `which -a` 显示多个，停在这里，让用户决定保留哪一个，并删掉其余的。

### 2b. 桌面应用（`kova.app`，仅 macOS）

从 Releases 下载最新的 app 包并放进「应用程序」：

```sh
d=$(mktemp -d)
gh release download --repo legjs/kova --pattern 'kova-*-macos-arm64.zip' --dir "$d"
unzip -q "$d"/kova-*-macos-arm64.zip -d "$d"
rm -rf /Applications/kova.app            # 升级时先移除旧包，避免合并出半新半旧
cp -R "$d/kova.app" /Applications/
open /Applications/kova.app
```

资产名带版本号（例如 `kova-0.5.0-beta.12-macos-arm64.zip`），所以用 `gh release download`
按 pattern 取最新 release，**不要**硬写 `releases/latest/download/kova-macos-arm64.zip`（那个 URL 不存在）。

没有 `gh` 时，让用户从 <https://github.com/legjs/kova/releases> 手动下载最新的
`kova-<version>-macos-arm64.zip`，解压后把 `kova.app` 拖进「应用程序」。

验证安装：

```sh
defaults read /Applications/kova.app/Contents/Info.plist CFBundleShortVersionString
pgrep -x kova >/dev/null && echo "kova.app is running"
```

**签名说明（必须告诉用户）**：app 是 ad-hoc 签名、未公证。首次启动可能被 Gatekeeper 拦下：

- 让用户**右键 → 打开**（不是双击），再确认一次；
- 不要用 `xattr -dr com.apple.quarantine` 之类的命令绕过——那是替用户关掉系统防护。

之后的版本不需要再手动下载：app 内会用 EdDSA 校验过的差量更新自动升级。

## 3. 初始化

```sh
kova init            # 试运行：只打印，不写任何东西
kova init --write    # 真正执行：创建 ~/.config/gitwho/，脚手架 accounts.toml
```

第一次 `--write` 会**故意停下**，因为账号内容只有用户知道。不要试图替用户编造账号。

这一步只有 CLI 能做：它负责在 `~/.gitconfig` 里加那一行 `include`，以及创建 `~/.config/gitwho/`。
桌面应用只读写 `accounts.toml` 并重新生成 `git/` 下的文件（见第 5 步），不会替用户改主 gitconfig。

## 4. 收集账号信息（需要问用户）

每个账号需要：

| 字段 | 说明 |
|---|---|
| `name` | 显示名（自由取，如 `Personal`、`Work`） |
| `provider` | `github` / `gitea` / `gitlab` |
| `login` | 该 provider 的 CLI 登录名（gh / tea 里的用户名） |
| `email` | 该账号提交用的邮箱 |
| `match` | remote 的 `host/path` 通配，如 `github.com/acme/**` |
| `url` | 仅 gitea / gitlab 需要，服务器的 http(s) 地址 |
| `sshKey` | 可选；该账号走 SSH 时用哪把私钥 |
| `paths` | 可选；**仅**在目录还没有 remote 时用于兜底 |

**不要**向用户索要任何 token、密码或私钥内容。token 由 `gh` / `tea` / 钥匙串保管。

然后写入 `~/.config/gitwho/accounts.toml`，保持文件里已有的注释与顺序。

## 5. 应用接线

```sh
kova sync --write
```

这只会写 kova 自己的 `~/.config/gitwho/git/` 目录，不会改动用户手写的 gitconfig。
（`kova init` 负责在 `~/.gitconfig` 里加那一行 `include`；`sync` 只重写生成的文件。）

## 6. 验证（必须做，逐条给出输出）

```sh
kova doctor                 # 只读体检：权限、token、接线、解析冲突；有问题非零退出
```

然后进入一个真实仓库验证：

```sh
cd <某个属于账号 A 的仓库>
kova whoami                 # 应显示账号 A 且 reason 为 "matched the origin remote"
kova exec -- gh api user --jq .login   # 应打印账号 A 的 login（无 gh 则跳过）
git config user.email       # 应为账号 A 的邮箱
```

再进入账号 B 的仓库重复一次，确认两个仓库**同时**各自正确——这是整个工具的目的。

## 7. 桌面应用：装完之后做什么

应用和 CLI 用同一份账号文件，所以第 3–5 步做完后，应用里直接就能看到账号，不需要再配置一遍。

界面上可以做的事（都写在应用里，不是命令行）：

| 面板 | 作用 |
|---|---|
| **账号** | 增删改账号。表单里带「授权与凭据」：GitHub 一键拉起 `gh auth login`（浏览器打开、设备码进剪贴板，成功后自动回填登录名/邮箱/git 姓名），GitLab 填服务器 + Access Token 即写入系统钥匙串。**保存或删除后会自动重新生成 git 接线**（等同 `kova sync --write`），状态栏显示「已应用接线：…」 |
| **解析** | 选一个目录，看它解析到哪个账号、依据是什么（remote 匹配 / 路径兜底 / 无依据），与 `kova whoami` 同一套逻辑 |
| **仓库** | 各账号的仓库列表、克隆状态、克隆、按账号筛选 |
| **诊断** | 只读体检，与 `kova doctor` 同源；只报告不修改 |

浏览（只读，永远不会改你的工作区）：

- 文件树、内容搜索、提交历史 + 并排 diff、语法高亮、小地图；
- **未克隆的 GitHub / GitLab 仓库可以直接打开**：走 REST API 看文件、搜内容、翻历史，不 clone、不落盘。

设置里可以调外观（跟随系统 / 浅色 / 深色）、编辑器字号行高、界面语言（English / 简体中文 / 繁體中文），
以及 **CLI 输出语言**（`en` / `zh-CN` / `zh-TW` / `system`，与 `kova config lang` 写同一处）。

验收清单（装完让用户确认）：

1. 应用启动，侧栏底部显示第 4 步里配的账号；
2. 「诊断」面板点一次，结论与终端里的 `kova doctor` 一致；
3. 随便点一个仓库 → 能看到文件树与 README；
4. 版本号与 `kova --version` 一致（或更新）。

---

## 安全红线（不可协商）

1. **永不打印 token。** 不要运行 `gh auth token`、`tea login helper get`、
   `git credential-osxkeychain get`，也不要把它们输出贴进对话。需要验证凭据时用
   `kova doctor`（它只打印指纹）。
2. **永不修改全局活动账号。** 不要运行 `gh auth switch`、`gh auth login` 去"顺便"切换；
   需要新增登录时用 `gh auth login --user <login>` 单独登录。
3. **永不把 token 写进文件。** `accounts.toml` 只含 provider / login / email / match。
4. **不要删除用户已有的 git 规则。** `includeIf "gitdir:"` 之类的手写规则保持不动。
5. **不要猜测账号归属。** 如果 `kova whoami` 报 `Unmatched` 或 `Default`，那是需要用户
   补一条 `match` 规则，而不是可以继续的信号。
6. **改动前先试运行。** `kova init` 与 `kova sync` 不带 `--write` 时都不写盘。

## 常见故障

| 现象 | 原因 | 处理 |
|---|---|---|
| `gh is not installed` | 用 GitHub 账号但没装 gh | `brew install gh && gh auth login` |
| `whoami` 报 "no account claims this remote" | `match` 规则没覆盖这个 URL | 让用户确认 `match`，然后 `kova sync --write` |
| `whoami` 报 "no basis" | 目录没有 remote 且没有 `paths` 命中 | 给账号加 `paths`，或改用 `kova exec --account <name>` |
| `gh` 用的是错误账号 | 终端没走 shim（IDE 内置终端常见） | 显式写 `kova exec -- gh ...`，或确认 `which gh` 指向 `~/.local/share/gitwho/shims/gh` |
| 提交作者不对 | git 规则未应用 | `kova sync --write`，再 `git config user.email` 复核 |
| 两个账号都声明了同一 URL | 解析冲突（会拒绝而不是乱选） | 收窄其中一条 `match` 规则 |
| 双击 `kova.app` 提示"无法验证开发者" | ad-hoc 签名、未公证 | 右键 → 打开，再确认一次；**不要**用 `xattr` 去掉隔离属性 |
| 应用里改了账号但终端行为没变 | 接线没重新生成 | 应用保存时已自动同步；若仍不对，跑一次 `kova sync --write` 再看 `kova doctor` |
| 应用显示的账号与终端不一致 | 应用读的是另一个 `accounts.toml` | 两边都看 `GITWHO_CONFIG` 环境变量；默认都是 `~/.config/gitwho/accounts.toml` |

## 汇报格式

完成后告诉用户：

- 装了哪个版本（`kova --version` 的输出；如果装了应用，也给 `defaults read /Applications/kova.app/Contents/Info.plist CFBundleShortVersionString` 的结果）
- `kova doctor` 的结论（通过 / 哪些项没通过、原因）
- 每个账号在哪个仓库验证通过（`kova whoami` 的输出摘要）
- 桌面应用是否已启动、能否看到账号与「诊断」结论（若装了应用）
- 还需要用户做什么（例如补 `match` 规则、登录某个 CLI）

**不要**把 token、密码或 `doctor` 里的指纹之外的凭据信息写进汇报。
