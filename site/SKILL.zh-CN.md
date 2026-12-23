---
name: kova-install-zh
description: 安装并配置 Kova —— macOS 上的多账号 git 身份与凭据管理器，包含桌面应用（kova.app）和命令行（kova / kv）。当用户想按仓库使用不同 git 账号（同一台机器上两个 GitHub / GitLab 账号、不用 `gh auth switch`）、想安装 kova 或 kv、想要 kova.app 桌面应用，或想让 git 身份和 CLI 凭据按仓库自动选择时使用。
---

# 安装并配置 Kova

Kova 按仓库的 remote URL 选择 git 身份（姓名 / 邮箱 / SSH 密钥）与 CLI 凭据，
所以同一台机器上两个账号可以并行工作，永远不需要切换全局账号。

- 主页：<https://legjs.github.io/kova/>
- 仓库：<https://github.com/legjs/kova>
- 本说明：中文 — <https://legjs.github.io/kova/SKILL.zh-CN.md>
  English — <https://legjs.github.io/kova/SKILL.md>

## 0. 它是什么，不是什么

动手之前先读这一节。这些是工具本身遵守的规则。

| 事实 | 含义 |
|---|---|
| **它不保存 token** | GitHub 的 token 留在 `gh` 里，GitLab 的凭据留在系统钥匙串里。每次现取现用，绝不写进 `accounts.toml`。 |
| **它不是 gh 的替代品** | `gh pr list`、`gh api` 等照常使用；kova 只决定**用哪个账号**去跑。 |
| **账号属于仓库** | 解析依据是 remote URL（`includeIf "hasconfig:remote.*.url:"`），与仓库在磁盘上的位置无关。 |
| **不提供全局切换** | 没有 `gh auth switch` 这类操作；每个 git / gh 进程拿到自己的环境。 |
| **确定不了就明说** | 解析不了时报 `Unmatched` / `Default` 并拒绝借出凭据，而不是静默用默认账号。 |

**因此**：用 GitHub 账号就需要 `gh`（它保管 token）；只用 SSH 或 GitLab（http）账号则不需要。

## 1. 检查环境

```sh
sw_vers -productVersion        # macOS 13+
git --version                  # git 2.36+（hasconfig:remote.*.url:）
command -v gh && gh --version  # 仅当用户有 GitHub 账号时才需要
```

- macOS < 13 → 停止，不支持。
- git < 2.36 → 停止；URL 规则无法生效，会静默回落，而这正是本工具要消除的失败。
- 没有 `gh` 但用户有 GitHub 账号 → 先装（`brew install gh`，然后 `gh auth login`）。
- 没有 `gh` 但用户只有 GitLab 或 SSH 账号 → 继续。

## 2. 安装桌面应用（推荐）

发布资产名带版本号，所以让 `gh` 去解析最新 release，不要硬写 URL：

```sh
d=$(mktemp -d)
gh release download --repo legjs/kova --pattern 'kova-*-macos-arm64.zip' --dir "$d"
unzip -q "$d"/kova-*-macos-arm64.zip -d "$d"
rm -rf /Applications/kova.app
cp -R "$d/kova.app" /Applications/
open /Applications/kova.app
```

没有 `gh` 时，让用户从 <https://github.com/legjs/kova/releases> 手动下载最新的
`kova-<version>-macos-arm64.zip`，解压后把 `kova.app` 拖进「应用程序」。

验证：

```sh
defaults read /Applications/kova.app/Contents/Info.plist CFBundleShortVersionString
pgrep -x kova >/dev/null && echo "kova.app is running"
```

**签名（必须告诉用户）**：应用是 ad-hoc 签名、未公证。首次启动若被 Gatekeeper 拦下，
**右键 → 打开**再确认一次。**不要**用 `xattr` 去掉隔离属性——那等于替用户关掉系统防护。
之后的版本会自动更新（EdDSA 校验、支持差量）。

## 3. 安装命令行（可选，用于脚本与 CI）

```sh
brew install legjs/kova/kova          # 或者：
cargo install --git https://github.com/legjs/kova
```

```sh
which -a kova kv     # 各只有一个；`kv` 是短别名
kova --version
```

如果 `which -a` 列出多个，停下来让用户决定保留哪一个。

## 4. 添加账号

逐个问用户。**不要**索要任何 token、密码或私钥——它们留在 `gh`、`tea` 或钥匙串里。

| 字段 | 含义 |
|---|---|
| `name` | 显示名（`work` / `personal` / `company`） |
| `provider` | `github`、`gitea` 或 `gitlab` |
| `login` | 该 provider 的 CLI 里持有的登录名 |
| `email` | 该账号提交时用的邮箱 |
| `match` | 针对 `host/path` 的通配，例如 `github.com/acme/**` |
| `url` | 仅 gitea / gitlab：服务器的 http(s) 地址 |
| `sshKey` | 可选：该账号走 SSH 时用的私钥 |
| `paths` | 可选：只对还没有 remote 的目录生效 |

