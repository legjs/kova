# gitwho agent notes

先读 [CLAUDE.md](CLAUDE.md)（含领域模型、R1–R15 原则索引）和 [docs/DESIGN.md](docs/DESIGN.md)；本文件只补充/压缩其中最容易被忽略的点。以下分析均以中文记录。

## 本质

Rust CLI + lib 双目标（`src/main.rs` / `src/lib.rs`），**现在是 cargo workspace**（根 = gitwho 包，另加 `gitwho-gui`）。作用：按仓库 remote URL 自动选 git 身份，并按仓库注入对应 CLI（gh/tea/glab/az）凭据。核心数据文件在 `~/.config/gitwho/accounts.toml`，**仓库里只允许 `example.com`/`acme-*` 占位符，绝不出现真实账号、邮箱、token 值**（只打印指纹/前缀）。

**workspace 的坑**：根包同时是 workspace 根，所以 cargo 的默认成员**只有 gitwho**——`cargo test`/`cargo clippy` 不带 `--workspace`/`-p` 就完全看不到 `gitwho-gui`。

## 硬性规则（不读 DESIGN.md 会踩的坑）

- **R8 错-而-静比崩更糟**：任何"能跑但结果错"的 fallback 都是 bug。`Resolved` 必须带 `reason`，`Unmatched` 与 `Default` 是不同状态。
- **R7**：ssh remote 不需要 token，别给 ssh 账号"发明"凭据。
- **R9**：禁止全局切换活动账号（类似 `gh auth switch`），只能 per-invocation。
- **R10**：secrets 不进 repo、不存盘，token 按需从 `gh`/`tea` 读取；错误信息不得回显 token 值。
- **R15**：解析在热路径上，自身开销控制在毫秒级。

## 命令

```sh
cargo test                                  # 318 通过（另有 1 个失败是本机 ~/.local/bin/env 不可执行，见下）
cargo clippy --all-targets -- -D warnings   # CI 用 RUSTFLAGS=-D warnings
cargo fmt --check
gitwho doctor                               # 只读集成检查，问题则非零退出
```

跑单个测试文件：`cargo test --test resolve`（`tests/` 下按模块分文件，多数 shell 出真实 git，需 git ≥ 2.36）。

## GUI（`gitwho-gui`，CPUI）

- **视觉设计唯一基准：[docs/gitwho原型.html](docs/gitwho原型.html)**。任何 UI 修改前先读它；改完自检布局/配色/文案是否与原型一致，不是只看"能不能跑"。以下 token 摘自原型，冲突时以原型文件为准：
  - **五面板**：账号 / 解析 / 仓库 / 诊断 / 历史（侧边栏 196px + 顶栏 62px，标题随面板切换，每面板一个主按钮）。
  - **配色**：bg `#f6f6f7`、侧栏 `#ececef`、卡片 `#fff`、线 `#e3e3e6`；文字 `#1d1d1f`/`#6e6e73`/`#9a9aa0`；语义色 blue `#0a6cff`、green `#1a9f4a`、orange `#d98300`、red `#d63b3b`。浅色主题，无暗色模式。
  - **组件形态**：卡片圆角 10px + card-h/card-b 两段式（头部带 `em` 灰字说明）；胶囊 tag（绿=好/已克隆、灰=中性/未克隆、橙=警告、蓝=信息）；按钮 7px 圆角，主按钮纯 blue；doctor 用圆形 ✓/! 标记 + 顶部数字汇总（检查项/通过/警告/错误）；解析链路 = 4 节点箭头链 + 底部结果条；表格行 hover 淡蓝。
  - **文案风格**：中文、克制、信息密度高；卡片头部 `em` 一句话说清机制（如"provider + login，不含任何 token"）；安全相关用 `🔒` note；历史/诊断页脚注明只读。原型里的文案模式照抄，不自创风格。
  - **布局不变量**：`窗口 1120×740`、正文 13px/行高 1.5、mono 用于路径/URL/配置字段、muted 灰用于次要信息。