装了应用的话，也可以直接在应用里加账号（账号面板有内嵌的「登录 GitHub」和
GitLab token 输入框），应用自己写 `~/.config/gitwho/accounts.toml`。

## 5. 应用接线

在应用里保存账号时，会写入生成的规则，并把 `[include]` 那一行加进用户的 gitconfig。
用命令行时：

```sh
kova init --write     # 首次：创建 ~/.config/gitwho 并写入 include 行
kova sync --write     # 之后：重新生成规则
```

只会写 kova 自己的 `~/.config/gitwho/git/` 目录，绝不改写手写的 gitconfig。

## 6. 验证（必须做，并给出输出）

```sh
kova doctor                 # 只读体检；有问题时非零退出
```

然后进入账号 A 的一个真实仓库：

```sh
kova whoami                 # 账号 A，依据是 "matched the origin remote"
kova exec -- gh api user --jq .login   # 账号 A 的登录名（没有 gh 就跳过）
git config user.email       # 账号 A 的邮箱
```

再对账号 B 做一遍，确认**同一时刻**两边都正确——这是整个工具的意义。

## 7. 装完之后应用里能做什么

| 面板 | 作用 |
|---|---|
| 账号 | 增删改账号；内嵌 gh / tea 授权；GitLab token 写入钥匙串。保存即应用接线。 |
| 解析 | 选一个目录，看它解析到哪个账号、依据是什么——与 `kova whoami` 同一套逻辑。 |
| 仓库 | 各账号的仓库列表、克隆状态、克隆、按账号筛选。 |
| 诊断 | 只读体检，与 `kova doctor` 同源。 |
| 浏览 | 只读的文件树、内容搜索、提交历史与并排 diff；未克隆的 GitHub / GitLab 仓库经 API 直接打开。 |

验收清单：

1. 应用能启动，侧栏底部显示第 4 步配的账号；
2. 「诊断」的结论与终端里的 `kova doctor` 一致；
3. 打开任一仓库能看到文件树和 README；
4. 应用版本与 `kova --version` 一致（或更新）。

## 安全红线（不可协商）

1. **永不打印 token。** 不要运行 `gh auth token`、`tea login helper get`、
   `git credential-osxkeychain get`，也不要把它们的输出贴进对话。需要验证凭据时用
   `kova doctor`（只打印指纹）。
2. **永不修改全局活动账号。** 不要运行 `gh auth switch`；要新增登录用
   `gh auth login --user <login>`。
3. **永不把 token 写进文件。** `accounts.toml` 只含 provider、login、email 与 match。
4. **不要删除用户已有的 git 规则。** 手写的 `includeIf "gitdir:"` 保持原样。
5. **不要猜测账号归属。** `kova whoami` 报 `Unmatched` / `Default`，说明缺一条
   `match` 规则，不是可以继续的信号。
6. **先试运行。** 不带 `--write` 的 `kova init` 与 `kova sync` 什么都不改。

## 常见故障

| 现象 | 原因 | 处理 |
|---|---|---|
| `gh is not installed` | 用 GitHub 账号但没装 gh | `brew install gh && gh auth login` |
| `whoami` 报 "no account claims this remote" | `match` 没覆盖这个 URL | 修正 `match`，再 `kova sync --write` |
| `whoami` 报 "no basis" | 目录没有 remote 且 `paths` 没命中 | 加 `paths`，或改用 `kova exec --account <name>` |
| `gh` 用的是错误账号 | 终端绕过了 shim（IDE 内置终端常见） | 用 `kova exec -- gh …`，或确认 `which gh` 指向 `~/.local/share/gitwho/shims/gh` |
| 提交作者不对 | git 规则没应用 | `kova sync --write`，再复核 `git config user.email` |
| 两个账号声明了同一 URL | 解析冲突（会拒绝而不是乱选） | 收窄其中一条 `match` |
| `kova.app` 被 Gatekeeper 拦下 | ad-hoc 签名、未公证 | 右键 → 打开；不要用 `xattr -d` |
| 应用里改了账号但 git 没变 | 接线没重新生成 | 应用保存时已同步；仍不对就 `kova sync --write` |

## 汇报格式

完成后告诉用户：

- 装了什么版本（`kova --version`；装了应用再给
  `CFBundleShortVersionString`）
- `kova doctor` 的结论
- 每个账号在哪个仓库验证通过
- 应用是否已启动、能否看到账号与「诊断」结论
- 还需要用户做什么（补 `match`、登录某个 CLI）

**不要**把 token、密码或 `doctor` 指纹之外的凭据信息写进汇报。