- 启动：`cargo run -p gitwho-gui`。五个面板 账号 / 解析 / 仓库 / 诊断 / 历史（原型新增了历史面板），**界面是中文**（与 CLI 的英文输出不同，这是刻意的）。诊断、历史面板只读（R12）。
- **框架是 CPUI 0.2.0**（`cpui` + `cpui-icons`，版本精确 pin）：纯 CPU 渲染、无 GPU context、**不需要 Xcode Metal toolchain**。immediate-mode —— `App::ui` 每帧重建界面，控件**返回结果**（`.clicked()`）而不是回调，别照 GPUI 的 `on_click` 写法套。
- **只做 macOS**。CPUI 本身支持 Windows/Linux，但本项目不承诺、不验证、CI 也不测（Linux 侧要 wayland/x11 系统库）。
- 测试全部离屏：`Context::new(Theme)` + `Offscreen::new(w,h,scale)` + `ctx.frame(&mut target, &mut app)`，不开窗口；`cargo test -p gitwho-gui`。面板不是 `App`，测试要用一个小 wrapper 宿主它（照 `accounts_view.rs` 的 `App` 结构）。
- 体积：release 约 7.9MB（GPUI 版是 12MB）。
- **改 accounts.toml 必须走 `toml_edit` 且保留 decor**：`Table::insert` 会删掉字段上方的注释和行内注释（decor 是注释的载体）。正确做法是原地改 `Item::Value` 并把旧 decor 搬过去。写测试要断言**字段级**注释还在，只断言块注释会给假信心。
- **区分"键不存在"和"键为空数组"**：lib 的 `Account.match_patterns`/`paths` 是 `Vec<String> + serde(default)`，解析后两者无法区分——GUI 自己的行类型要用 `Option<Vec<String>>`，否则保存会给从未有过 `match` 的账号凭空写入 `match = []`。
- **保存走原子写**（临时文件 + rename），不是 truncate-then-write：这个文件是 redirect vector，崩在中间就没了。
- **三方同时改了文件时，逐字段合并**：只有用户**实际改过**的字段取表单值，其余取文件的新值。判据是"表单值 ≠ 载入时的行值"——所以 `AccountsState` 有 `origin`（载入时的行）与 `accounts`（文件现在的行）**两个**，别混。列表用**集合差**合并（`current \ origin` 是对方的新增），**不能用并集**：并集分不清用户删了一条还是从没有过，会把删除 undo 掉。
- `publish = false` 在 `gitwho-gui/Cargo.toml` 里是必需的：`dist-workspace.toml` 的 `members = ["cargo:."]` 在 workspace 里覆盖整个 workspace，dist 会把 GUI 当成可发布成员而 `dist plan` 直接失败（exit 255）。

## 验证已完成前

- `gitwho doctor` 输出安全可粘贴（不含 secret）。
- 本地构建可能是 `-dev+<commit>` 版本，只有 tag push 产物才是纯版本号——`--version` 是故意的。

## `cargo build` 静默陈旧陷阱（发生过两次）

`cargo package`/`cargo publish --dry-run` 会污染共享 target 目录的指纹，之后 `cargo build` 0.07s "Finished" 却给出旧二进制；`cargo test` 是新代码而 `doctor`/`whoami` 跑的是旧的。修复：`cargo clean -p gitwho`；检查 `stat -f "%Sm" target/debug/gitwho`。也不要用同一 `CARGO_TARGET_DIR` 编译本包的第二份源码副本。

## 平台覆盖（不要夸大）

- macOS：日常在用。Linux（Debian/aarch64）：全套测试 + init 流程已验证（rust:1.88 容器）。
- **Windows 从未运行过**：只有纯函数单测。机制是**参数而非 `cfg!`**——`paths::Layout`、`shim::ShimTarget` 是参数，`HOST` 只作入口默认值。`cfg!(windows)` 分支测试够不到，不要写成"已验证"。
- **GUI 只在 macOS 验证过**：CPUI 的 Linux 后端要 wayland/x11 系统库，CI 的 gui job 只跑 macos-14。Linux GUI 不要写成"已验证"。

## VCS：jj（colocated）

- 用 `jj st` / `jj describe -m` / `jj new` / `jj log` / `jj diff`，不要 `git commit`。
- `git ls-files` 会撒谎（index 反映上次导出）；问"实际跟踪什么"用 `jj file list`；untrack 前文件必须先被 ignore。
- bookmark 不会自动移动：`jj bookmark set main -r @-` 后 `jj git push`。

## 发布（顺序不可乱）

1. 改 `Cargo.toml` version → commit。
2. `cargo test` → `clippy` → `fmt --check` → `dist plan` → `dist generate --check` → **`dist build --artifacts=local --target=<host triple>`**（`dist plan` 不编译，0.1.0 曾因此全挂）→ `cargo publish --dry-run`。
3. `cargo publish` 在前（不可逆，crates.io 无法替换版本）。
4. 打 tag `vX.Y.Z`（必须与 publish 的 commit 一致）→ push 分支+tag 触发 release。
- `release.yml` 由 `dist` 生成，**禁止手改**；改 `dist-workspace.toml` 后 `dist generate`。
- `[profile.dist]` 在 Cargo.toml 里是必需的，本地所有常规检查都发现不了它缺失。
- `[package.metadata.binstall]` 是必需的，否则 `cargo binstall` 静默全量源码构建。
- `Cargo.toml` exclude 里不能加 `docs/accounts.toml.example`——`init::TEMPLATE` 是 `include_str!`，排除会直接编译失败。

## 其他

- 任务追踪用 `dex`/`dex-plan` skill，默认创建，无需被要求；`.dex/` 已 gitignore。
- 多步改动前建议 `qgis_create_checkpoint` 不适用（那是别的工具）——此处等价物是 git/jj 本身，直接用。
- CI 只跑 ubuntu + macos-14，另有 macos-14 的 GUI job（`gitwho-gui`）。
